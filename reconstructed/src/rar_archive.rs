//! RAR4 -> private TAR using macOS libarchive; never extract with the native tool.
use crate::{
    archive, files,
    operations::{Control, FileVersion, error, file_version},
    tar_archive, tools,
};
use std::{
    fs,
    io::{self, Read},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
};

pub fn supported(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rar"))
}
fn version(path: &Path, expected: FileVersion) -> io::Result<()> {
    if file_version(&fs::symlink_metadata(path)?) != expected {
        return Err(error("RAR-bron gewijzigd"));
    }
    Ok(())
}
// ponytail: reject unsupported RAR generations/records instead of guessing their budgets.
fn preflight(bytes: &[u8], c: &Control) -> io::Result<u64> {
    if !bytes.starts_with(b"Rar!\x1a\x07\x00") {
        return Err(error("Alleen RAR4; geen RAR5, SFX of volumes"));
    }
    let mut position = 7;
    let mut main = false;
    let mut ended = false;
    let mut count = 0;
    let mut total = 0u64;
    while position < bytes.len() {
        c.check()?;
        let base = bytes
            .get(position..position + 7)
            .ok_or_else(|| error("Afgebroken RAR-header"))?;
        let flags = u16::from_le_bytes([base[3], base[4]]);
        let size = u16::from_le_bytes([base[5], base[6]]) as usize;
        if size < 7 {
            return Err(error("Ongeldige RAR-headerlengte"));
        }
        let header = bytes
            .get(position..position + size)
            .ok_or_else(|| error("Afgebroken RAR-header"))?;
        if crc32fast::hash(&header[2..]) as u16 != u16::from_le_bytes([base[0], base[1]]) {
            return Err(error("RAR-header-CRC onjuist"));
        }
        position += size;
        match base[2] {
            0x73 if !main && size == 13 && flags & !0x10 == 0 => {
                main = true;
            }
            0x74 if main && size >= 32 => {
                count += 1;
                let packed = u32::from_le_bytes(header[7..11].try_into().unwrap()) as usize;
                let unpacked = u32::from_le_bytes(header[11..15].try_into().unwrap()) as u64;
                let names = u16::from_le_bytes([header[26], header[27]]) as usize;
                let attributes = u32::from_le_bytes(header[28..32].try_into().unwrap());
                total = total.saturating_add(unpacked);
                let directory = flags & 0xe0 == 0xe0;
                if (directory && (packed != 0 || unpacked != 0))
                    || flags & 0x8000 == 0
                    || flags & (0x7 | 0x10 | 0x100 | 0x400) != 0
                    || header[24] > 29
                    || !(0x30..=0x35).contains(&header[25])
                    || names == 0
                    || names > 4096
                    || 32 + names > size
                    || count > 100_000
                    || unpacked > 512 * 1024 * 1024
                    || total > 4 * 1024 * 1024 * 1024
                    || (header[15] == 3
                        && ![0, 0o040000, 0o100000].contains(&(attributes & 0o170000)))
                    || (header[15] != 3 && attributes & 0x400 != 0)
                {
                    return Err(error(
                        "RAR: encryptie/volumes/links/type/versie of groottebudget niet ondersteund",
                    ));
                }
                let data = bytes
                    .get(position..position + packed)
                    .ok_or_else(|| error("Afgebroken RAR-inhoud"))?;
                if header[25] == 0x30
                    && (packed as u64 != unpacked
                        || crc32fast::hash(data)
                            != u32::from_le_bytes(header[16..20].try_into().unwrap()))
                {
                    return Err(error("RAR-bestands-CRC/grootte onjuist"));
                }
                position += packed;
            }
            0x7b if main && flags & !0x4000 == 0 && size == 7 && position == bytes.len() => {
                ended = true;
                break;
            }
            _ => return Err(error("Niet-ondersteunde RAR-header, encryptie of volume")),
        }
    }
    if !main || !ended {
        return Err(error("RAR-hoofdheader of verplichte eindheader ontbreekt"));
    }
    Ok(total)
}
fn decode(path: &Path, expected: FileVersion, root: &Path, c: &Control) -> io::Result<PathBuf> {
    c.check()?;
    version(path, expected)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > 32 * 1024 * 1024 {
        return Err(error("RAR vereist een gewoon bestand van maximaal 32 MiB"));
    }
    let mut bytes = Vec::new();
    (&file).take(32 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 32 * 1024 * 1024 || file_version(&file.metadata()?) != expected {
        return Err(error("RAR te groot of gewijzigd"));
    }
    let limit = preflight(&bytes, c)? + 128 * 1024 * 1024;
    let input = root.join("input.rar");
    fs::write(&input, &bytes)?;
    drop(bytes);
    let output = root.join("decoded.tar");
    let mut argument = std::ffi::OsString::from("@");
    argument.push(&input);
    let mut command = crate::sandbox::archive_command(root)?;
    // -P preserves unsafe member names in the TAR, where our validator rejects them.
    command
        .args(["-c", "-P", "--format", "pax", "-f"])
        .arg(&output)
        .arg(argument)
        .env_remove("TAR_OPTIONS");
    unsafe {
        command.pre_exec(move || {
            let mut old: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut old) != 0 {
                return Err(io::Error::last_os_error());
            }
            let cap = limit.min(old.rlim_cur).min(old.rlim_max);
            let bounded = libc::rlimit {
                rlim_cur: cap,
                rlim_max: cap,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &bounded) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    c.status("RAR4: native conversie naar private TAR; daarna volledige validatie");
    let report = tools::command(command, &[], c)?;
    if !report.trim().is_empty() {
        return Err(error(format!(
            "RAR-conversie gaf waarschuwingen; geweigerd: {report}"
        )));
    }
    version(path, expected)?;
    c.check()?;
    Ok(output)
}
pub(crate) fn inventory(
    path: &Path,
    expected: FileVersion,
    c: &Control,
) -> io::Result<Vec<archive::Entry>> {
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let tar = decode(path, expected, temp.path(), c)?;
    let result = tar_archive::inventory(&tar, file_version(&fs::metadata(&tar)?), c)?;
    version(path, expected)?;
    Ok(result)
}
pub(crate) fn extract_selected(
    source: &archive::Source,
    paths: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
    member_limit: u64,
) -> io::Result<String> {
    c.check()?;
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error("RAR vereist een nieuwe doelmap"));
    }
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(destination.parent().ok_or_else(|| error("Geen doelmap"))?)?;
    let tar = decode(&source.path, source.version, temp.path(), c)?;
    let mut decoded = source.clone();
    decoded.path = tar;
    decoded.version = file_version(&fs::metadata(&decoded.path)?);
    let payload = temp.path().join("payload");
    if paths.is_empty() && tar_archive::inventory(&decoded.path, decoded.version, c)?.is_empty() {
        tar_archive::process(&decoded.path, Some(&payload), &[], c)?;
    } else {
        tar_archive::extract_selected(&decoded, paths, &payload, &[], c, member_limit)?;
    }
    version(&source.path, source.version)?;
    c.check()?;
    files::move_file(&payload, destination, protected)?;
    Ok(format!(
        "RAR4 uitgepakt naar {}; bron behouden, geen metadataherstel",
        destination.display()
    ))
}

#[cfg(test)]
#[path = "rar_archive_tests.rs"]
mod tests;
