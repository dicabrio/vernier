//! Cancellable local operations. No shell commands and no permanent deletion.
use crate::files;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub fn error(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}
#[derive(Default)]
pub struct Control {
    pub cancelled: AtomicBool,
    pub bytes: AtomicU64,
    pub items: AtomicU64,
    pub status: Mutex<String>,
    pub events: Mutex<VecDeque<String>>,
}
impl Control {
    pub fn check(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(error(
                "Geannuleerd. Reeds voltooide items blijven behouden; zie het taakrapport voor tijdelijke of hervatbare bestanden.",
            ))
        } else {
            Ok(())
        }
    }
    pub fn record(&self, text: impl AsRef<str>) {
        let mut events = self.events.lock().unwrap();
        if events.len() == 100 {
            events.pop_front();
        }
        let text = text.as_ref();
        let mut message: String = text.chars().take(1024).collect();
        if message.len() < text.len() {
            message.push_str(" [afgekapt]");
        }
        events.push_back(message);
    }
    pub fn status(&self, text: impl Into<String>) {
        *self.status.lock().unwrap() = text.into();
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Conflict {
    Stop,
    Skip,
    Replace,
    KeepBoth,
}
impl Conflict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stop => "Stop bij conflict",
            Self::Skip => "Bestaande bestanden overslaan",
            Self::Replace => "Bestaande bestanden vervangen",
            Self::KeepBoth => "Beide behouden (nieuwe naam, geen mappen samenvoegen)",
        }
    }
}

/// Includes root. Links are listed, never traversed. Limits bound memory and pathological trees.
pub fn walk(root: &Path, control: &Control) -> io::Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        control.check()?;
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&path)? {
                control.check()?;
                pending.push(entry?.path());
                // Include the current directory, which is not in result yet.
                if result.len() + pending.len() >= 100_000 {
                    return Err(error(
                        "Meer dan 100.000 items; taak afgebroken zonder volledigheidsclaim",
                    ));
                }
            }
        }
        result.push(path);
    }
    result.sort();
    Ok(result)
}

pub fn checksum(path: &Path, control: &Control) -> io::Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    control.status(format!("SHA-256: {}", path.display()));
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    checksum_file(file, control)
}

pub(crate) type FileVersion = (u64, u64, u64, i64, i64, i64, i64);
pub(crate) fn file_version(m: &fs::Metadata) -> FileVersion {
    use std::os::unix::fs::MetadataExt;
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}

pub(crate) fn checksum_file(file: fs::File, control: &Control) -> io::Result<String> {
    checksum_file_bounded(file, control, u64::MAX)
}

