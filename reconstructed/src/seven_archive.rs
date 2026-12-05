//! Bounded 7z reading/writing via the existing strict TAR snapshot/validator.
#[cfg(test)]
#[path = "seven_archive_tests.rs"]
mod tests;
use crate::{
    archive, files,
    operations::{Control, FileVersion, error, file_version},
    tar_archive, tools,
};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const INPUT: u64 = 32 * 1024 * 1024;
/// Reading: a private snapshot file, not memory, so large 7z archives open too.
const READ_INPUT: u64 = 4 * 1024 * 1024 * 1024;
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const MEMBER: u64 = 512 * 1024 * 1024;

pub fn supported(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("7z"))
}

struct Encoded<'a> {
    file: &'a mut fs::File,
    control: &'a Control,
    deadline: Instant,
}
impl Write for Encoded<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.control.check()?;
        if Instant::now() > self.deadline {
            return Err(error("7z-compressietijd overschreden (120 seconden)"));
        }
        if data.len() as u64 > INPUT.saturating_sub(self.file.stream_position()?) {
            return Err(error("7z-uitvoer groter dan 32 MiB; beperk de selectie"));
        }
        self.file.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
impl Seek for Encoded<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.control.check()?;
        let position = self.file.seek(position)?;
        if position > INPUT {
            return Err(error("7z-uitvoerpositie groter dan 32 MiB"));
        }
        Ok(position)
    }
}
pub fn create(
    sources: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    if !supported(destination) {
        return Err(error("Kies een .7z-uitvoerbestand"));
    }
    files::writable(destination, protected)?;
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err(error("7z-doel bestaat al")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let parent = destination
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?;
    for source in sources {
        if parent.starts_with(source.canonicalize()?) {
            return Err(error("7z-doel mag niet binnen een bronmap liggen"));
        }
    }
    // Anonymous 0600 TAR: reuse bounded no-follow source reads and keep plaintext off public paths.
    let mut snapshot = Output {
        file: tempfile::tempfile()?,
        remaining: TOTAL + 128 * 1024 * 1024,
        control: c,
    };
    tar_archive::write_sources(sources, &mut snapshot, c)?;
    snapshot.file.seek(SeekFrom::Start(0))?;
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut writer = sevenz_rust2::ArchiveWriter::new(Encoded {
            file: output.as_file_mut(),
            control: c,
            deadline,
        })
        .map_err(io::Error::other)?;
        let mut options = sevenz_rust2::encoder_options::Lzma2Options::from_level(1);
        options.set_dictionary_size(1024 * 1024);
        writer.set_content_methods(vec![options.into()]);
        let mut tar = tar::Archive::new(snapshot.file);
        for item in tar.entries()? {
            c.check()?;
            let mut item = item?;
            let path = tar_archive::safe(&item.path()?)?;
            let name = path
                .to_str()
                .ok_or_else(|| error("7z vereist UTF-8-namen"))?;
            c.status(format!("7z maken: {name}"));
            let directory = item.header().entry_type().is_dir();
            let mut entry = if directory {
                sevenz_rust2::ArchiveEntry::new_directory(name)
            } else {
                sevenz_rust2::ArchiveEntry::new_file(name)
            };
            // 7z Unix-extension attribute: portable 0755 directories / 0644 regular files.
            entry.has_windows_attributes = true;
            entry.windows_attributes = if directory {
                (0o040755 << 16) | 0x8010
            } else {
                (0o100644 << 16) | 0x8020
            };
            if directory {
                writer
                    .push_archive_entry::<io::Empty>(entry, None)
                    .map_err(io::Error::other)?;
            } else if item.header().entry_type().is_file() {
                writer
                    .push_archive_entry(
                        entry,
                        Some(Checked {
                            inner: &mut item,
                            control: c,
                            deadline,
                        }),
                    )
                    .map_err(io::Error::other)?;
            } else {
                return Err(error("7z-snapshot bevat een niet-ondersteund type"));
            }
        }
        writer.finish()?.file.sync_all()?;
    }
    // Verify our reader's stricter metadata budgets and every content CRC before publication.
    inventory(
        output.path(),
        file_version(&output.as_file().metadata()?),
        c,
    )?;
    c.check()?;
    output
        .persist_noclobber(destination)
        .map_err(|error| error.error)?;
    c.record(format!("7z gepubliceerd: {}", destination.display()));
    Ok(format!(
        "7z gemaakt en volledig nagelezen: {}. LZMA2, 1 MiB dictionary, één thread; geen encryptie. Bron behouden; uitvoer maximaal 32 MiB.",
        destination.display()
    ))
}

