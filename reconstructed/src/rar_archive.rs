//! Read-only RAR4/RAR5, ISO, CAB, LHA, XAR/PKG, CPIO and gz/bz2/xz/lzma streams -> private TAR
//! via sandboxed macOS libarchive (bsdtar) or Apple gzip; never extract with the native tool.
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

const MEMBER: u64 = 512 * 1024 * 1024;
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
/// Converting a multi-GiB ISO/PKG takes longer than the usual 120 s external-process limit.
const CONVERT_SECONDS: u64 = 600;
const ENCRYPTED: &str =
    "Versleutelde RAR wordt niet ondersteund (de macOS-lezer kent geen RAR-wachtwoorden)";
const VOLUMES: &str = "RAR-volumes (.partN.rar) worden niet ondersteund";

#[derive(Clone, Copy)]
enum Route {
    /// Archive formats read by libarchive (bsdtar) inside the sandbox.
    Libarchive,
    /// Compressed TAR: sandboxed Apple gzip decompresses, our TAR validator reads the result.
    Tar,
    /// One compressed file: decompressed, then wrapped as a single TAR member.
    Stream,
}
fn route(path: &Path) -> Option<Route> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| name.ends_with(s));
    if tar_archive::supported(path) {
        None
    } else if ends(&[".tbz", ".tbz2", ".tar.bz2", ".txz", ".tar.xz"]) {
        Some(Route::Tar)
    } else if ends(&[".gz", ".bz2", ".xz", ".lzma"]) {
        Some(Route::Stream)
    } else if ends(&[
        ".rar", ".iso", ".cab", ".lha", ".lzh", ".xar", ".pkg", ".cpio",
    ]) {
        Some(Route::Libarchive)
    } else {
        None
    }
}
/// Read-only formats of this module; every caller treats them as "native route, no output".
pub fn supported(path: &Path) -> bool {
    route(path).is_some()
}
fn version(path: &Path, expected: FileVersion) -> io::Result<()> {
    if file_version(&fs::symlink_metadata(path)?) != expected {
        return Err(error("Archiefbron gewijzigd"));
    }
    Ok(())
}
// Pin the container by magic bytes: libarchive would otherwise bid mtree on arbitrary text,
// and mtree specs pull file content from disk paths.
fn magic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.to_string_lossy().to_ascii_lowercase();
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| name.ends_with(s));
    let ok = if ends(&[".rar"]) {
        bytes.starts_with(b"Rar!\x1a\x07\x00") || bytes.starts_with(b"Rar!\x1a\x07\x01\x00")
    } else if ends(&[".iso"]) {
        bytes.get(0x8001..0x8006) == Some(b"CD001")
    } else if ends(&[".cab"]) {
        bytes.starts_with(b"MSCF")
    } else if ends(&[".lha", ".lzh"]) {
        bytes.len() > 21
            && bytes[2] == b'-'
            && matches!(&bytes[3..5], b"lh" | b"lz")
            && bytes[6] == b'-'
    } else if ends(&[".xar", ".pkg"]) {
        bytes.starts_with(b"xar!")
    } else if ends(&[".cpio"]) {
        [
            &b"070707"[..],
            b"070701",
            b"070702",
            b"\xc7\x71",
            b"\x71\xc7",
        ]
        .iter()
        .any(|m| bytes.starts_with(m))
    } else if ends(&[".gz"]) {
        bytes.starts_with(b"\x1f\x8b")
    } else if ends(&[".bz2", ".tbz", ".tbz2"]) {
        bytes.starts_with(b"BZh")
    } else if ends(&[".xz", ".txz"]) {
        bytes.starts_with(b"\xfd7zXZ\x00")
    } else if ends(&[".lzma"]) {
        bytes.len() >= 13 && bytes[0] < 225
    } else {
        false
    };
    if !ok {
        return Err(error(
            "Bestandsinhoud past niet bij de extensie; ander formaat geweigerd",
        ));
    }
    Ok(())
}
// shortcut: reject unknown RAR4 records instead of guessing their budgets.
fn preflight(bytes: &[u8], c: &Control) -> io::Result<u64> {
    if !bytes.starts_with(b"Rar!\x1a\x07\x00") {
        return Err(error("Geen RAR4-signatuur"));
    }
    let mut position = 7;
    let mut main = false;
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
            0x73 if !main && size >= 13 => {
                if flags & 0x80 != 0 {
                    return Err(error(ENCRYPTED));
                }
                if flags & 0x101 != 0 {
                    return Err(error(VOLUMES));
                }
                main = true;
            }
            kind @ (0x74 | 0x7a) if main && size >= 32 => {
                if flags & 0x404 != 0 {
                    return Err(error(ENCRYPTED));
                }
                if flags & 0x3 != 0 {
                    return Err(error(VOLUMES));
                }
                if flags & 0x10 != 0 {
                    return Err(error(
                        "Solid RAR4 wordt niet ondersteund door de macOS-lezer (RAR5-solid wel)",
                    ));
                }
                let packed = u32::from_le_bytes(header[7..11].try_into().unwrap()) as usize;
                let unpacked = u32::from_le_bytes(header[11..15].try_into().unwrap()) as u64;
                let names = u16::from_le_bytes([header[26], header[27]]) as usize;
                let attributes = u32::from_le_bytes(header[28..32].try_into().unwrap());
                if flags & 0x8000 == 0 || flags & 0x100 != 0 || names == 0 || 32 + names > size {
                    return Err(error("RAR: ongeldige of 64-bits bestandsheader"));
                }
                let data = bytes
                    .get(position..position + packed)
                    .ok_or_else(|| error("Afgebroken RAR-inhoud"))?;
                position += packed;
                if kind == 0x7a {
                    continue; // Service record (comment, recovery record): never extracted.
                }
                count += 1;
                total = total.saturating_add(unpacked);
                let directory = flags & 0xe0 == 0xe0;
                if (directory && (packed != 0 || unpacked != 0))
                    || header[24] > 29
                    || !(0x30..=0x35).contains(&header[25])
                    || names > 4096
                    || count > 100_000
                    || unpacked > MEMBER
                    || total > TOTAL
                    || (header[15] == 3
                        && ![0, 0o040000, 0o100000].contains(&(attributes & 0o170000)))
                    || (header[15] != 3 && attributes & 0x400 != 0)
                {
                    return Err(error(
                        "RAR: links/type/versie of groottebudget niet ondersteund",
                    ));
                }
                if header[25] == 0x30
                    && (packed as u64 != unpacked
                        || crc32fast::hash(data)
                            != u32::from_le_bytes(header[16..20].try_into().unwrap()))
                {
                    return Err(error("RAR-bestands-CRC/grootte onjuist"));
                }
            }
            0x7b if main => {
                if flags & 0x1 != 0 {
                    return Err(error(VOLUMES));
                }
                break;
            }
            _ => return Err(error("Niet-ondersteunde RAR-header")),
        }
    }
    if !main {
        return Err(error("RAR-hoofdheader ontbreekt"));
    }
    Ok(total)
}
fn vint(bytes: &[u8], position: &mut usize) -> io::Result<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes
            .get(*position)
            .ok_or_else(|| error("Afgebroken RAR5-header"))?;
        *position += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(error("Ongeldig RAR5-getal"))
}
// libarchive 3.7.4 silently drops split members and copies encrypted RAR5 data as-is,
// so volumes and encryption are refused here before bsdtar runs.
fn preflight5(bytes: &[u8], c: &Control) -> io::Result<u64> {
    if !bytes.starts_with(b"Rar!\x1a\x07\x01\x00") {
        return Err(error("Geen RAR5-signatuur"));
    }
    let mut position = 8;
    let mut main = false;
    let mut count = 0;
    let mut total = 0u64;
    while position < bytes.len() {
        c.check()?;
        let crc = bytes
            .get(position..position + 4)
            .ok_or_else(|| error("Afgebroken RAR5-header"))?;
        let crc = u32::from_le_bytes(crc.try_into().unwrap());
        let mut p = position + 4;
        let size = vint(bytes, &mut p)?;
        if size == 0 || size > 2 * 1024 * 1024 {
            return Err(error("Ongeldige RAR5-headerlengte"));
        }
        let end = p + size as usize;
        let header = bytes
            .get(position + 4..end)
            .ok_or_else(|| error("Afgebroken RAR5-header"))?;
        if crc32fast::hash(header) != crc {
            return Err(error("RAR5-header-CRC onjuist"));
        }
        let block = &bytes[..end];
        let kind = vint(block, &mut p)?;
        let flags = vint(block, &mut p)?;
        let extra = if flags & 1 != 0 {
            vint(block, &mut p)?
        } else {
            0
        };
        let data = if flags & 2 != 0 {
            vint(block, &mut p)?
        } else {
            0
        };
        if flags & 0x18 != 0 {
            return Err(error(VOLUMES));
        }
        let extra_start = usize::try_from(extra)
            .ok()
            .and_then(|extra| end.checked_sub(extra))
            .filter(|start| *start >= p)
            .ok_or_else(|| error("Ongeldig RAR5-extragebied"))?;
        match kind {
            1 if !main => {
                if vint(block, &mut p)? & 1 != 0 {
                    return Err(error(VOLUMES));
                }
                main = true;
            }
            2 | 3 if main => {
                let mut record = extra_start;
                while record < end {
                    let length = vint(block, &mut record)? as usize;
                    let next = record
                        .checked_add(length)
                        .filter(|next| *next <= end && length > 0)
                        .ok_or_else(|| error("Ongeldig RAR5-extrarecord"))?;
                    match vint(block, &mut record)? {
                        1 => return Err(error(ENCRYPTED)),
                        5 => {
                            return Err(error(
                                "RAR-links (symlink/hardlink/bestandskopie) worden niet ondersteund",
                            ));
                        }
                        _ => {}
                    }
                    record = next;
                }
                if kind == 2 {
                    let file_flags = vint(block, &mut p)?;
                    let unpacked = vint(block, &mut p)?;
                    count += 1;
                    total = total.saturating_add(unpacked);
                    if file_flags & 8 != 0 || unpacked > MEMBER || total > TOTAL || count > 100_000
                    {
                        return Err(error(
                            "RAR5: onbekende grootte of groottebudget overschreden",
                        ));
                    }
                }
            }
            4 => return Err(error(ENCRYPTED)),
            5 if main => {
                if vint(block, &mut p)? & 1 != 0 {
                    return Err(error(VOLUMES));
                }
                return Ok(total);
            }
            _ => return Err(error("Niet-ondersteunde RAR5-header")),
        }
        position = usize::try_from(data)
            .ok()
            .and_then(|data| end.checked_add(data))
            .filter(|next| *next <= bytes.len())
            .ok_or_else(|| error("Afgebroken RAR5-inhoud"))?;
    }
    if !main {
        return Err(error("RAR5-hoofdheader ontbreekt"));
    }
    Ok(total)
}
fn limit_output(command: &mut std::process::Command, limit: u64) {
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
}
fn refuse(report: &str) -> io::Error {
    if report.to_ascii_lowercase().contains("crypt") {
        error("Versleuteld archief: de macOS-lezer ondersteunt geen wachtwoorden; geweigerd")
    } else {
        error(format!(
            "Archiefconversie mislukt of gaf waarschuwingen; geweigerd: {report}"
        ))
    }
}
/// Sandboxed Apple gzip (gzip/bzip2/xz) or in-process bounded LZMA of `source` into `root/input`.
fn decompress(source: &Path, head: &[u8], root: &Path, limit: u64, c: &Control) -> io::Result<PathBuf> {
    let output = root.join("input");
    let suffix = if head.starts_with(b"\x1f\x8b") {
        "gz"
    } else if head.starts_with(b"BZh") {
        "bz2"
    } else if head.starts_with(b"\xfd7zXZ\x00") {
        "xz"
    } else {
        c.status("LZMA uitpakken met 64 MiB decoderbudget");
        let reader = lzma_rust2::LzmaReader::new_mem_limit(io::BufReader::new(fs::File::open(source)?), 64 * 1024, None)
            .map_err(|e| error(format!("Ongeldige LZMA-stroom: {e}")))?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&output)?;
        let mut reader = Checked {
            inner: reader,
            control: c,
        }
        .take(limit + 1);
        if io::copy(&mut reader, &mut file)? > limit {
            return Err(error("Uitgepakte stroom groter dan toegestaan"));
        }
        return Ok(output);
    };
    let input = root.join(format!("input.{suffix}"));
    fs::rename(source, &input)?;
    let mut command = crate::sandbox::decompress_command(root)?;
    command
        .args(["-d", "-f", "--"])
        .arg(&input)
        .env_remove("GZIP");
    limit_output(&mut command, limit);
    c.status("Native decompressie in sandbox; daarna volledige validatie");
    let report = tools::command_timeout(command, &[], c, CONVERT_SECONDS)
        .map_err(|e| error(format!("Decompressie mislukt, corrupt of te groot: {e}")))?;
    if !report.trim().is_empty() || !output.is_file() {
        return Err(refuse(&report));
    }
    Ok(output)
}
/// Read-only private mapping of our own snapshot, so header checks need no RAM copy.
pub(crate) struct Mapped {
    ptr: *mut libc::c_void,
    len: usize,
}
impl Mapped {
    pub(crate) fn new(file: &fs::File) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        let len = usize::try_from(file.metadata()?.len()).map_err(|_| error("Archief te groot"))?;
        if len == 0 {
            return Ok(Self { ptr: std::ptr::null_mut(), len: 0 });
        }
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { ptr, len })
    }
}
impl std::ops::Deref for Mapped {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        if self.len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) } }
    }
}
impl Drop for Mapped {
    fn drop(&mut self) {
        if self.len != 0 {
            unsafe { libc::munmap(self.ptr, self.len) };
        }
    }
}
struct Checked<'a, R> {
    inner: R,
    control: &'a Control,
}
impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.control.check()?;
        self.inner
            .read(out)
            .map_err(|e| error(format!("Ongeldige LZMA-stroom: {e}")))
    }
}
fn decode(path: &Path, expected: FileVersion, root: &Path, c: &Control) -> io::Result<PathBuf> {
    c.check()?;
    version(path, expected)?;
    let route = route(path).ok_or_else(|| error("Niet-ondersteund archiefformaat"))?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > TOTAL {
        return Err(error("Archief vereist een gewoon bestand van maximaal 4 GiB"));
    }
    // Private snapshot inside the sandbox root; the original is never read again after this copy.
    let source = root.join("source");
    {
        let mut snapshot = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&source)?;
        let mut reader = Checked { inner: &file, control: c }.take(TOTAL + 1);
        c.status("Archief kopiëren naar private momentopname");
        if io::copy(&mut reader, &mut snapshot)? > TOTAL {
            return Err(error("Archief groter dan 4 GiB"));
        }
        snapshot.sync_all()?;
    }
    if file_version(&file.metadata()?) != expected {
        return Err(error("Archief gewijzigd tijdens kopiëren"));
    }
    let snapshot = fs::File::open(&source)?;
    let bytes = Mapped::new(&snapshot)?;
    magic(path, &bytes)?;
    let output = root.join("decoded.tar");
    match route {
        Route::Tar => {
            let head = bytes[..bytes.len().min(16)].to_vec();
            drop(bytes);
            let data = decompress(&source, &head, root, TOTAL + 128 * 1024 * 1024, c)?;
            fs::rename(data, &output)?;
        }
        Route::Stream => {
            let head = bytes[..bytes.len().min(16)].to_vec();
            drop(bytes);
            let data = decompress(&source, &head, root, MEMBER, c)?;
            let stem = path.file_stem().ok_or_else(|| error("Geen bestandsnaam"))?;
            let name = tar_archive::safe(Path::new(stem))?;
            if name.components().count() != 1 {
                return Err(error("Onveilige bestandsnaam"));
            }
            let mut header = tar::Header::new_gnu();
            header.set_size(fs::metadata(&data)?.len());
            header.set_mode(0o644);
            header.set_mtime(0);
            let mut builder = tar::Builder::new(
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&output)?,
            );
            builder.append_data(&mut header, name, fs::File::open(&data)?)?;
            builder.into_inner()?.sync_all()?;
            fs::remove_file(data)?;
        }
        Route::Libarchive => {
            let total = if bytes.starts_with(b"Rar!\x1a\x07\x00") {
                preflight(&bytes, c)?
            } else if bytes.starts_with(b"Rar!\x1a\x07\x01\x00") {
                preflight5(&bytes, c)?
            } else {
                TOTAL
            };
            drop(bytes);
            let mut argument = std::ffi::OsString::from("@");
            argument.push(&source);
            let mut command = crate::sandbox::archive_command(root)?;
            // -P preserves unsafe member names in the TAR, where our validator rejects them.
            command
                .args(["-c", "-P", "--format", "pax", "-f"])
                .arg(&output)
                .arg(argument)
                .env_remove("TAR_OPTIONS");
            limit_output(&mut command, total + 128 * 1024 * 1024);
            c.status("Native macOS-lezer: conversie naar private TAR; daarna volledige validatie");
            let report = tools::command_timeout(command, &[], c, CONVERT_SECONDS).map_err(|e| refuse(&e.to_string()))?;
            if !report.trim().is_empty() {
                return Err(refuse(&report));
            }
        }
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
        return Err(error("Uitpakken vereist een nieuwe doelmap"));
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
        "Archief uitgepakt naar {}; bron behouden, geen metadataherstel",
        destination.display()
    ))
}

#[cfg(test)]
#[path = "rar_archive_tests.rs"]
mod tests;
