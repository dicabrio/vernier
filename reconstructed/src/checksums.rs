//! Portable, unescaped sha256sum lists. All imported file access is anchored to an open directory.
use crate::{
    files,
    operations::{self as ops, Control, error},
};
use std::{
    collections::BTreeSet,
    ffi::CString,
    fs,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

const LIMIT: usize = 4 * 1024 * 1024;
const ITEMS: usize = 100_000;

fn relative(name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.contains(['\\', ':'])
        || name.chars().any(char::is_control)
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(error(
            "Checksumlijst: vereist relatieve namen zonder lege delen, '.', '..', backslash, dubbele punt of controletekens",
        ));
    }
    Ok(PathBuf::from(name))
}

fn open_relative(root: &fs::File, path: &Path) -> io::Result<fs::File> {
    let mut current = root.try_clone()?;
    let parts: Vec<_> = path.components().collect();
    if parts.is_empty() {
        return Err(error("Leeg bestandspad"));
    }
    for (index, part) in parts.iter().enumerate() {
        let std::path::Component::Normal(part) = part else {
            return Err(error("Onveilig bestandspad"));
        };
        let name = CString::new(part.as_bytes())?;
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if index + 1 < parts.len() {
                libc::O_DIRECTORY
            } else {
                0
            };
        // Each descriptor is owned; no component can redirect traversal through a symlink.
        let fd = unsafe { libc::openat(current.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        current = unsafe { fs::File::from_raw_fd(fd) };
    }
    if !current.metadata()?.is_file() {
        return Err(error("Geen gewoon bestand"));
    }
    Ok(current)
}

fn parse(text: &str) -> io::Result<Vec<(String, PathBuf)>> {
    if text.len() > LIMIT {
        return Err(error("Checksumlijst groter dan 4 MiB"));
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let invalid = || {
            error(format!(
                "Ongeldige SHA-256-regel {} (verwacht: 64 hextekens, spatie, spatie/*, relatief pad)",
                index + 1
            ))
        };
        let hash = line
            .get(..64)
            .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(invalid)?;
        if line.as_bytes().get(64) != Some(&b' ')
            || !matches!(line.as_bytes().get(65), Some(b' ' | b'*'))
        {
            return Err(invalid());
        }
        let name = line.get(66..).ok_or_else(invalid)?;
        let path = relative(name)?;
        if !seen.insert(name.to_lowercase()) {
            return Err(error(
                "Dubbele naam in checksumlijst (hoofdletterongevoelig)",
            ));
        }
        entries.push((hash.to_ascii_lowercase(), path));
        if entries.len() > ITEMS {
            return Err(error("Meer dan 100.000 checksums"));
        }
    }
    if entries.is_empty() {
        return Err(error("Checksumlijst bevat geen bestanden"));
    }
    Ok(entries)
}

pub fn create(
    root: &Path,
    sources: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    files::writable(destination, protected)?;
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err(error("Checksumlijst bestaat al; kies een nieuwe naam")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let root = root.canonicalize()?;
    if destination
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?
        != root
    {
        return Err(error(
            "Bewaar de checksumlijst in de basismap van de selectie",
        ));
    }
    let directory = fs::File::open(&root)?;
    let mut paths = BTreeSet::new();
    for source in sources {
        let meta = fs::symlink_metadata(source)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(error(
                "Checksumlijsten volgen geen links of speciale bestanden",
            ));
        }
        let source = source.canonicalize()?;
        if !source.starts_with(&root) {
            return Err(error("Bron ligt buiten de basismap"));
        }
        for path in ops::walk(&source, c)? {
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                continue;
            }
            if !meta.is_file() {
                return Err(error(
                    "Checksumlijsten volgen geen links of speciale bestanden",
                ));
            }
            let name = path
                .strip_prefix(&root)
                .map_err(|_| error("Bron ligt buiten de basismap"))?
                .to_str()
                .ok_or_else(|| error("Checksumlijst vereist UTF-8-bestandsnamen"))?;
            paths.insert(relative(name)?);
            if paths.len() > ITEMS {
                return Err(error("Meer dan 100.000 bestanden"));
            }
        }
    }
    if paths.is_empty() {
        return Err(error("Selectie bevat geen gewone bestanden"));
    }
    let mut text = String::new();
    for path in &paths {
        c.check()?;
        c.status(format!("Checksumlijst: {}", path.display()));
        let sum = ops::checksum_file(open_relative(&directory, path)?, c)?;
        text.push_str(&format!("{sum}  {}\n", path.display()));
        if text.len() > LIMIT {
            return Err(error("Checksumlijst groter dan 4 MiB; beperk de selectie"));
        }
    }
    // Validate exactly the same format we accept, including case-insensitive duplicate names.
    parse(&text)?;
    let mut temp = tempfile::NamedTempFile::new_in(&root)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    c.check()?;
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(format!(
        "SHA-256-lijst gemaakt: {}\n{} bestanden; relatieve paden vanaf {}",
        destination.display(),
        paths.len(),
        root.display()
    ))
}

pub fn verify(list: &Path, c: &Control) -> io::Result<String> {
    c.check()?;
    let root = list
        .parent()
        .ok_or_else(|| error("Geen basismap"))?
        .canonicalize()?;
    let directory = fs::File::open(&root)?;
    let file = open_relative(
        &directory,
        Path::new(list.file_name().ok_or_else(|| error("Geen lijstnaam"))?),
    )?;
    let mut text = String::new();
    file.take(LIMIT as u64 + 1).read_to_string(&mut text)?;
    let entries = parse(&text)?;
    let (mut good, mut changed, mut missing, mut unreadable) = (0, 0, 0, 0);
    let mut details = String::new();
    for (expected, path) in &entries {
        c.check()?;
        c.status(format!("Controleren: {}", path.display()));
        match open_relative(&directory, path).and_then(|file| ops::checksum_file(file, c)) {
            Ok(sum) if &sum == expected => good += 1,
            Ok(_) => {
                changed += 1;
                details.push_str(&format!("VERSCHILT: {}\n", path.display()));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing += 1;
                details.push_str(&format!("ONTBREEKT: {}\n", path.display()));
            }
            Err(e) => {
                c.check()?;
                unreadable += 1;
                details.push_str(&format!("NIET GECONTROLEERD: {} — {e}\n", path.display()));
            }
        }
    }
    Ok(format!(
        "{}\n{} vermeldingen: {good} gelijk, {changed} verschillend, {missing} ontbrekend, {unreadable} niet leesbaar/geweigerd.\nNiet-vermelde bestanden zijn niet gecontroleerd.\n{details}",
        if good == entries.len() {
            "ALLE VERMELDE BESTANDEN GELIJK"
        } else {
            "CONTROLE NIET GESLAAGD"
        },
        entries.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_roundtrip_changes_missing_paths_links_and_cancellation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let dir = root.join("folder");
        fs::create_dir(&dir)?;
        fs::write(dir.join("space é.txt"), "example")?;
        fs::write(dir.join("binary"), b"\0\xff")?;
        let list = root.join("SHA256SUMS");
        let c = Control::default();
        create(&root, std::slice::from_ref(&dir), &list, &[], &c)?;
        assert!(verify(&list, &c)?.starts_with("ALLE VERMELDE"));
        let native = std::process::Command::new("/usr/bin/shasum")
            .current_dir(&root)
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .output()?;
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        let native = std::process::Command::new("/usr/bin/shasum")
            .current_dir(&root)
            .args(["-a", "256", "-b", "folder/space é.txt", "folder/binary"])
            .output()?;
        assert!(native.status.success());
        let native_list = root.join("native.sha256");
        fs::write(&native_list, native.stdout)?;
        assert!(verify(&native_list, &c)?.starts_with("ALLE VERMELDE"));
        assert!(create(&root, std::slice::from_ref(&dir), &list, &[], &c).is_err());
        fs::write(dir.join("space é.txt"), "changed")?;
        fs::remove_file(dir.join("binary"))?;
        let report = verify(&list, &c)?;
        assert!(report.contains("1 verschillend, 1 ontbrekend"));
        let hash = "0".repeat(64);
        for name in [
            "../outside",
            "/etc/passwd",
            "a/../../b",
            "a//b",
            "a/./b",
            "C:/file",
            "back\\slash",
        ] {
            assert!(parse(&format!("{hash}  {name}\n")).is_err());
        }
        assert!(parse(&format!("{hash}  a\n{hash} *A\n")).is_err());
        assert!(parse("not a checksum").is_err());
        assert!(parse("").is_err());
        assert_eq!(
            parse(&format!("{} *space é.txt\r\n", "A".repeat(64)))?[0].0,
            "a".repeat(64)
        );
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("secret"), "outside data")?;
        std::os::unix::fs::symlink(outside.path(), root.join("alias"))?;
        fs::write(&list, format!("{hash}  alias/secret\n"))?;
        let report = verify(&list, &c)?;
        assert!(report.contains("NIET GECONTROLEERD"));
        assert!(!report.starts_with("ALLE VERMELDE"));
        std::os::unix::fs::symlink(&list, root.join("list-link"))?;
        assert!(verify(&root.join("list-link"), &c).is_err());
        let blocked = root.join("blocked.sha256");
        assert!(
            create(
                &root,
                std::slice::from_ref(&dir),
                &blocked,
                std::slice::from_ref(&root),
                &c
            )
            .is_err()
        );
        assert!(!blocked.exists());
        let fifo = root.join("pipe");
        let name = CString::new(fifo.as_os_str().as_bytes())?;
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        fs::write(&list, format!("{hash}  pipe\n"))?;
        assert!(verify(&list, &c)?.contains("NIET GECONTROLEERD"));
        assert!(ops::checksum(&fifo, &c).is_err());
        fs::write(&list, format!("{hash}  file\n{}", "\n".repeat(LIMIT)))?;
        assert!(verify(&list, &c).is_err());
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(create(&root, &[dir], &blocked, &[], &c).is_err());
        assert!(!blocked.exists());
        assert!(verify(&list, &c).is_err());
        Ok(())
    }
}