struct Checked<'a, R> {
    inner: R,
    control: &'a Control,
    deadline: Instant,
}
impl<R> Checked<'_, R> {
    fn check(&self) -> io::Result<()> {
        self.control.check()?;
        if Instant::now() > self.deadline {
            return Err(error("7z-verwerkingstijd overschreden (600 seconden)"));
        }
        Ok(())
    }
}
impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        self.inner.read(out)
    }
}
impl<R: Seek> Seek for Checked<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.check()?;
        self.inner.seek(pos)
    }
}
struct Output<'a> {
    file: fs::File,
    remaining: u64,
    control: &'a Control,
}
impl Write for Output<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.control.check()?;
        if data.len() as u64 > self.remaining {
            return Err(error("7z-tussenkopie groter dan 4 GiB + 128 MiB"));
        }
        let n = self.file.write(data)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
fn version(path: &Path, expected: FileVersion) -> io::Result<()> {
    if file_version(&fs::symlink_metadata(path)?) != expected {
        return Err(error("7z-bron gewijzigd; opnieuw openen"));
    }
    Ok(())
}
type Sizes = std::collections::HashMap<PathBuf, u64>;
/// Decodes into a private TAR. Encrypted content without a key is an error, except for
/// `list_only`, which writes empty members and returns the real sizes for the browser.
fn transcode(
    path: &Path,
    expected: FileVersion,
    output: &Path,
    key: Option<&tools::ZipPassword>,
    list_only: bool,
    c: &Control,
) -> io::Result<Option<Sizes>> {
    c.check()?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > READ_INPUT || file_version(&metadata) != expected {
        return Err(error(
            "7z vereist een ongewijzigd gewoon bestand van maximaal 4 GiB",
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(600);
    let snapshot_path = output.with_extension("source.7z");
    let mut snapshot = fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&snapshot_path)?;
    let copied = io::copy(
        &mut Checked {
            inner: &file,
            control: c,
            deadline,
        }
        .take(READ_INPUT + 1),
        &mut snapshot,
    )?;
    if copied != metadata.len() || file_version(&file.metadata()?) != expected {
        let _ = fs::remove_file(&snapshot_path);
        return Err(error("7z gewijzigd tijdens lezen"));
    }
    version(path, expected)?;
    // Unlinked right away: the open handle keeps the private snapshot readable until we finish.
    fs::remove_file(&snapshot_path)?;
    check_header_budget(&crate::rar_archive::Mapped::new(&snapshot)?)?;
    snapshot.seek(SeekFrom::Start(0))?;
    let mut input = Checked {
        inner: io::BufReader::new(snapshot),
        control: c,
        deadline,
    };
    let password = key.map_or_else(sevenz_rust2::Password::empty, |key| key.text().into());
    // Header output is preflighted separately; dictionary limits are not process-memory limits.
    let archive = sevenz_rust2::Archive::read_with_memory_limit(&mut input, &password, 16 * 1024)
        .map_err(io::Error::other)?;
    validate(&archive, c)?;
    let encrypted = (0..archive.files.len()).any(|i| archive.is_file_encrypted(i));
    let names_only = encrypted && key.is_none();
    if names_only && !list_only {
        return Err(error(
            "Versleutelde 7z: open het archief in de archiefbrowser en stel een wachtwoord in",
        ));
    }
    let output = Output {
        file: fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(output)?,
        remaining: TOTAL + 128 * 1024 * 1024,
        control: c,
    };
    let mut tar = tar::Builder::new(output);
    let mut count = 0usize;
    let mut append = |entry: &sevenz_rust2::ArchiveEntry,
                      data: &mut dyn Read|
     -> Result<bool, sevenz_rust2::Error> {
        let result = (|| -> io::Result<()> {
            c.check()?;
            count += 1;
            if count > 100_000 {
                return Err(error("Te veel 7z-leden"));
            }
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(if entry.is_directory {
                tar::EntryType::Directory
            } else {
                tar::EntryType::Regular
            });
            header.set_size(if names_only { 0 } else { entry.size });
            header.set_mode(if entry.is_directory { 0o755 } else { 0o644 });
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            let mut checked = Checked {
                inner: if names_only { &mut io::empty() } else { data },
                control: c,
                deadline,
            };
            tar.append_data(
                &mut header,
                tar_archive::safe(Path::new(&entry.name))?,
                &mut checked,
            )?;
            Ok(())
        })();
        result?;
        Ok(true)
    };
    for index in 0..archive.blocks.len() {
        c.check()?;
        if names_only {
            break;
        }
        sevenz_rust2::BlockDecoder::new_with_memory_limit(
            1,
            64 * 1024,
            index,
            &archive,
            &password,
            &mut input,
        )
        .for_each_entries(&mut append)
        .map_err(|e| {
            if encrypted {
                // 7z has no password verifier: a wrong key surfaces as a decoder/CRC error.
                error(format!(
                    "7z-ontsleuteling mislukt: verkeerd wachtwoord of beschadigde gegevens ({e})"
                ))
            } else {
                io::Error::other(e)
            }
        })?;
    }
    for (index, entry) in archive.files.iter().enumerate() {
        if names_only || archive.stream_map.file_block_index[index].is_none() {
            append(entry, &mut io::empty()).map_err(io::Error::other)?;
        }
    }
    if count != archive.files.len() {
        return Err(error("7z-leden niet volledig verwerkt"));
    }
    tar.finish()?;
    tar.into_inner()?.file.sync_all()?;
    version(path, expected)?;
    c.check()?;
    if !names_only {
        return Ok(None);
    }
    let mut sizes = Sizes::new();
    for entry in &archive.files {
        sizes.insert(tar_archive::safe(Path::new(&entry.name))?, entry.size);
    }
    Ok(Some(sizes))
}

fn check_header_budget(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() < 32 || &bytes[..6] != b"7z\xbc\xaf\x27\x1c" {
        return Err(error("Ongeldige 7z-signatuur"));
    }
    if crc32fast::hash(&bytes[12..32]) != u32::from_le_bytes(bytes[8..12].try_into().unwrap()) {
        return Err(error("7z-startheader CRC ongeldig"));
    }
    let offset = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    let size = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
    if size == 0 || size > 1024 * 1024 {
        return Err(error("7z-header groter dan 1 MiB of leeg"));
    }
    let start = offset
        .checked_add(32)
        .ok_or_else(|| error("7z-headeroffset te groot"))?;
    let end = start
        .checked_add(size)
        .ok_or_else(|| error("7z-headerlengte te groot"))?;
    if end > bytes.len() as u64 {
        return Err(error("7z-header buiten bestand"));
    }
    let header = &bytes[start as usize..end as usize];
    if crc32fast::hash(header) != u32::from_le_bytes(bytes[28..32].try_into().unwrap()) {
        return Err(error("7z-header CRC ongeldig"));
    }
    if header[0] != 0x17 {
        return Ok(());
    } // Unencoded header: already bounded.
    // Reuse the library's StreamsInfo parser without decoding: wrap the encoded-header
    // streams in a plain Header/MainStreamsInfo. A compressed header is one stream,
    // but some writers omit SubStreamsInfo: try one dummy file, then an empty FilesInfo.
    // Neither probe decodes data; the same size/coder limits apply to either result.
    // The real archive (including its original CRCs) is parsed separately afterwards.
    let probe = |file_count| -> io::Result<sevenz_rust2::Archive> {
        let mut probe = bytes[..start as usize].to_vec();
        probe.extend_from_slice(&[0x01, 0x04]);
        probe.extend_from_slice(&header[1..]);
        probe.extend_from_slice(&[0x05, file_count, 0x00, 0x00]);
        let size = (probe.len() - start as usize) as u64;
        probe[20..28].copy_from_slice(&size.to_le_bytes());
        let crc = crc32fast::hash(&probe[start as usize..]);
        probe[28..32].copy_from_slice(&crc.to_le_bytes());
        let crc = crc32fast::hash(&probe[12..32]);
        probe[8..12].copy_from_slice(&crc.to_le_bytes());
        sevenz_rust2::Archive::read_with_memory_limit(
            &mut io::Cursor::new(probe),
            &sevenz_rust2::Password::empty(),
            1024,
        )
        .map_err(io::Error::other)
    };
    let metadata = probe(1).or_else(|_| probe(0))?;
    if metadata.blocks.len() != 1
        || metadata.blocks[0].get_unpack_size() > 1024 * 1024
        || metadata.blocks[0].coders.len() > 4
        || metadata.blocks[0]
            .coders
            .iter()
            .any(|coder| coder.encoder_method_id() == sevenz_rust2::EncoderMethod::ID_AES256_SHA256)
        || metadata.blocks[0]
            .coders
            .iter()
            .any(|coder| metadata.blocks[0].get_unpack_size_for_coder(coder) > 1024 * 1024)
    {
        return Err(error(
            "7z-header: maximaal 1 MiB uitgepakt, één blok/vier coders; versleutelde bestandsnamen niet ondersteund",
        ));
    }
    Ok(())
}

fn validate(archive: &sevenz_rust2::Archive, c: &Control) -> io::Result<()> {
    if archive.files.len() > 100_000 || archive.blocks.len() > 100_000 {
        return Err(error("7z bevat te veel leden/blokken"));
    }
    let mut total = 0u64;
    for entry in &archive.files {
        c.check()?;
        let name = tar_archive::safe(Path::new(&entry.name))?;
        let kind = (entry.windows_attributes >> 16) & 0o170000;
        if name.as_os_str().is_empty()
            || entry.is_anti_item
            || (entry.has_windows_attributes
                && (entry.windows_attributes & 0x400 != 0
                    || ![0, 0o040000, 0o100000].contains(&kind)))
            || (kind == 0o040000 && !entry.is_directory)
            || (kind == 0o100000 && entry.is_directory)
            || (entry.is_directory && (entry.size != 0 || entry.has_stream))
            || (!entry.has_stream && entry.size != 0)
            || (entry.size > 0 && !entry.has_crc)
        {
            return Err(error(
                "7z: links/speciale types, anti-items of ontbrekende bestands-CRC niet ondersteund",
            ));
        }
        total = total.saturating_add(entry.size);
        if entry.size > MEMBER || total > TOTAL {
            return Err(error("7z groter dan 512 MiB/lid of 4 GiB inhoud"));
        }
    }
    for block in &archive.blocks {
        if block.coders.len() > 4
            || block
                .coders
                .iter()
                .any(|coder| block.get_unpack_size_for_coder(coder) > TOTAL)
        {
            return Err(error(
                "7z-decoderketen te groot (maximaal vier coders / 4 GiB tussenstroom)",
            ));
        }
    }
    Ok(())
}

/// Entries plus whether content is encrypted (then listed from headers only, CRCs at read time).
pub(crate) fn inventory(
    path: &Path,
    expected: FileVersion,
    c: &Control,
) -> io::Result<(Vec<archive::Entry>, bool)> {
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let tar = temp.path().join("decoded.tar");
    let sizes = transcode(path, expected, &tar, None, true, c)?;
    let mut entries = tar_archive::inventory(&tar, file_version(&fs::metadata(&tar)?), c)?;
    version(path, expected)?;
    if let Some(sizes) = &sizes {
        for entry in entries.iter_mut().filter(|entry| !entry.directory) {
            entry.size = sizes.get(&entry.path).copied().unwrap_or(0);
            entry.encrypted = true;
        }
    }
    Ok((entries, sizes.is_some()))
}

pub fn extract(
    source: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error("7z vereist een nieuwe doelmap"));
    }
    let expected = file_version(&fs::symlink_metadata(source)?);
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(destination.parent().ok_or_else(|| error("Geen doelmap"))?)?;
    let tar = temp.path().join("decoded.tar");
    transcode(source, expected, &tar, None, false, c)?;
    let payload = temp.path().join("payload");
    tar_archive::process(&tar, Some(&payload), &[], c)?;
    version(source, expected)?;
    c.check()?;
    files::move_file(&payload, destination, protected)?;
    Ok(format!(
        "7z volledig uitgepakt naar {}; bron behouden",
        destination.display()
    ))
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
        return Err(error("7z vereist een nieuwe doelmap; geen overschrijven"));
    }
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(destination.parent().ok_or_else(|| error("Geen doelmap"))?)?;
    let tar = temp.path().join("decoded.tar");
    transcode(
        &source.path,
        source.version,
        &tar,
        source.password.as_ref(),
        false,
        c,
    )?;
    let mut decoded = source.clone();
    decoded.path = tar;
    decoded.version = file_version(&fs::metadata(&decoded.path)?);
    let payload = temp.path().join("payload");
    tar_archive::extract_selected(&decoded, paths, &payload, &[], c, member_limit)?;
    version(&source.path, source.version)?;
    c.check()?;
    files::move_file(&payload, destination, protected)?;
    Ok(format!(
        "7z-selectie uitgepakt naar {}. Bron behouden; geen oorspronkelijke metadata/rechten hersteld.",
        destination.display()
    ))
}
