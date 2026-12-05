//! Checksum files like Total Commander cm_CRCcreate/cm_CRCcheck: SFV (CRC32) and GNU-style
//! MD5/SHA-1/SHA-256/SHA-512/BLAKE3 lists. All imported file access is anchored to an open directory.
use crate::{
    files,
    operations::{self as ops, Control, error},
};
use sha2::Digest;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Crc32,
    Md5,
    Sha1,
    Sha256,
    Sha512,
    Blake3,
}

impl Algorithm {
    pub const ALL: [Algorithm; 6] = [
        Algorithm::Crc32,
        Algorithm::Md5,
        Algorithm::Sha1,
        Algorithm::Sha256,
        Algorithm::Sha512,
        Algorithm::Blake3,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Algorithm::Crc32 => "CRC32",
            Algorithm::Md5 => "MD5",
            Algorithm::Sha1 => "SHA-1",
            Algorithm::Sha256 => "SHA-256",
            Algorithm::Sha512 => "SHA-512",
            Algorithm::Blake3 => "BLAKE3",
        }
    }
    /// Extension of created checksum files (CRC32 is written as SFV).
    pub fn extension(self) -> &'static str {
        match self {
            Algorithm::Crc32 => "sfv",
            Algorithm::Md5 => "md5",
            Algorithm::Sha1 => "sha1",
            Algorithm::Sha256 => "sha256",
            Algorithm::Sha512 => "sha512",
            Algorithm::Blake3 => "blake3",
        }
    }
    fn hex_len(self) -> usize {
        match self {
            Algorithm::Crc32 => 8,
            Algorithm::Md5 => 32,
            Algorithm::Sha1 => 40,
            Algorithm::Sha256 | Algorithm::Blake3 => 64,
            Algorithm::Sha512 => 128,
        }
    }
    fn from_extension(path: &Path) -> Option<Algorithm> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Algorithm::ALL
            .into_iter()
            .find(|a| a.extension() == extension)
    }
}

fn digest<D: Digest>(file: fs::File, c: &Control) -> io::Result<String> {
    let mut hash = D::new();
    ops::read_checked(file, c, u64::MAX, |bytes| hash.update(bytes))?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Lowercase hex digest of an already opened regular file.
fn hash_file(file: fs::File, algorithm: Algorithm, c: &Control) -> io::Result<String> {
    match algorithm {
        Algorithm::Crc32 => {
            let mut hash = crc32fast::Hasher::new();
            ops::read_checked(file, c, u64::MAX, |bytes| hash.update(bytes))?;
            Ok(format!("{:08x}", hash.finalize()))
        }
        Algorithm::Md5 => digest::<md5::Md5>(file, c),
        Algorithm::Sha1 => digest::<sha1::Sha1>(file, c),
        Algorithm::Sha256 => digest::<sha2::Sha256>(file, c),
        Algorithm::Sha512 => digest::<sha2::Sha512>(file, c),
        Algorithm::Blake3 => {
            let mut hash = blake3::Hasher::new();
            ops::read_checked(file, c, u64::MAX, |bytes| {
                hash.update(bytes);
            })?;
            Ok(hash.finalize().to_hex().to_string())
        }
    }
}

fn relative(name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || name.contains(':')
        || name
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r'))
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(error(
            "Checksumlijst: vereist relatieve namen zonder lege delen, '.', '..', dubbele punt of controletekens",
        ));
    }
    Ok(PathBuf::from(name))
}

