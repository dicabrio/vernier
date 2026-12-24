//! Local archive replacement with a retained old inode; no nested writeback.
use crate::{
    archive, archive_edit, files,
    operations::{self as ops, Control, error, file_version},
    tools::ZipPassword,
};
use std::{
    ffi::CString,
    fs,
    io::{self, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::PathBuf,
};
const LIMIT: u64 = 32 * 1024 * 1024;
fn unchanged(source: &archive::Source, file: &fs::File) -> io::Result<()> {
    if file_version(&file.metadata()?) != source.version
        || file_version(&fs::symlink_metadata(&source.path)?) != source.version
    {
        return Err(error(
            "Bronarchief gewijzigd; opnieuw openen, niets opgeslagen",
        ));
    }
    Ok(())
}
pub fn save(
    source: &archive::Source,
    edit: &archive_edit::Edit,
    password: Option<&ZipPassword>,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    save_checked(source, edit, password, protected, c, &|| Ok(()))
}
// Read every rebuilt member, including ZIP authentication/CRC, before any publication.
pub(crate) fn verify_candidate(
    path: &std::path::Path,
    password: Option<&ZipPassword>,
    c: &Control,
) -> io::Result<()> {
    let mut rebuilt = archive::Browser::load(path, c)?;
    rebuilt.source.password = password.cloned();
    let paths = rebuilt.root_paths();
    if !paths.is_empty() {
        let verify = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(path.parent().ok_or_else(|| error("Geen kandidaatmap"))?)?;
        crate::work::run(
            crate::work::Work::ArchiveSelected(
                rebuilt.source,
                paths,
                verify.path().join("payload"),
            ),
            &[],
            c,
        )?;
    }
    Ok(())
}
pub(crate) fn save_checked(
    source: &archive::Source,
    edit: &archive_edit::Edit,
    password: Option<&ZipPassword>,
    protected: &[PathBuf],
    c: &Control,
    before_exchange: &dyn Fn() -> io::Result<()>,
) -> io::Result<String> {
    c.check()?;
    if !source.can_replace_local() {
        return Err(error(
            "Rechtstreeks opslaan vereist een lokaal ZIP/TAR/7z-archief; geen RAR of geneste/tijdelijke bron",
        ));
    }
    files::mutable(&source.path, protected)?;
    // Opening for writing honors file ACLs even if the parent permits rename.
    let mut original = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&source.path)?;
    let metadata = original.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > LIMIT {
        return Err(error(
            "Archief moet gewoon, niet hardgelinkt en maximaal 32 MiB zijn",
        ));
    }
    if unsafe { libc::flock(original.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(error("Archief is in gebruik of niet vergrendelbaar"));
    }
    unchanged(source, &original)?;
    let old_hash = ops::checksum_file_bounded(original.try_clone()?, c, LIMIT)?;
    let parent = source
        .path
        .parent()
        .ok_or_else(|| error("Geen bronmap"))?
        .canonicalize()?;
    let stage = tempfile::Builder::new()
        .prefix("vernier-archiefherstel-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    let candidate = stage.path().join(
        source
            .path
            .file_name()
            .ok_or_else(|| error("Geen archiefnaam"))?,
    );
    archive_edit::create_edited(source, edit, &candidate, password, protected, c)?;
    verify_candidate(&candidate, password, c)?;
    let output = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&candidate)?;
    ops::metadata(&source.path, &candidate)?;
    output.set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::now()))?;
    output.sync_all()?;
    let candidate_version = file_version(&output.metadata()?);
    let new_hash = ops::checksum_file_bounded(output.try_clone()?, c, LIMIT)?;
    original.rewind()?;
    if ops::checksum_file_bounded(original.try_clone()?, c, LIMIT)? != old_hash {
        return Err(error("Broninhoud gewijzigd; niets opgeslagen"));
    }
    let mut info = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(stage.path().join("HERSTEL.txt"))?;
    writeln!(
        info,
        "Vernier archiefherstel\nBron: {}\nBestand: {}\nOrigineel SHA-256: {old_hash}\nNieuwe versie SHA-256: {new_hash}\n\nNa geslaagde omwisseling bevat deze map het ORIGINEEL. Vóór omwisseling of bij een fout bevat zij de NIEUWE KANDIDAAT. Controleer de SHA-256 voordat je herstelt. Bewaar eerst de huidige versie onder een andere naam en kopieer/verplaats daarna de gewenste versie terug. Geen automatisch herstel of veilige verwijdering; de oude versie behoudt haar oude versleuteling en kan plaintext zijn.",
        source.path.display(),
        candidate.file_name().unwrap().to_string_lossy()
    )?;
    info.sync_all()?;
    let from = CString::new(source.path.as_os_str().as_bytes())?;
    let to = CString::new(candidate.as_os_str().as_bytes())?;
    before_exchange()?;
    unchanged(source, &original)?;
    if file_version(&output.metadata()?) != candidate_version
        || file_version(&fs::symlink_metadata(&candidate)?) != candidate_version
    {
        return Err(error("Nieuwe archiefversie gewijzigd vóór omwisseling"));
    }
    files::mutable(&source.path, protected)?;
    c.check()?;
    // Keep BEFORE exchange: neither a syscall failure nor process exit may drop the old archive.
    let backup = stage.keep();
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(error(format!(
            "Archiefomwisseling mislukt: {}. Geen fallback naar overschrijven; kandidaat/herstelinformatie bewaard in {}",
            io::Error::last_os_error(),
            backup.display()
        )));
    }
    Ok(format!(
        "Archief opgeslagen op {}. Oude versie BEWAARD in {} (SHA-256 {old_hash}). Herstelinfo: {}. Oude versleuteling blijft op de herstelkopie van toepassing; geen secure erase. Sluit en heropen deze archiefbrowser vóór verdere bewerkingen. Geen stroomuitvalgarantie.",
        source.path.display(),
        candidate.display(),
        backup.join("HERSTEL.txt").display()
    ))
}
#[cfg(test)]
#[path = "archive_save_tests.rs"]
mod tests;
