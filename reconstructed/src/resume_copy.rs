//! Explicit, data-only, single-file resume. State is not the transfer queue.
use crate::{
    files,
    operations::{self as ops, Control, FileVersion, error, file_version},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
const LIMIT: u64 = 4 * 1024 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u8,
    source: PathBuf,
    destination: PathBuf,
    version: FileVersion,
    hash: String,
    part: (u64, u64),
}
pub(crate) fn normalized(path: &Path) -> io::Result<PathBuf> {
    let path = path
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?
        .join(path.file_name().ok_or_else(|| error("Geen doelnaam"))?);
    if path.to_str().is_none_or(|s| s.len() > 4096) {
        return Err(error(
            "Hervatten vereist UTF-8-paden van maximaal 4096 bytes",
        ));
    }
    Ok(path)
}
pub(crate) fn location(destination: &Path) -> PathBuf {
    destination.parent().unwrap().join(format!(
        ".vernier-resume-{:x}",
        Sha256::digest(destination.as_os_str().as_encoded_bytes())
    ))
}
pub(crate) fn owned(metadata: &fs::Metadata, directory: bool, max: u64) -> io::Result<()> {
    if metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o7777 != if directory { 0o700 } else { 0o600 }
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > max
        }
    {
        return Err(error(
            "Onveilige hervatopslag: eigenaar, rechten, type, link of grootte",
        ));
    }
    Ok(())
}
pub(crate) fn open_private(
    path: &Path,
    write: bool,
    create: bool,
    max: u64,
) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(write)
        .create_new(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    owned(&file.metadata()?, false, max)?;
    Ok(file)
}
struct Stage {
    root: PathBuf,
    _lock: fs::File,
}
pub(crate) fn lock_directory(root: &Path, create: bool) -> io::Result<fs::File> {
    if create {
        match fs::DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    owned(&fs::symlink_metadata(root)?, true, 0)?;
    let path = root.join("lock");
    let lock = match open_private(&path, true, true, 0) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => open_private(&path, true, false, 0)?,
        Err(e) => return Err(e),
    };
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(error("Hervatkopie is al actief of niet vergrendelbaar"));
    }
    Ok(lock)
}
fn stage(destination: &Path, create: bool) -> io::Result<Stage> {
    let root = location(destination);
    let lock = lock_directory(&root, create)?;
    for child in fs::read_dir(&root)? {
        let child = child?;
        let max = match child.file_name().to_str() {
            Some("lock") => 0,
            Some("state.json" | "state.new") => 16 * 1024,
            Some("data.part") => LIMIT,
            _ => {
                return Err(error(
                    "Onbekende inhoud in hervatmap; eerst handmatig inspecteren",
                ));
            }
        };
        owned(&fs::symlink_metadata(child.path())?, false, max)?;
    }
    Ok(Stage { root, _lock: lock })
}
pub(crate) fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(error(
            "Doel bestaat al; ook na onzekere/voltooide publicatie wordt niets overschreven",
        )),
    }
}
fn source_unchanged(path: &Path, file: &fs::File, expected: FileVersion) -> io::Result<()> {
    if file_version(&file.metadata()?) != expected
        || file_version(&fs::symlink_metadata(path)?) != expected
    {
        return Err(error(
            "Bron gewijzigd; opgeslagen voortgang niet automatisch hergebruikt",
        ));
    }
    Ok(())
}
pub fn copy(
    source: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    let destination = normalized(destination)?;
    files::writable(&destination, protected)?;
    absent(&destination)?;
    let mut input = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let metadata = input.metadata()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(error(
            "Hervatkopie vereist één gewoon bestand van maximaal 4 GiB",
        ));
    }
    let source = source.canonicalize()?;
    if source.to_str().is_none_or(|s| s.len() > 4096) {
        return Err(error("Bronpad moet UTF-8 en maximaal 4096 bytes zijn"));
    }
    let version = file_version(&metadata);
    source_unchanged(&source, &input, version)?;
    let stage = stage(&destination, true)?;
    absent(&destination)?;
    let result = copy_inner(
        &source,
        &destination,
        &mut input,
        version,
        &stage,
        protected,
        c,
    );
    result.map_err(|e| error(format!("{e}\nVoortgang blijft bewaard in {}. Hervatten vereist opnieuw bevestigen; opruimen kan via Gereedschappen → Hervatten → Voortgang naar prullenmand.",stage.root.display())))
}
fn copy_inner(
    source: &Path,
    destination: &Path,
    input: &mut fs::File,
    version: FileVersion,
    stage: &Stage,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    let state_path = stage.root.join("state.json");
    let part_path = stage.root.join("data.part");
    let state = match open_private(&state_path, false, false, 16 * 1024) {
        Ok(file) => {
            let state: State =
                serde_json::from_reader(io::BufReader::new(file.take(16 * 1024 + 1)))
                    .map_err(|e| error(format!("Ongeldige hervatstatus: {e}")))?;
            if state.schema != 1
                || state.source != source
                || state.destination != destination
                || state.version != version
                || state.hash.len() != 64
                || !state.hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(error(
                    "Hervatstatus past niet bij bron, bestemming of bronversie",
                ));
            }
            state
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            absent(&part_path)?;
            absent(&stage.root.join("state.new"))?;
            c.status("Hervatkopie: bron-SHA-256 vastleggen vóór de eerste kopie");
            let hash = ops::checksum_file_bounded(input.try_clone()?, c, LIMIT)?;
            source_unchanged(source, input, version)?;
            let part = open_private(&part_path, true, true, LIMIT)?;
            part.sync_all()?;
            let m = part.metadata()?;
            let state = State {
                schema: 1,
                source: source.into(),
                destination: destination.into(),
                version,
                hash,
                part: (m.dev(), m.ino()),
            };
            let mut file = open_private(&stage.root.join("state.new"), true, true, 16 * 1024)?;
            let bytes = serde_json::to_vec(&state).map_err(|e| error(e.to_string()))?;
            if bytes.len() > 16 * 1024 {
                return Err(error("Hervatstatus te groot"));
            }
            file.write_all(&bytes)?;
            file.sync_all()?;
            files::move_file(&stage.root.join("state.new"), &state_path, protected)?;
            state
        }
        Err(e) => return Err(e),
    };
    let mut part = open_private(&part_path, true, false, LIMIT)?;
    let m = part.metadata()?;
    if (m.dev(), m.ino()) != state.part || m.len() > version.2 {
        return Err(error(
            "Gedeeltelijke kopie vervangen of groter dan bron; niets gewijzigd",
        ));
    }
    input.rewind()?;
    part.rewind()?;
    let offset = m.len();
    let mut copied = 0;
    let mut hash = Sha256::new();
    let mut buffer = [0; 256 * 1024];
    let mut existing = [0; 256 * 1024];
    c.status(format!(
        "Hervatkopie: {offset} opgeslagen bytes volledig vergelijken met bron"
    ));
    while copied < offset {
        c.check()?;
        let n = (offset - copied).min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..n])?;
        part.read_exact(&mut existing[..n])?;
        if buffer[..n] != existing[..n] {
            return Err(error(
                "Gedeeltelijke kopie wijkt af; geen automatische reparatie/overschrijving",
            ));
        }
        hash.update(&buffer[..n]);
        copied += n as u64;
    }
    source_unchanged(source, input, version)?;
    c.status(format!(
        "Hervatkopie vanaf byte {offset}; private plaintext-voortgang in {}",
        stage.root.display()
    ));
    c.bytes.store(copied, Ordering::Relaxed);
    let mut unsynced = 0;
    while copied < version.2 {
        c.check()?;
        let n = (version.2 - copied).min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..n])?;
        part.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        copied += n as u64;
        unsynced += n;
        c.bytes.store(copied, Ordering::Relaxed);
        if unsynced >= 8 * 1024 * 1024 {
            part.sync_data()?;
            unsynced = 0;
        }
    }
    if format!("{:x}", hash.finalize()) != state.hash {
        return Err(error(
            "Broninhoud wijkt af van vastgelegde SHA-256; geen publicatie",
        ));
    }
    part.sync_all()?;
    part.rewind()?;
    c.status("Hervatkopie: volledige doel-SHA-256 controleren vóór publicatie");
    let verified_version = file_version(&part.metadata()?);
    if ops::checksum_file_bounded(part.try_clone()?, c, LIMIT)? != state.hash {
        return Err(error("Doel-SHA-256 wijkt af; geen publicatie"));
    }
    source_unchanged(source, input, version)?;
    if file_version(&part.metadata()?) != verified_version
        || file_version(&fs::symlink_metadata(&part_path)?) != verified_version
    {
        return Err(error("Gedeeltelijke kopie vervangen vóór publicatie"));
    }
    c.check()?;
    files::move_file(&part_path, destination, protected)?;
    c.items.store(1, Ordering::Relaxed);
    // Keep the lock inode stable across processes; explicit Trash cleanup removes the small receipt.
    Ok(format!(
        "Gegevenskopie voltooid: {}. Hervat vanaf {offset} bytes; bron behouden, doel-SHA-256 gecontroleerd, geen overschrijven. Bestand heeft 0600-rechten; geen ACL/xattr/metadata-backup. Kleine statusmap blijft staan: {}",
        destination.display(),
        stage.root.display()
    ))
}
pub fn forget(destination: &Path, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    c.check()?;
    let destination = normalized(destination)?;
    files::writable(&destination, protected)?;
    let stage = stage(&destination, false)?;
    ops::trash_items(std::slice::from_ref(&stage.root), protected, c)?;
    Ok(format!(
        "Alleen hervatstatus/gedeeltelijke kopie naar prullenmand: {}. Bron en uiteindelijke bestemming niet gewijzigd.",
        stage.root.display()
    ))
}
#[cfg(test)]
#[path = "resume_copy_tests.rs"]
mod tests;