pub(crate) fn checksum_file_bounded(
    file: fs::File,
    control: &Control,
    limit: u64,
) -> io::Result<String> {
    let mut hash = Sha256::new();
    read_checked(file, control, limit, |bytes| hash.update(bytes))?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Streams a regular file into `update`, rejecting files that change while being read.
pub(crate) fn read_checked(
    mut file: fs::File,
    control: &Control,
    limit: u64,
    mut update: impl FnMut(&[u8]),
) -> io::Result<()> {
    control.check()?;
    let before = file.metadata()?;
    if before.len() > limit {
        return Err(error("Bestand groter dan het bevestigde leesbudget"));
    }
    if !before.is_file() {
        return Err(error("Checksum vereist een gewoon bestand"));
    }
    let mut input = (&mut file).take(before.len().saturating_add(1));
    let mut buf = vec![0; 256 * 1024];
    let mut bytes = 0;
    loop {
        control.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        update(&buf[..n]);
        bytes += n as u64;
        control.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    control.check()?;
    if bytes != before.len() || file_version(&before) != file_version(&file.metadata()?) {
        return Err(error(
            "Bestand gewijzigd tijdens checksumcontrole; probeer opnieuw",
        ));
    }
    control.items.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub(crate) fn metadata(source: &Path, destination: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Copy timestamps, permissions, ACLs and xattrs (including resource forks/quarantine).
    let result = unsafe {
        libc::copyfile(
            source.as_ptr(),
            destination.as_ptr(),
            std::ptr::null_mut(),
            libc::COPYFILE_METADATA | libc::COPYFILE_NOFOLLOW,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(crate) fn copy_one(
    source: &Path,
    destination: &Path,
    conflict: Conflict,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<()> {
    c.check()?;
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        if !fs::symlink_metadata(destination)?.is_file() {
            return Err(error(format!(
                "Doel is geen gewoon bestand: {}",
                destination.display()
            )));
        }
        use std::os::unix::fs::MetadataExt;
        let a = fs::metadata(source)?;
        let b = fs::metadata(destination)?;
        if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
            return Err(error("Bron en doel zijn hetzelfde bestand"));
        }
        match conflict {
            Conflict::Stop | Conflict::KeepBoth => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Bestaat al: {}", destination.display()),
                ));
            }
            Conflict::Skip => {
                c.record(format!("Overgeslagen: {}", destination.display()));
                return Ok(());
            }
            Conflict::Replace => {}
        }
    }
    let mut temp = tempfile::NamedTempFile::new_in(
        destination.parent().ok_or_else(|| error("Geen doelmap"))?,
    )?;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(error("Kopiëren vereist een gewoon bronbestand"));
    }
    let mut input = (&mut file).take(before.len().saturating_add(1));
    let mut copied = 0;
    let mut buf = vec![0; 256 * 1024];
    c.status(format!("Kopiëren: {}", source.display()));
    loop {
        c.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        temp.write_all(&buf[..n])?;
        copied += n as u64;
        c.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    if copied != before.len() || file_version(&before) != file_version(&file.metadata()?) {
        return Err(error(
            "Bron gewijzigd tijdens kopiëren; tijdelijke kopie niet gepubliceerd",
        ));
    }
    metadata(source, temp.path())?;
    temp.as_file().sync_all()?;
    c.check()?;
    if file_version(&before) != file_version(&fs::symlink_metadata(source)?) {
        return Err(error(
            "Bron vervangen of gewijzigd vóór publiceren; tijdelijke kopie niet gepubliceerd",
        ));
    }
    if conflict == Conflict::Replace {
        temp.persist(destination).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(destination).map_err(|e| e.error)?;
    }
    c.items.fetch_add(1, Ordering::Relaxed);
    c.record(format!(
        "Bestandskopie gepubliceerd: {} → {}",
        source.display(),
        destination.display()
    ));
    Ok(())
}

fn available_target(destination: &Path, c: &Control) -> io::Result<PathBuf> {
    for number in 1..=10_000 {
        c.check()?;
        let path = if number == 1 {
            destination.to_path_buf()
        } else {
            let mut name = destination
                .file_stem()
                .ok_or_else(|| error("Geen doelnaam"))?
                .to_os_string();
            name.push(format!(" ({number})"));
            if let Some(extension) = destination.extension() {
                name.push(".");
                name.push(extension);
            }
            destination.with_file_name(name)
        };
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(error("Geen vrije naam binnen 10.000 pogingen"))
}

pub fn copy_tree(
    source: &Path,
    destination: &Path,
    conflict: Conflict,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    if !meta.is_file() && !meta.is_dir() {
        return Err(error("Link/speciaal bronbestand niet ondersteund"));
    }
    if conflict == Conflict::KeepBoth {
        files::writable(destination, protected)?;
        let target = available_target(destination, c)?;
        let stage = tempfile::tempdir_in(target.parent().ok_or_else(|| error("Geen doelmap"))?)?;
        let payload = stage.path().join("item");
        copy_tree(source, &payload, Conflict::Stop, protected, c)?;
        c.check()?;
        files::move_file(&payload, &target, protected)?;
        c.status(format!("Beide behouden: {}", target.display()));
        c.record(format!(
            "Beide behouden, definitief gepubliceerd: {} → {}",
            source.display(),
            target.display()
        ));
        return Ok(());
    }
    let source = source.canonicalize()?;
    let parent = destination
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?;
    if parent.starts_with(&source)
        || source
            == parent.join(
                destination
                    .file_name()
                    .ok_or_else(|| error("Geen doelnaam"))?,
            )
    {
        return Err(error(
            "Kopiëren naar zichzelf of een eigen submap is niet toegestaan",
        ));
    }
    let entries = walk(&source, c)?;
    for path in &entries {
        let m = fs::symlink_metadata(path)?;
        if !m.is_file() && !m.is_dir() {
            return Err(error(format!(
                "Link/speciaal bestand niet ondersteund: {}",
                path.display()
            )));
        }
    }
    let mut created_dirs = Vec::new();
    for path in entries {
        c.check()?;
        let relative = path.strip_prefix(&source).unwrap();
        let target = if relative.as_os_str().is_empty() {
            destination.to_path_buf()
        } else {
            destination.join(relative)
        };
        files::writable(&target, protected)?;
        if fs::symlink_metadata(&path)?.is_dir() {
            match fs::symlink_metadata(&target) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err(error(format!("Doel is geen map: {}", target.display()))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&target)?;
                    c.record(format!("Map aangemaakt: {}", target.display()));
                    created_dirs.push((path, target));
                }
                Err(e) => return Err(e),
            }
        } else {
            copy_one(&path, &target, conflict, protected, c)?;
        }
    }
    for (source, target) in created_dirs.into_iter().rev() {
        metadata(&source, &target)?;
    }
    Ok(())
}

pub fn transfer(
    sources: &[PathBuf],
    directory: &Path,
    moving: bool,
    conflict: Conflict,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    let directory = directory.canonicalize()?;
    for source in sources {
        c.check()?;
        let m = fs::symlink_metadata(source)?;
        if !m.is_file() && !m.is_dir() {
            return Err(error(
                "Links en speciale bestanden worden niet gekopieerd/verplaatst",
            ));
        }
        let mut destination =
            directory.join(source.file_name().ok_or_else(|| error("Ongeldige bron"))?);
        if moving && conflict == Conflict::KeepBoth {
            destination = available_target(&destination, c)?;
        }
        if moving {
            files::mutable(source, protected)?;
            if fs::symlink_metadata(&destination).is_ok() && conflict == Conflict::Skip {
                continue;
            }
            // Moves never overwrite: keep both copies on any ambiguity.
            match files::move_file(source, &destination, protected) {
                Ok(()) => {
                    c.items.fetch_add(1, Ordering::Relaxed);
                    c.record(format!(
                        "Verplaatst: {} → {}",
                        source.display(),
                        destination.display()
                    ));
                    continue;
                }
                Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
                Err(e) => return Err(e),
            }
            if fs::symlink_metadata(&destination).is_ok() {
                return Err(error(
                    "Verplaatsen overschrijft nooit een bestaande bestemming",
                ));
            }
            let before = manifest(source, c)?;
            copy_tree(source, &destination, Conflict::Stop, protected, c)?;
            if before != manifest(source, c)? || before != manifest(&destination, c)? {
                return Err(error(
                    "Bron gewijzigd of verificatie mislukt; bron en kopie blijven behouden",
                ));
            }
            c.check()?;
            files::mutable(source, protected)?;
            recycle(source).map_err(|e| {
                error(format!(
                    "Kopie gereed, maar bron kon niet naar prullenmand: {e}"
                ))
            })?;
        } else {
            copy_tree(source, &destination, conflict, protected, c)?;
        }
        c.record(format!("Selectie-item afgehandeld: {}", source.display()));
    }
    Ok(format!(
        "Taak voltooid: {} geselecteerde items. Bij verplaatsen tussen volumes staat de bron in de prullenmand.",
        sources.len()
    ))
}

pub(crate) fn recycle(path: &Path) -> io::Result<()> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut context = trash::TrashContext::default();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path).map_err(|e| error(e.to_string()))
}