/// Report form of a name: line breaks from GNU-escaped names stay visible.
fn shown(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('\n', "\\n")
        .replace('\r', "\\r")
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

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// GNU coreutils name escaping: only `\\`, `\n` and `\r` exist.
fn unescape(name: &str) -> Option<String> {
    let mut result = String::new();
    let mut chars = name.chars();
    while let Some(ch) = chars.next() {
        result.push(match ch {
            '\\' => match chars.next()? {
                '\\' => '\\',
                'n' => '\n',
                'r' => '\r',
                _ => return None,
            },
            ch => ch,
        });
    }
    Some(result)
}

/// `hex *name`, `hex  name`, `md5 -r` style `hex name`, or `\hex  escaped-name`.
fn gnu_line(line: &str, len: usize) -> Option<(&str, String)> {
    let (escaped, line) = match line.strip_prefix('\\') {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let hash = line.get(..len).filter(|hash| is_hex(hash, len))?;
    let rest = line.get(len..)?.strip_prefix(' ')?;
    let name = rest.strip_prefix([' ', '*']).unwrap_or(rest);
    // Unescaped backslashes only come from Windows/TC lists, where they separate folders.
    let name = if escaped {
        unescape(name)?
    } else {
        name.replace('\\', "/")
    };
    Some((hash, name))
}

/// `name CRC32` with `;` comment lines, as written by TC and other SFV tools.
fn sfv_line(line: &str) -> Option<(&str, String)> {
    let (name, hash) = line.rsplit_once(' ')?;
    is_hex(hash, 8).then(|| (hash, name.replace('\\', "/")))
}

/// Chooses the algorithm from the extension, else from the first entry's shape
/// (64 hex characters without a `.blake3` extension count as SHA-256).
fn detect(list: &Path, text: &str) -> io::Result<Algorithm> {
    if let Some(algorithm) = Algorithm::from_extension(list) {
        return Ok(algorithm);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let line = text
        .lines()
        .find(|line| !line.is_empty() && !line.starts_with(';'))
        .unwrap_or_default();
    for algorithm in [
        Algorithm::Md5,
        Algorithm::Sha1,
        Algorithm::Sha256,
        Algorithm::Sha512,
    ] {
        if gnu_line(line, algorithm.hex_len()).is_some() {
            return Ok(algorithm);
        }
    }
    if sfv_line(line).is_some() {
        return Ok(Algorithm::Crc32);
    }
    Err(error(
        "Onbekend checksumformaat; verwacht SFV, MD5, SHA-1, SHA-256, SHA-512 of BLAKE3",
    ))
}

fn parse(text: &str, algorithm: Algorithm) -> io::Result<Vec<(String, PathBuf)>> {
    if text.len() > LIMIT {
        return Err(error("Checksumlijst groter dan 4 MiB"));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let sfv = algorithm == Algorithm::Crc32;
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || (sfv && line.starts_with(';')) {
            continue;
        }
        let parsed = if sfv {
            sfv_line(line)
        } else {
            gnu_line(line, algorithm.hex_len())
        };
        let (hash, name) = parsed.ok_or_else(|| {
            error(if sfv {
                format!(
                    "Ongeldige SFV-regel {} (verwacht: relatief pad, spatie, 8 hextekens)",
                    index + 1
                )
            } else {
                format!(
                    "Ongeldige {}-regel {} (verwacht: {} hextekens, spatie, spatie/*, relatief pad)",
                    algorithm.label(),
                    index + 1,
                    algorithm.hex_len()
                )
            })
        })?;
        let path = relative(&name)?;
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

fn line(algorithm: Algorithm, hash: &str, name: &str) -> io::Result<String> {
    let special = name.contains(['\\', '\n', '\r']);
    if algorithm == Algorithm::Crc32 {
        if special || name.starts_with(';') {
            return Err(error(format!(
                "SFV kan '{}' niet opslaan (backslash, regeleinde of beginnende ';'); kies een ander algoritme",
                shown(Path::new(name))
            )));
        }
        return Ok(format!("{name} {}\n", hash.to_ascii_uppercase()));
    }
    Ok(if special {
        let name = name
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        format!("\\{hash}  {name}\n")
    } else {
        format!("{hash}  {name}\n")
    })
}

fn absent(path: &Path, protected: &[PathBuf]) -> io::Result<()> {
    files::writable(path, protected)?;
    match fs::symlink_metadata(path) {
        Ok(_) => Err(error(format!(
            "Checksumbestand bestaat al: {}; kies een nieuwe naam",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn publish(text: &str, destination: &Path, c: &Control) -> io::Result<()> {
    let directory = destination.parent().ok_or_else(|| error("Geen doelmap"))?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    c.check()?;
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(())
}

/// Regular files of the selection (folders recursively) as relative paths below `root`.
fn collect(root: &Path, sources: &[PathBuf], c: &Control) -> io::Result<BTreeSet<PathBuf>> {
    let mut paths = BTreeSet::new();
    for source in sources {
        let meta = fs::symlink_metadata(source)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(error(
                "Checksumlijsten volgen geen links of speciale bestanden",
            ));
        }
        let source = source.canonicalize()?;
        if !source.starts_with(root) {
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
                .strip_prefix(root)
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
    Ok(paths)
}

/// One list for the whole selection at `destination` (inside `root`, relative paths), or with
/// `per_file` a `name.ext.<extension>` next to every file; `destination` is then ignored.
/// Never overwrites existing files.
pub fn create(
    sources: &[PathBuf],
    root: &Path,
    destination: &Path,
    algorithm: Algorithm,
    per_file: bool,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    let root = root.canonicalize()?;
    if !per_file {
        absent(destination, protected)?;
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
    }
    let directory = fs::File::open(&root)?;
    let paths = collect(&root, sources, c)?;
    let label = algorithm.label();
    if per_file {
        let targets: Vec<PathBuf> = paths
            .iter()
            .map(|path| {
                let mut name = path.as_os_str().to_owned();
                name.push(format!(".{}", algorithm.extension()));
                root.join(name)
            })
            .collect();
        // Check every target first so an existing file stops the job before anything is written.
        for target in &targets {
            absent(target, protected)?;
        }
        for (path, target) in paths.iter().zip(&targets) {
            c.check()?;
            c.status(format!("{label}: {}", shown(path)));
            let sum = hash_file(open_relative(&directory, path)?, algorithm, c)?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let text = line(algorithm, &sum, name)?;
            parse(&text, algorithm)?;
            publish(&text, target, c)?;
        }
        return Ok(format!(
            "{} {label}-bestanden (.{}) gemaakt naast de bronbestanden in {}",
            targets.len(),
            algorithm.extension(),
            root.display()
        ));
    }
    let mut text = String::new();
    for path in &paths {
        c.check()?;
        c.status(format!("{label}-lijst: {}", shown(path)));
        let sum = hash_file(open_relative(&directory, path)?, algorithm, c)?;
        text.push_str(&line(algorithm, &sum, path.to_str().unwrap_or_default())?);
        if text.len() > LIMIT {
            return Err(error("Checksumlijst groter dan 4 MiB; beperk de selectie"));
        }
    }
    // Validate exactly the same format we accept, including case-insensitive duplicate names.
    parse(&text, algorithm)?;
    publish(&text, destination, c)?;
    Ok(format!(
        "{label}-lijst gemaakt: {}\n{} bestanden; relatieve paden vanaf {}",
        destination.display(),
        paths.len(),
        root.display()
    ))
}

/// Verifies any supported checksum file; names are resolved relative to the list's folder.
pub fn verify_any(list: &Path, c: &Control) -> io::Result<String> {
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
    file.take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => {
                error("Checksumlijst is geen UTF-8; ANSI-lijsten worden niet ondersteund")
            }
            _ => e,
        })?;
    let algorithm = detect(list, &text)?;
    let entries = parse(&text, algorithm)?;
    let (mut good, mut changed, mut missing, mut unreadable) = (0, 0, 0, 0);
    let (mut details, mut equal) = (String::new(), String::new());
    for (expected, path) in &entries {
        c.check()?;
        c.status(format!("Controleren: {}", shown(path)));
        match open_relative(&directory, path).and_then(|file| hash_file(file, algorithm, c)) {
            Ok(sum) if &sum == expected => {
                good += 1;
                equal.push_str(&format!("GELIJK: {}\n", shown(path)));
            }
            Ok(_) => {
                changed += 1;
                details.push_str(&format!("VERSCHILT: {}\n", shown(path)));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing += 1;
                details.push_str(&format!("ONTBREEKT: {}\n", shown(path)));
            }
            Err(e) => {
                c.check()?;
                unreadable += 1;
                details.push_str(&format!("NIET GECONTROLEERD: {} — {e}\n", shown(path)));
            }
        }
    }
    Ok(format!(
        "{}\n{} {}-vermeldingen: {good} gelijk, {changed} verschillend, {missing} ontbrekend, {unreadable} niet leesbaar/geweigerd.\nNiet-vermelde bestanden zijn niet gecontroleerd.\n{details}{equal}",
        if good == entries.len() {
            "ALLE VERMELDE BESTANDEN GELIJK"
        } else {
            "CONTROLE NIET GESLAAGD"
        },
        entries.len(),
        algorithm.label(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sha256(
        sources: &[PathBuf],
        root: &Path,
        list: &Path,
        protected: &[PathBuf],
        c: &Control,
    ) -> io::Result<String> {
        create(sources, root, list, Algorithm::Sha256, false, protected, c)
    }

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
        sha256(std::slice::from_ref(&dir), &root, &list, &[], &c)?;
        assert!(verify_any(&list, &c)?.starts_with("ALLE VERMELDE"));
        let native = Command::new("/usr/bin/shasum")
            .current_dir(&root)
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .output()?;
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        let native = Command::new("/usr/bin/shasum")
            .current_dir(&root)
            .args(["-a", "256", "-b", "folder/space é.txt", "folder/binary"])
            .output()?;
        assert!(native.status.success());
        let native_list = root.join("native.sha256");
        fs::write(&native_list, native.stdout)?;
        assert!(verify_any(&native_list, &c)?.starts_with("ALLE VERMELDE"));
        assert!(sha256(std::slice::from_ref(&dir), &root, &list, &[], &c).is_err());
        fs::write(dir.join("space é.txt"), "changed")?;
        fs::remove_file(dir.join("binary"))?;
        let report = verify_any(&list, &c)?;
        assert!(report.contains("1 verschillend, 1 ontbrekend"));
        let hash = "0".repeat(64);
        let parse = |text: &str| parse(text, Algorithm::Sha256);
        for name in [
            "../outside",
            "/etc/passwd",
            "a/../../b",
            "a//b",
            "a/./b",
            "C:/file",
            "..\\outside",
            "tab\there",
        ] {
            assert!(parse(&format!("{hash}  {name}\n")).is_err(), "{name}");
        }
        // TC writes Windows separators in unescaped lists.
        assert_eq!(
            parse(&format!("{hash}  back\\slash\n"))?[0].1,
            PathBuf::from("back/slash")
        );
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
        let report = verify_any(&list, &c)?;
        assert!(report.contains("NIET GECONTROLEERD"));
        assert!(!report.starts_with("ALLE VERMELDE"));
        std::os::unix::fs::symlink(&list, root.join("list-link"))?;
        assert!(verify_any(&root.join("list-link"), &c).is_err());
        let blocked = root.join("blocked.sha256");
        assert!(
            sha256(
                std::slice::from_ref(&dir),
                &root,
                &blocked,
                std::slice::from_ref(&root),
                &c
            )
            .is_err()
        );
        assert!(
            create(
                std::slice::from_ref(&dir),
                &root,
                &blocked,
                Algorithm::Md5,
                true,
                std::slice::from_ref(&root),
                &c
            )
            .is_err()
        );
        assert!(!blocked.exists() && !dir.join("space é.txt.md5").exists());
        let fifo = root.join("pipe");
        let name = CString::new(fifo.as_os_str().as_bytes())?;
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        fs::write(&list, format!("{hash}  pipe\n"))?;
        assert!(verify_any(&list, &c)?.contains("NIET GECONTROLEERD"));
        assert!(ops::checksum(&fifo, &c).is_err());
        fs::write(&list, format!("{hash}  file\n{}", "\n".repeat(LIMIT)))?;
        assert!(verify_any(&list, &c).is_err());
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(sha256(std::slice::from_ref(&dir), &root, &blocked, &[], &c).is_err());
        assert!(
            create(
                &[dir.clone()],
                &root,
                &blocked,
                Algorithm::Blake3,
                true,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!blocked.exists() && !dir.join("space é.txt.blake3").exists());
        assert!(verify_any(&list, &c).is_err());
        Ok(())
    }

    #[test]
    fn every_algorithm_vectors_roundtrip_per_file_and_native_tools() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let abc = root.join("abc");
        let dir = root.join("sub");
        fs::write(&abc, "abc")?;
        fs::create_dir(&dir)?;
        fs::write(dir.join("b c.txt"), "second")?;
        let c = Control::default();
        for (algorithm, expected) in [
            (Algorithm::Crc32, "352441c2"),
            (Algorithm::Md5, "900150983cd24fb0d6963f7d28e17f72"),
            (Algorithm::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                Algorithm::Sha256,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                Algorithm::Sha512,
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
            (
                Algorithm::Blake3,
                "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
            ),
        ] {
            assert_eq!(hash_file(fs::File::open(&abc)?, algorithm, &c)?, expected);
            let extension = algorithm.extension();
            let list = root.join(format!("ALL.{extension}"));
            let sources = [abc.clone(), dir.clone()];
            create(&sources, &root, &list, algorithm, false, &[], &c)?;
            let report = verify_any(&list, &c)?;
            assert!(report.starts_with("ALLE VERMELDE"), "{report}");
            assert!(report.contains("GELIJK: sub/b c.txt") && report.contains(algorithm.label()));
            assert!(create(&sources, &root, &list, algorithm, false, &[], &c).is_err());
            create(&sources, &root, &list, algorithm, true, &[], &c)?;
            let single = dir.join(format!("b c.txt.{extension}"));
            assert!(fs::read_to_string(&single)?.contains("b c.txt"));
            assert!(verify_any(&single, &c)?.starts_with("ALLE VERMELDE"));
            assert!(
                verify_any(&root.join(format!("abc.{extension}")), &c)?
                    .starts_with("ALLE VERMELDE")
            );
            assert!(create(&sources, &root, &list, algorithm, true, &[], &c).is_err());
            let bits = match algorithm {
                Algorithm::Sha1 => "1",
                Algorithm::Sha256 => "256",
                Algorithm::Sha512 => "512",
                _ => continue,
            };
            let native = Command::new("/usr/bin/shasum")
                .current_dir(&root)
                .args(["-a", bits, "-c", &format!("ALL.{extension}")])
                .output()?;
            assert!(
                native.status.success(),
                "{}",
                String::from_utf8_lossy(&native.stderr)
            );
            // Native output under a name without a known extension: detected by line shape.
            let native = Command::new("/usr/bin/shasum")
                .current_dir(&root)
                .args(["-a", bits, "-b", "abc", "sub/b c.txt"])
                .output()?;
            fs::write(root.join(format!("NATIVE{bits}")), native.stdout)?;
            let report = verify_any(&root.join(format!("NATIVE{bits}")), &c)?;
            assert!(
                report.starts_with("ALLE VERMELDE") && report.contains(algorithm.label()),
                "{report}"
            );
        }
        assert!(fs::read_to_string(root.join("ALL.sfv"))?.contains("abc 352441C2\n"));
        if Path::new("/sbin/md5").exists() {
            let native = Command::new("/sbin/md5")
                .current_dir(&root)
                .args(["-r", "abc", "sub/b c.txt"])
                .output()?;
            assert!(native.status.success());
            fs::write(root.join("native.md5"), native.stdout)?;
            assert!(verify_any(&root.join("native.md5"), &c)?.starts_with("ALLE VERMELDE"));
        }
        fs::write(&abc, "abd")?;
        fs::remove_file(dir.join("b c.txt"))?;
        let report = verify_any(&root.join("ALL.sfv"), &c)?;
        assert!(report.contains("1 verschillend, 1 ontbrekend"), "{report}");
        assert!(report.contains("VERSCHILT: abc") && report.contains("ONTBREEKT: sub/b c.txt"));
        Ok(())
    }

    #[test]
    fn sfv_comments_detection_and_gnu_escaped_names() -> io::Result<()> {
        let sfv = "\u{feff}; Generated by Total Commander\r\n;\r\n\r\nfolder\\a b.txt 352441C2\r\n";
        assert_eq!(
            parse(sfv, Algorithm::Crc32)?,
            vec![("352441c2".into(), PathBuf::from("folder/a b.txt"))]
        );
        assert_eq!(detect(Path::new("list.txt"), sfv)?, Algorithm::Crc32);
        assert!(parse("folder/a.txt 352441C\n", Algorithm::Crc32).is_err());
        assert!(parse("; only comments\n", Algorithm::Crc32).is_err());
        let zero = |n| "0".repeat(n);
        assert_eq!(
            detect(Path::new("x.sha"), &format!("{}  a\n", zero(40)))?,
            Algorithm::Sha1
        );
        assert_eq!(
            detect(Path::new("SUMS"), &format!("{} *a\n", zero(128)))?,
            Algorithm::Sha512
        );
        assert_eq!(
            detect(Path::new("x.BLAKE3"), &format!("{}  a\n", zero(64)))?,
            Algorithm::Blake3
        );
        assert!(detect(Path::new("x"), "rubbish\n").is_err());
        // Extension wins: an MD5 line in a .sha256 file is rejected, not guessed.
        assert!(parse(&format!("{}  a\n", zero(32)), Algorithm::Sha256).is_err());
        let escaped = format!("\\{}  dir/back\\\\slash\\nline\n", zero(32));
        assert_eq!(
            parse(&escaped, Algorithm::Md5)?[0].1,
            PathBuf::from("dir/back\\slash\nline")
        );
        assert!(parse(&format!("\\{}  bad\\x\n", zero(32)), Algorithm::Md5).is_err());
        assert!(parse(&format!("\\{}  trailing\\\n", zero(32)), Algorithm::Md5).is_err());

        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let odd = root.join("we\\ird\nname");
        fs::write(&odd, "abc")?;
        let c = Control::default();
        let list = root.join("odd.sha256");
        create(
            std::slice::from_ref(&odd),
            &root,
            &list,
            Algorithm::Sha256,
            false,
            &[],
            &c,
        )?;
        assert!(fs::read_to_string(&list)?.ends_with("  we\\\\ird\\nname\n"));
        assert!(fs::read_to_string(&list)?.starts_with('\\'));
        let report = verify_any(&list, &c)?;
        assert!(
            report.starts_with("ALLE VERMELDE") && report.contains("we\\ird\\nname"),
            "{report}"
        );
        let sfv = root.join("odd.sfv");
        assert!(
            create(
                std::slice::from_ref(&odd),
                &root,
                &sfv,
                Algorithm::Crc32,
                false,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!sfv.exists());
        Ok(())
    }
}