pub fn trash_items(sources: &[PathBuf], protected: &[PathBuf], c: &Control) -> io::Result<String> {
    // Validate whole selection before deleting anything, including ancestors of protected roots.
    for source in sources {
        files::mutable(source, protected)?;
    }
    for source in sources {
        c.check()?;
        c.status(format!("Prullenmand: {}", source.display()));
        recycle(source)?;
        c.record(format!("Naar prullenmand: {}", source.display()));
        c.items.fetch_add(1, Ordering::Relaxed);
    }
    Ok(format!(
        "{} items naar de macOS-prullenmand verplaatst",
        sources.len()
    ))
}

pub fn manifest(root: &Path, c: &Control) -> io::Result<BTreeMap<PathBuf, String>> {
    let mut map = BTreeMap::new();
    for path in walk(root, c)? {
        let m = fs::symlink_metadata(&path)?;
        let value = if m.is_dir() {
            "directory".into()
        } else if m.is_file() {
            checksum(&path, c)?
        } else {
            return Err(error(
                "Vergelijken ondersteunt geen symlinks/speciale bestanden",
            ));
        };
        map.insert(path.strip_prefix(root).unwrap().to_path_buf(), value);
    }
    Ok(map)
}

#[derive(Clone)]
pub struct RenamePlan {
    pub pairs: Vec<(PathBuf, PathBuf)>,
}
pub fn rename_plan(
    sources: &[PathBuf],
    find: &str,
    replacement: &str,
    prefix: &str,
    number: bool,
    regex: bool,
) -> io::Result<RenamePlan> {
    if find.len() > 4096 || replacement.len() > 4096 || prefix.len() > 4096 {
        return Err(error("Hernoemvelden maximaal 4096 bytes"));
    }
    let expression = if regex {
        if find.is_empty() {
            return Err(error("Geef een niet-leeg hernoemregexpatroon"));
        }
        Some(crate::search::name_matcher(
            find,
            crate::search::Pattern::Regex,
        )?)
    } else {
        None
    };
    let mut pairs = Vec::new();
    let mut targets = BTreeSet::new();
    for (index, source) in sources.iter().enumerate() {
        let original = source
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| error("Batch-hernoemen vereist UTF-8-bestandsnamen"))?;
        let name = if let Some(expression) = &expression {
            expression.replace_all(original, replacement).into_owned()
        } else if find.is_empty() {
            original.to_owned()
        } else {
            original.replace(find, replacement)
        };
        let name = format!(
            "{prefix}{}{name}",
            if number {
                format!("{:03}_", index + 1)
            } else {
                String::new()
            }
        );
        let destination = files::rename_target(source, &name)?;
        if !targets.insert(destination.to_string_lossy().to_lowercase()) {
            return Err(error("Dubbele doelnaam in hernoemplan"));
        }
        if source != &destination && fs::symlink_metadata(&destination).is_ok() {
            return Err(error(format!("Doel bestaat al: {}", destination.display())));
        }
        if source != &destination {
            pairs.push((source.clone(), destination));
        }
    }
    Ok(RenamePlan { pairs })
}
pub fn apply_rename(plan: &RenamePlan, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    for (source, destination) in &plan.pairs {
        files::mutable(source, protected)?;
        files::writable(destination, protected)?;
        if destination.exists() {
            return Err(error("Hernoemdoel inmiddels bezet; bekijk opnieuw"));
        }
    }
    // Each item is atomic; cancellation/failure preserves completed items, not a transaction.
    for (source, destination) in &plan.pairs {
        c.check()?;
        files::move_file(source, destination, protected)?;
        c.record(format!(
            "Hernoemd: {} → {}",
            source.display(),
            destination.display()
        ));
        c.items.fetch_add(1, Ordering::Relaxed);
    }
    Ok(format!("{} items hernoemd", plan.pairs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regex_rename_captures_validate_before_mutation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("hello.txt");
        fs::write(&source, "preserved")?;
        let sources = vec![source.clone()];
        assert!(rename_plan(&sources, "(", "x", "", false, true).is_err());
        assert!(rename_plan(&sources, "(hello)", "../$1", "", false, true).is_err());
        let plan = rename_plan(&sources, r"^(hello)\.(txt)$", "${2}-$1", "", false, true)?;
        assert_eq!(plan.pairs[0].1.file_name().unwrap(), "txt-hello");
        assert!(apply_rename(&plan, &[temp.path().canonicalize()?], &Control::default()).is_err());
        assert!(source.exists());
        apply_rename(&plan, &[], &Control::default())?;
        assert_eq!(
            fs::read_to_string(temp.path().join("txt-hello"))?,
            "preserved"
        );
        assert!(!source.exists());
        Ok(())
    }

    #[test]
    fn keep_both_never_overwrites_or_merges_existing_items() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("src");
        let dst = temp.path().join("dst");
        fs::create_dir(&src)?;
        fs::create_dir(&dst)?;
        fs::write(src.join("file.txt"), "new")?;
        fs::write(dst.join("file.txt"), "old")?;
        fs::write(dst.join("file (2).txt"), "older")?;
        let c = Control::default();
        transfer(
            &[src.join("file.txt")],
            &dst,
            false,
            Conflict::KeepBoth,
            &[],
            &c,
        )?;
        assert_eq!(fs::read_to_string(dst.join("file (3).txt"))?, "new");
        transfer(
            &[src.join("file.txt")],
            &dst,
            true,
            Conflict::KeepBoth,
            &[],
            &c,
        )?;
        assert!(!src.join("file.txt").exists());
        assert_eq!(fs::read_to_string(dst.join("file (4).txt"))?, "new");
        assert_eq!(fs::read_to_string(dst.join("file.txt"))?, "old");
        assert_eq!(fs::read_to_string(dst.join("file (2).txt"))?, "older");
        fs::create_dir(src.join("folder"))?;
        fs::write(src.join("folder/new"), "n")?;
        fs::create_dir(dst.join("folder"))?;
        fs::write(dst.join("folder/old"), "o")?;
        copy_tree(
            &src.join("folder"),
            &dst.join("folder"),
            Conflict::KeepBoth,
            &[],
            &c,
        )?;
        assert!(!dst.join("folder/new").exists());
        assert!(dst.join("folder (2)/new").exists());
        assert!(!dst.join("folder (2)/old").exists());
        assert!(
            copy_tree(
                &src.join("folder"),
                &src.join("folder/child"),
                Conflict::KeepBoth,
                &[],
                &c
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(src.join("folder"))?.count(), 1);
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(
            copy_tree(
                &src.join("folder"),
                &dst.join("cancelled"),
                Conflict::KeepBoth,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!dst.join("cancelled").exists());
        Ok(())
    }

    #[test]
    #[ignore = "Creates and mounts an owned temporary APFS image; no user volume modified"]
    fn cross_volume_move_owned_disk_image() -> io::Result<()> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        struct Image {
            directory: Option<tempfile::TempDir>,
            mount: PathBuf,
        }
        impl Drop for Image {
            fn drop(&mut self) {
                let root = self.directory.as_ref().unwrap().path();
                let mounted = fs::metadata(&self.mount)
                    .and_then(|m| Ok(m.dev() != fs::metadata(root)?.dev()))
                    .unwrap_or(true);
                if mounted {
                    let mut command = std::process::Command::new("/usr/bin/hdiutil");
                    command.args(["detach", "-quiet"]).arg(&self.mount);
                    if let Err(error) = crate::tools::command(command, &[], &Control::default()) {
                        let kept = self.directory.take().unwrap().keep();
                        eprintln!(
                            "Own test image could not detach; retained at {}: {error}",
                            kept.display()
                        );
                    }
                }
            }
        }
        let directory = tempfile::Builder::new()
            .prefix("vernier-exdev-")
            .tempdir()?;
        let root = directory.path().canonicalize()?;
        let mount = root.join("volume");
        fs::create_dir(&mount)?;
        let image = Image {
            directory: Some(directory),
            mount: mount.clone(),
        };
        let disk = root.join("test.sparseimage");
        let c = Control::default();
        let mut create = std::process::Command::new("/usr/bin/hdiutil");
        create
            .args([
                "create",
                "-quiet",
                "-size",
                "128m",
                "-type",
                "SPARSE",
                "-fs",
                "APFS",
                "-volname",
                "VernierOwnedTest",
            ])
            .arg(&disk);
        crate::tools::command(create, &[], &c)?;
        let mut attach = std::process::Command::new("/usr/bin/hdiutil");
        attach
            .args(["attach", "-quiet", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(&disk);
        crate::tools::command(attach, &[], &c)?;
        assert_ne!(fs::metadata(&root)?.dev(), fs::metadata(&mount)?.dev());
        let source = root.join(format!(
            "vernier-owned-source-{}",
            root.file_name().unwrap().to_string_lossy()
        ));
        fs::create_dir(&source)?;
        fs::create_dir(source.join("nested"))?;
        let file = source.join("nested/file.bin");
        fs::write(&file, b"cross-volume\0\xff")?;
        fs::write(file.join("..namedfork/rsrc"), b"resource fork")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640))?;
        fs::write(source.join("vernier-owned-marker"), "owned-exdev-fixture")?;
        let destination = mount.join(source.file_name().unwrap());
        transfer(
            std::slice::from_ref(&source),
            &mount,
            true,
            Conflict::Stop,
            &files::protected_roots(),
            &c,
        )?;
        assert!(!source.exists());
        assert_eq!(
            fs::read(destination.join("nested/file.bin"))?,
            b"cross-volume\0\xff"
        );
        assert_eq!(
            fs::read(destination.join("nested/file.bin/..namedfork/rsrc"))?,
            b"resource fork"
        );
        assert_eq!(
            fs::metadata(destination.join("nested/file.bin"))?
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
        let recycled = PathBuf::from(std::env::var_os("HOME").unwrap())
            .join(".Trash")
            .join(source.file_name().unwrap());
        if fs::read_to_string(recycled.join("vernier-owned-marker"))
            .ok()
            .as_deref()
            == Some("owned-exdev-fixture")
        {
            fs::remove_dir_all(recycled)?;
        }
        let cancelled = root.join("cancelled");
        fs::write(&cancelled, "keep source")?;
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(
            transfer(
                std::slice::from_ref(&cancelled),
                &mount,
                true,
                Conflict::Stop,
                &[],
                &c
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(&cancelled)?, "keep source");
        assert!(!mount.join("cancelled").exists());
        let unwritable = mount.join("readonly");
        fs::create_dir(&unwritable)?;
        fs::set_permissions(&unwritable, fs::Permissions::from_mode(0o500))?;
        assert!(
            transfer(
                std::slice::from_ref(&cancelled),
                &unwritable,
                true,
                Conflict::Stop,
                &[],
                &Control::default()
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(cancelled)?, "keep source");
        drop(image);
        assert!(!root.exists(), "Image was retained after a detach error");
        Ok(())
    }

    #[test]
    fn write_failure_preserves_source_target_and_cleans_staging() -> io::Result<()> {
        const ENV: &str = "VERNIER_OWN_WRITE_FAILURE_FIXTURE";
        let bytes = vec![b'z'; 128 * 1024];
        if let Some(root) = std::env::var_os(ENV) {
            let root = PathBuf::from(root).canonicalize()?;
            assert!(root.starts_with(std::env::temp_dir().canonicalize()?));
            assert!(
                root.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("vernier-write-failure-")
            );
            let source = root.join("source");
            let target = root.join("target");
            assert_eq!(fs::read(&source)?, bytes);
            assert_eq!(fs::read(&target)?, b"original");
            // Process-local fault injection; never fill a volume or limit the parent test process.
            unsafe {
                assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
                let limit = libc::rlimit {
                    rlim_cur: 32 * 1024,
                    rlim_max: 32 * 1024,
                };
                assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
            }
            assert!(
                copy_tree(
                    &source,
                    &target,
                    Conflict::Replace,
                    &files::protected_roots(),
                    &Control::default()
                )
                .is_err()
            );
            assert_eq!(fs::read(source)?, bytes);
            assert_eq!(fs::read(target)?, b"original");
            assert_eq!(fs::read_dir(root)?.count(), 2);
        } else {
            let fixture = tempfile::Builder::new()
                .prefix("vernier-write-failure-")
                .tempdir()?;
            fs::write(fixture.path().join("source"), bytes)?;
            fs::write(fixture.path().join("target"), "original")?;
            let status = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "operations::tests::write_failure_preserves_source_target_and_cleans_staging",
                ])
                .env(ENV, fixture.path())
                .status()?;
            assert!(status.success());
        }
        Ok(())
    }

    #[test]
    fn copy_preserves_macos_metadata_and_rejects_symlinks() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source");
        let dst = temp.path().join("target");
        fs::write(&src, "metadata")?;
        fs::set_permissions(&src, fs::Permissions::from_mode(0o640))?;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        assert!(
            std::process::Command::new("/usr/bin/xattr")
                .args(["-w", "com.vernier.test", "preserved"])
                .arg(&src)
                .status()?
                .success()
        );
        let resource = b"Vernier resource fork\0\xff";
        fs::write(src.join("..namedfork/rsrc"), resource)?;
        assert!(
            std::process::Command::new("/bin/chmod")
                .args(["+a", "everyone deny write"])
                .arg(&src)
                .status()?
                .success()
        );
        fs::File::open(&src)?.set_times(fs::FileTimes::new().set_modified(time))?;
        copy_tree(&src, &dst, Conflict::Stop, &[], &Control::default())?;
        assert_eq!(fs::read(dst.join("..namedfork/rsrc"))?, resource);
        let acl = |path: &Path| -> io::Result<String> {
            let output = std::process::Command::new("/bin/ls")
                .arg("-le")
                .arg(path)
                .output()?;
            assert!(output.status.success());
            Ok(String::from_utf8_lossy(&output.stdout)
                .lines()
                .skip(1)
                .collect::<Vec<_>>()
                .join("\n"))
        };
        let source_acl = acl(&src)?;
        assert!(source_acl.contains("deny write"));
        assert_eq!(source_acl, acl(&dst)?);
        let mut document = crate::editor::Document::load(&src, &[])?;
        document.text = "edited copy".into();
        assert!(document.save(&[], &Control::default()).is_err());
        assert_eq!(fs::read_to_string(&src)?, "metadata");
        let saved =
            document.save_as(&temp.path().join("editable.txt"), &[], &Control::default())?;
        assert_eq!(fs::read_to_string(saved.path)?, "edited copy");
        assert_eq!(fs::metadata(&dst)?.permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::metadata(&dst)?.modified()?, time);
        let output = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.vernier.test"])
            .arg(&dst)
            .output()?;
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "preserved");
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&src, &link)?;
        assert!(
            copy_tree(
                &link,
                &temp.path().join("no-copy"),
                Conflict::Stop,
                &[],
                &Control::default()
            )
            .is_err()
        );
        assert!(!temp.path().join("no-copy").exists());
        Ok(())
    }

    #[test]
    #[ignore = "Native macOS Trash integration: creates and recycles only a temporary fixture"]
    fn native_trash_integration() -> io::Result<()> {
        let fixture = tempfile::Builder::new()
            .prefix("vernier-trash-test-")
            .tempdir()?;
        fs::write(
            fixture.path().join("vernier-test-marker"),
            "temporary test fixture",
        )?;
        let source = fixture.path().to_path_buf();
        assert!(
            trash_items(
                std::slice::from_ref(&source),
                &[source.canonicalize()?],
                &Control::default()
            )
            .is_err()
        );
        assert!(source.exists());
        trash_items(std::slice::from_ref(&source), &[], &Control::default())?;
        assert!(!source.exists());
        // Clean only this uniquely named fixture, never other Trash contents.
        let recycled = PathBuf::from(std::env::var_os("HOME").unwrap())
            .join(".Trash")
            .join(source.file_name().unwrap());
        if fs::read_to_string(recycled.join("vernier-test-marker"))
            .ok()
            .as_deref()
            == Some("temporary test fixture")
        {
            fs::remove_dir_all(recycled)?;
        }
        Ok(())
    }

    #[test]
    fn recursive_copy_conflicts_cancel_and_protection() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source");
        let dst = temp.path().join("target");
        fs::create_dir_all(src.join("nested"))?;
        fs::write(src.join("nested/a"), "abc")?;
        let c = Control::default();
        copy_tree(&src, &dst, Conflict::Stop, &[], &c)?;
        assert_eq!(manifest(&src, &c)?, manifest(&dst, &c)?);
        fs::write(src.join("nested/a"), "changed")?;
        assert!(copy_tree(&src, &dst, Conflict::Stop, &[], &c).is_err());
        copy_tree(&src, &dst, Conflict::Skip, &[], &c)?;
        assert_eq!(fs::read_to_string(dst.join("nested/a"))?, "abc");
        copy_tree(&src, &dst, Conflict::Replace, &[], &c)?;
        assert_eq!(fs::read_to_string(dst.join("nested/a"))?, "changed");
        assert!(copy_tree(&src, &src.join("recursive"), Conflict::Stop, &[], &c).is_err());
        assert!(copy_tree(&src, &dst, Conflict::Replace, &[dst.canonicalize()?], &c).is_err());
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(
            copy_tree(
                &src,
                &temp.path().join("cancelled"),
                Conflict::Stop,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!temp.path().join("cancelled").exists());
        Ok(())
    }
    #[test]
    fn checksum_search_compare_sync_and_batch_rename() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        fs::create_dir(&a)?;
        fs::create_dir(&b)?;
        fs::write(a.join("hello.txt"), "abc")?;
        fs::write(b.join("keep"), "keep")?;
        let c = Control::default();
        assert_eq!(
            checksum(&a.join("hello.txt"), &c)?,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        use crate::sync::{Mode, compare, synchronize};
        let (_, plan) = compare(&a, &b, Mode::Update, &c)?;
        synchronize(&plan, &[], &c)?;
        assert!(b.join("keep").exists());
        assert_eq!(
            fs::read(a.join("hello.txt"))?,
            fs::read(b.join("hello.txt"))?
        );
        assert!(synchronize(&plan, &[], &c).is_err());
        let plan = rename_plan(
            &[a.join("hello.txt")],
            "hello",
            "world",
            "pre-",
            true,
            false,
        )?;
        apply_rename(&plan, &[], &c)?;
        assert!(a.join("pre-001_world.txt").exists());
        Ok(())
    }
}
