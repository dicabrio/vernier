use crate::{
    files,
    operations::{Control, error, file_version},
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::atomic::Ordering,
};
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const MEMBER: u64 = 512 * 1024 * 1024;
pub fn supported(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    name.ends_with(".tar") || name.ends_with(".tar.gz") || name.ends_with(".tgz")
}
struct Bounded<'a, R> {
    inner: R,
    remaining: u64,
    control: &'a Control,
}
impl<R: Read> Read for Bounded<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.control.check()?;
        if bytes.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0];
            return if self.inner.read(&mut probe)? == 0 {
                Ok(0)
            } else {
                Err(error("TAR-leeslimiet overschreden of bron gegroeid"))
            };
        }
        let length = bytes.len().min(self.remaining as usize);
        let n = self.inner.read(&mut bytes[..length])?;
        self.remaining -= n as u64;
        Ok(n)
    }
}
pub(crate) fn safe(path: &Path) -> io::Result<PathBuf> {
    let text = path
        .to_str()
        .ok_or_else(|| error("TAR-naam moet UTF-8 zijn"))?;
    if text.is_empty()
        || text.len() > 4096
        || text.contains(['\\', ':'])
        || text.chars().any(char::is_control)
        || path.components().count() > 64
    {
        return Err(error("Ongeldige TAR-naam"));
    }
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => result.push(name),
            Component::CurDir => {}
            _ => return Err(error("TAR-pad is absoluut of bevat ..")),
        }
    }
    Ok(result)
}
pub fn create(
    sources: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    control: &Control,
) -> io::Result<String> {
    control.check()?;
    if sources.is_empty() || !supported(destination) {
        return Err(error("Selecteer bronnen en kies .tar, .tar.gz of .tgz"));
    }
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error("TAR-doel bestaat al"));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?;
    for source in sources {
        if parent.starts_with(source.canonicalize()?) {
            return Err(error(
                "Archief mag niet binnen een geselecteerde bronmap liggen",
            ));
        }
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    if destination
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".tar")
    {
        write_sources(sources, temporary.as_file_mut(), control)?;
    } else {
        let mut gzip =
            flate2::write::GzEncoder::new(temporary.as_file_mut(), flate2::Compression::default());
        write_sources(sources, &mut gzip, control)?;
        gzip.finish()?;
    }
    temporary.as_file().sync_all()?;
    control.check()?;
    temporary
        .persist_noclobber(destination)
        .map_err(|e| e.error)?;
    control.record(format!("TAR gepubliceerd: {}", destination.display()));
    Ok(format!("TAR gemaakt: {}", destination.display()))
}

pub(crate) fn write_sources(
    sources: &[PathBuf],
    output: &mut dyn Write,
    control: &Control,
) -> io::Result<()> {
    let mut builder = tar::Builder::new(output);
    let mut names = std::collections::BTreeSet::new();
    let mut total = 0;
    let mut name_bytes = 0;
    let mut records = 0;
    for source in sources {
        let parent = source
            .parent()
            .ok_or_else(|| error("Selecteer geen bestandssysteemwortel"))?;
        for path in crate::operations::walk(source, control)? {
            control.check()?;
            let name = safe(path.strip_prefix(parent).map_err(io::Error::other)?)?;
            if name.as_os_str().is_empty() || !names.insert(name.to_string_lossy().to_lowercase()) {
                return Err(error("Lege of dubbele TAR-naam"));
            }
            name_bytes += name.as_os_str().len();
            // GNU long names consume an additional record, including for directories.
            records += 1 + usize::from(name.as_os_str().len() >= 100);
            if name_bytes > 8 * 1024 * 1024 || records > 100_000 {
                return Err(error("TAR te groot (8 MiB namen / 100.000 records)"));
            }
            control.status(format!("TAR maken: {}", path.display()));
            let meta = fs::symlink_metadata(&path)?;
            let mut header = tar::Header::new_gnu();
            // ponytail: portable data archive, not a permissions/ACL/ownership backup.
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            if meta.is_dir() {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_size(0);
                header.set_cksum();
                builder.append_data(&mut header, &name, io::empty())?;
            } else if meta.is_file() {
                if meta.len() > MEMBER || meta.len() > TOTAL - total {
                    return Err(error("TAR te groot (512 MiB/bestand, 4 GiB totaal)"));
                }
                let mut file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&path)?;
                let version = file_version(&meta);
                if !file.metadata()?.is_file() || file_version(&file.metadata()?) != version {
                    return Err(error("TAR-bron gewijzigd voor lezen"));
                }
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(meta.len());
                header.set_cksum();
                let mut input = Bounded {
                    inner: &mut file,
                    remaining: meta.len(),
                    control,
                };
                builder.append_data(&mut header, &name, &mut input)?;
                if input.remaining != 0
                    || file_version(&file.metadata()?) != version
                    || file_version(&fs::symlink_metadata(&path)?) != version
                {
                    return Err(error("TAR-bron gewijzigd tijdens lezen"));
                }
                total += meta.len();
                control.bytes.fetch_add(meta.len(), Ordering::Relaxed);
            } else {
                return Err(error("TAR maken volgt geen links of speciale bestanden"));
            }
            control.items.fetch_add(1, Ordering::Relaxed);
        }
    }
    builder.finish()
}

pub fn process(
    source: &Path,
    destination: Option<&Path>,
    protected: &[PathBuf],
    control: &Control,
) -> io::Result<String> {
    process_inner(source, destination, protected, control, None, None, MEMBER)
        .map(|(report, _)| report)
}

pub(crate) fn inventory(
    source: &Path,
    version: crate::operations::FileVersion,
    control: &Control,
) -> io::Result<Vec<crate::archive::Entry>> {
    process_inner(source, None, &[], control, None, Some(version), MEMBER)
        .map(|(_, entries)| entries)
}

pub(crate) fn extract_selected(
    source: &crate::archive::Source,
    paths: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    control: &Control,
    member_limit: u64,
) -> io::Result<String> {
    process_inner(
        &source.path,
        Some(destination),
        protected,
        control,
        Some(paths),
        Some(source.version),
        member_limit,
    )
    .map(|(report, _)| report)
}

fn process_inner(
    source: &Path,
    destination: Option<&Path>,
    protected: &[PathBuf],
    control: &Control,
    selection: Option<&[PathBuf]>,
    expected: Option<crate::operations::FileVersion>,
    member_limit: u64,
) -> io::Result<(String, Vec<crate::archive::Entry>)> {
    control.check()?;
    let selected = selection
        .map(|paths| -> io::Result<std::collections::BTreeSet<PathBuf>> {
            if paths.is_empty() || paths.len() > 100_000 {
                return Err(error("Selecteer 1–100.000 archiefpaden"));
            }
            let mut names = 0usize;
            for path in paths {
                names = names.saturating_add(path.as_os_str().len());
                if safe(path)? != *path || path.as_os_str().is_empty() || names > 8 * 1024 * 1024 {
                    return Err(error("Ongeldige of te grote TAR-selectie"));
                }
            }
            Ok(paths.iter().cloned().collect())
        })
        .transpose()?;
    if let Some(path) = destination {
        files::writable(path, protected)?;
        if fs::symlink_metadata(path).is_ok() {
            return Err(error("TAR uitpakken vereist een nieuwe doelmap"));
        }
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let before = file.metadata()?;
    if !before.is_file() || expected.is_some_and(|version| version != file_version(&before)) {
        return Err(error(
            "TAR-bron gewijzigd of geen gewoon bestand; open de browser opnieuw",
        ));
    }
    let raw = Bounded {
        inner: file.try_clone()?,
        remaining: TOTAL + 128 * 1024 * 1024,
        control,
    };
    let compressed = !source
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".tar");
    let input: Box<dyn Read + '_> = if compressed {
        Box::new(flate2::read::MultiGzDecoder::new(raw))
    } else {
        Box::new(raw)
    };
    let mut archive = tar::Archive::new(Bounded {
        inner: input,
        remaining: TOTAL + 128 * 1024 * 1024,
        control,
    });
    let stage = destination
        .map(|path| tempfile::tempdir_in(path.parent().ok_or_else(|| error("Geen doelmap"))?))
        .transpose()?;
    let mut nodes: BTreeMap<String, (PathBuf, bool, bool, u64)> = BTreeMap::new();
    let mut names_bytes = 0usize;
    let mut pending_name = None;
    let mut pending_size = None;
    let mut total = 0;
    let mut report = String::new();
    let mut count = 0;
    let mut chosen_count = 0;
    // Raw entries avoid allocating an unbounded GNU/PAX extension or sparse map inside the parser.
    for (index, member) in archive.entries()?.raw(true).enumerate() {
        if index >= 100_000 {
            return Err(error("Meer dan 100.000 TAR-records"));
        }
        control.check()?;
        let mut member = member?;
        let kind = member.header().entry_type();
        let size = member.size();
        if kind.is_gnu_longname() {
            if size > 4097 || pending_name.is_some() {
                return Err(error("Ongeldige GNU lange naam"));
            }
            let mut name = String::new();
            member.read_to_string(&mut name)?;
            pending_name = Some(PathBuf::from(name.trim_end_matches('\0')));
            continue;
        }
        if kind.is_pax_local_extensions() {
            if size > 64 * 1024 || pending_size.is_some() {
                return Err(error("PAX-header te groot of dubbel"));
            }
            let mut keys = std::collections::BTreeSet::new();
            for field in member
                .pax_extensions()?
                .ok_or_else(|| error("Ongeldige PAX-header"))?
            {
                let field = field?;
                let key = field.key().map_err(io::Error::other)?;
                if !keys.insert(key.to_owned())
                    || key.starts_with("GNU.sparse")
                    || key == "SCHILY.realsize"
                {
                    return Err(error("Dubbele of sparse PAX-attributen geweigerd"));
                }
                match key {
                    "path" => {
                        if pending_name.is_some() {
                            return Err(error("Dubbele TAR-padmetadata"));
                        }
                        pending_name =
                            Some(PathBuf::from(field.value().map_err(io::Error::other)?));
                    }
                    "size" => {
                        pending_size = Some(
                            field
                                .value()
                                .map_err(io::Error::other)?
                                .parse::<u64>()
                                .map_err(|_| error("Ongeldige PAX-grootte"))?,
                        )
                    }
                    _ if matches!(
                        key,
                        "mtime"
                            | "atime"
                            | "ctime"
                            | "uid"
                            | "gid"
                            | "uname"
                            | "gname"
                            | "charset"
                            | "comment"
                            | "hdrcharset"
                            | "SCHILY.fflags"
                            | "SCHILY.dev"
                            | "SCHILY.ino"
                            | "SCHILY.nlink"
                            | "LIBARCHIVE.creationtime"
                    ) || key.starts_with("SCHILY.xattr.")
                        || key.starts_with("LIBARCHIVE.xattr.") => {}
                    _ => return Err(error(format!("Niet ondersteund PAX-attribuut: {key}"))),
                }
            }
            continue;
        }
        if !kind.is_file() && !kind.is_dir() {
            return Err(error(
                "TAR-links, speciale/sparse bestanden en globale extensies worden geweigerd",
            ));
        }
        if pending_size.take().is_some_and(|s| s != size) {
            return Err(error("Afwijkende PAX-grootte niet ondersteund"));
        }
        let raw_path = pending_name.take().unwrap_or(member.path()?.into_owned());
        let path = safe(&raw_path)?;
        if size > MEMBER || (kind.is_dir() && size != 0) {
            return Err(error("TAR-lid te groot of map met gegevens"));
        }
        if path.as_os_str().is_empty() {
            if kind.is_dir() {
                continue;
            }
            return Err(error("Leeg TAR-bestandspad"));
        }
        let mut parent = path.clone();
        let mut directory = kind.is_dir();
        let mut explicit = true;
        while !parent.as_os_str().is_empty() {
            let key = parent.to_string_lossy().to_lowercase();
            if let Some(old) = nodes.get_mut(&key) {
                if old.0 != parent || !old.1 || !directory || (old.2 && explicit) {
                    return Err(error("Dubbele/conflicterende TAR-paden"));
                }
                old.2 |= explicit;
            } else {
                names_bytes += key.len();
                if nodes.len() >= 100_000 || names_bytes > 8 * 1024 * 1024 {
                    return Err(error("TAR-boom te groot"));
                }
                nodes.insert(
                    key,
                    (
                        parent.clone(),
                        directory,
                        explicit,
                        if directory { 0 } else { size },
                    ),
                );
            }
            parent.pop();
            directory = true;
            explicit = false;
        }
        count += 1;
        control.status(format!("TAR: {}", path.display()));
        let chosen = selected
            .as_ref()
            .is_none_or(|selected| path.ancestors().any(|p| selected.contains(p)));
        if chosen && size > member_limit {
            return Err(error("Geselecteerd TAR-lid overschrijdt de leeslimiet"));
        }
        chosen_count += usize::from(chosen);
        let mut output = None;
        if chosen && let Some(stage) = &stage {
            let target = stage.path().join(&path);
            if kind.is_dir() {
                fs::create_dir_all(target)?;
            } else {
                fs::create_dir_all(target.parent().unwrap())?;
                output = Some(
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(target)?,
                );
            }
        }
        let mut copied = 0;
        let mut buffer = [0; 65536];
        loop {
            control.check()?;
            let n = member.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            copied += n as u64;
            total += n as u64;
            if copied > MEMBER || total > TOTAL {
                return Err(error(
                    "TAR-uitpaklimiet overschreden (512 MiB/lid, 4 GiB totaal)",
                ));
            }
            if let Some(file) = &mut output {
                file.write_all(&buffer[..n])?;
            }
            control.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        if copied != size {
            return Err(error("Afgebroken TAR-lid"));
        }
        if let Some(file) = output {
            file.sync_all()?;
        }
        control.items.fetch_add(1, Ordering::Relaxed);
        if destination.is_none() && expected.is_none() {
            report.push_str(&format!(
                "{} {size:>12} {}\n",
                if kind.is_dir() { "MAP" } else { "BESTAND" },
                path.display()
            ));
            if report.len() > 4 * 1024 * 1024 {
                return Err(error("TAR-lijst groter dan 4 MiB"));
            }
        }
    }
    if pending_name.is_some() || pending_size.is_some() {
        return Err(error("TAR eindigt met ongebruikte metadata"));
    }
    // Drain padding and the gzip trailer: bad CRC/truncation must fail before publication.
    let mut input = archive.into_inner();
    let mut padding = [0; 65536];
    loop {
        let n = input.read(&mut padding)?;
        if n == 0 {
            break;
        }
        if padding[..n].iter().any(|&b| b != 0) {
            return Err(error("Onverwachte gegevens na TAR-einde"));
        }
    }
    if file_version(&before) != file_version(&file.metadata()?)
        || file_version(&before) != file_version(&fs::symlink_metadata(source)?)
    {
        return Err(error("TAR-bron gewijzigd tijdens lezen"));
    }
    control.check()?;
    if let Some(selected) = &selected {
        for path in selected {
            if !nodes
                .get(&path.to_string_lossy().to_lowercase())
                .is_some_and(|node| node.0 == *path)
            {
                return Err(error(format!(
                    "Geselecteerd TAR-pad ontbreekt: {}",
                    path.display()
                )));
            }
        }
    }
    let entries = nodes
        .into_values()
        .map(|(path, directory, _, size)| crate::archive::Entry {
            path,
            directory,
            size,
            index: 0,
            encrypted: false,
        })
        .collect();
    if let (Some(stage), Some(destination)) = (stage, destination) {
        files::move_file(stage.path(), destination, protected)?;
        return Ok((
            format!(
                "TAR uitgepakt: {} · {chosen_count} gekozen items / {count} gecontroleerde items",
                destination.display()
            ),
            entries,
        ));
    }
    Ok((
        format!("TAR: {} · {count} items\n{report}", source.display()),
        entries,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> io::Result<Vec<u8>> {
        let mut builder = tar::Builder::new(Vec::new());
        builder.append_pax_extensions([("path", "folder/é space.txt".as_bytes())])?;
        let mut header = tar::Header::new_ustar();
        header.set_size(5);
        header.set_mode(0o600);
        header.set_cksum();
        builder.append_data(&mut header, "placeholder", b"hello".as_slice())?;
        builder.into_inner()
    }
    #[test]
    fn create_tar_roundtrips_and_refuses_unsafe_publication() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        fs::create_dir(source.join("empty"))?;
        fs::write(source.join("zero"), [])?;
        let long = format!("{} space.txt", "é".repeat(65));
        fs::write(source.join(&long), b"fixture data")?;
        let c = Control::default();
        for suffix in ["tar", "tar.gz", "tgz"] {
            let archive = temp.path().join(format!("created.{suffix}"));
            crate::work::run(
                crate::work::Work::TarCreate(vec![source.clone()], archive.clone()),
                &[],
                &c,
            )?;
            let original = fs::read(&archive)?;
            let out = temp.path().join(format!("out-{suffix}"));
            process(&archive, Some(&out), &[], &c)?;
            assert_eq!(fs::read(out.join("source").join(&long))?, b"fixture data");
            assert!(out.join("source/empty").is_dir());
            assert_eq!(fs::metadata(out.join("source/zero"))?.len(), 0);
            assert!(create(std::slice::from_ref(&source), &archive, &[], &c).is_err());
            assert_eq!(fs::read(&archive)?, original);
            let native = temp.path().join(format!("native-{suffix}"));
            fs::create_dir(&native)?;
            let mut command = std::process::Command::new("/usr/bin/tar");
            command
                .args(["--no-same-owner", "-xf"])
                .arg(&archive)
                .arg("-C")
                .arg(&native);
            crate::tools::command(command, &[], &c)?;
            assert_eq!(
                fs::read(native.join("source").join(&long))?,
                b"fixture data"
            );
            assert!(native.join("source/empty").is_dir());
        }
        let rejected = temp.path().join("rejected.tar.gz");
        let before = fs::read_dir(temp.path())?.count();
        assert!(create(&[], &rejected, &[], &c).is_err());
        assert!(
            create(
                std::slice::from_ref(&source),
                &source.join("inside.tar"),
                &[],
                &c
            )
            .is_err()
        );
        assert!(
            create(
                std::slice::from_ref(&source),
                &rejected,
                &[temp.path().canonicalize()?],
                &c
            )
            .is_err()
        );
        let cancel = Control::default();
        cancel.cancelled.store(true, Ordering::Relaxed);
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &cancel).is_err());
        assert!(create(&[source.clone(), source.clone()], &rejected, &[], &c).is_err());
        std::os::unix::fs::symlink("zero", source.join("link"))?;
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &c).is_err());
        fs::remove_file(source.join("link"))?;
        fs::write(source.join("bad:name"), [])?;
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &c).is_err());
        fs::remove_file(source.join("bad:name"))?;
        // Owned sparse fixture: metadata only, never read/written as a 512 MiB payload.
        let huge = source.join("huge");
        fs::File::create(&huge)?.set_len(MEMBER + 1)?;
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &c).is_err());
        fs::remove_file(huge)?;
        assert!(!rejected.exists());
        std::os::unix::fs::symlink("absent", &rejected)?;
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &c).is_err());
        assert_eq!(fs::read_link(&rejected)?, PathBuf::from("absent"));
        fs::remove_file(&rejected)?;
        let fifo = source.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(create(std::slice::from_ref(&source), &rejected, &[], &c).is_err());
        fs::remove_file(fifo)?;
        assert_eq!(fs::read_dir(temp.path())?.count(), before);
        assert_eq!(fs::read(source.join(long))?, b"fixture data");
        Ok(())
    }

    #[test]
    fn create_checks_source_changes_cancellation_and_write_failure() -> io::Result<()> {
        struct ChangeOnHeader<'a> {
            path: &'a Path,
            control: &'a Control,
            cancel: bool,
            fired: bool,
        }
        impl Write for ChangeOnHeader<'_> {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                if !self.fired {
                    self.fired = true;
                    if self.cancel {
                        self.control.cancelled.store(true, Ordering::Relaxed);
                    } else {
                        fs::write(self.path, b"changed content")?;
                    }
                }
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        struct Fail;
        impl Write for Fail {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("owned simulated write failure"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("source");
        for cancel in [false, true] {
            fs::write(&path, b"original")?;
            let control = Control::default();
            let mut output = ChangeOnHeader {
                path: &path,
                control: &control,
                cancel,
                fired: false,
            };
            assert!(write_sources(std::slice::from_ref(&path), &mut output, &control).is_err());
            if cancel {
                assert_eq!(fs::read(&path)?, b"original");
            }
        }
        assert!(write_sources(&[path], &mut Fail, &Control::default()).is_err());
        Ok(())
    }

    #[test]
    fn tar_and_gzip_are_staged_bounded_and_compatible() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let bytes = fixture()?;
        for name in ["sample.tar", "sample.tar.gz", "sample.tgz"] {
            let path = temp.path().join(name);
            if name.ends_with(".tar") {
                fs::write(&path, &bytes)?;
            } else {
                let mut writer = flate2::write::GzEncoder::new(
                    fs::File::create(&path)?,
                    flate2::Compression::default(),
                );
                writer.write_all(&bytes)?;
                writer.finish()?;
            }
            let c = Control::default();
            let before = fs::read(&path)?;
            assert!(process(&path, None, &[], &c)?.contains("folder/é space.txt"));
            let destination = temp.path().join(format!("out-{name}"));
            process(&path, Some(&destination), &[], &c)?;
            assert_eq!(
                fs::read_to_string(destination.join("folder/é space.txt"))?,
                "hello"
            );
            assert!(process(&path, Some(&destination), &[], &c).is_err());
            let mut native = std::process::Command::new("/usr/bin/tar");
            native.arg("-tf").arg(&path);
            let listing = crate::tools::command(native, &[], &c)?;
            assert!(
                listing.contains("folder/") && listing.contains("space.txt"),
                "{listing:?}"
            );
            let native_destination = temp.path().join(format!("native-{name}"));
            fs::create_dir(&native_destination)?;
            let mut native = std::process::Command::new("/usr/bin/tar");
            native
                .args(["--no-same-owner", "-xf"])
                .arg(&path)
                .arg("-C")
                .arg(&native_destination);
            crate::tools::command(native, &[], &c)?;
            assert_eq!(
                fs::read_to_string(native_destination.join("folder/é space.txt"))?,
                "hello"
            );
            assert_eq!(fs::read(&path)?, before);
            if !name.ends_with(".tar") {
                let mut corrupt = before;
                let end = corrupt.len() - 8;
                corrupt[end] ^= 1;
                fs::write(&path, corrupt)?;
                let destination = temp.path().join(format!("bad-{name}"));
                assert!(process(&path, Some(&destination), &[], &c).is_err());
                assert!(!destination.exists());
            }
        }
        Ok(())
    }
    #[test]
    fn tar_rejects_links_traversal_and_protected_destinations() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("bad.tar");
        let destination = temp.path().join("output");
        let c = Control::default();
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("/tmp")?;
        header.set_cksum();
        builder.append_data(&mut header, "link", io::empty())?;
        fs::write(&path, builder.into_inner()?)?;
        assert!(process(&path, Some(&destination), &[], &c).is_err());
        assert!(!destination.exists());
        let mut builder = tar::Builder::new(Vec::new());
        builder.append_pax_extensions([("path", b"../escape".as_slice())])?;
        let mut header = tar::Header::new_ustar();
        header.set_size(1);
        header.set_mode(0o600);
        header.set_cksum();
        builder.append_data(&mut header, "safe-name", b"x".as_slice())?;
        fs::write(&path, builder.into_inner()?)?;
        assert!(process(&path, Some(&destination), &[], &c).is_err());
        assert!(!destination.exists());
        assert!(!temp.path().join("escape").exists());
        let mut bounded = Bounded {
            inner: b"12345".as_slice(),
            remaining: 4,
            control: &c,
        };
        assert!(bounded.read_to_end(&mut Vec::new()).is_err());
        assert!(safe(Path::new("../escape")).is_err());
        assert!(safe(Path::new("/absolute")).is_err());
        assert_eq!(
            safe(Path::new("./folder/file"))?,
            PathBuf::from("folder/file")
        );
        for (kind, size) in [
            (tar::EntryType::Regular, MEMBER + 1),
            (tar::EntryType::XHeader, 64 * 1024 + 1),
            (tar::EntryType::GNULongName, 4098),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_path("oversize")?;
            header.set_entry_type(kind);
            header.set_size(size);
            header.set_mode(0o600);
            header.set_cksum();
            fs::write(&path, header.as_bytes())?;
            assert!(process(&path, Some(&destination), &[], &c).is_err());
            assert!(!destination.exists());
        }
        fs::write(&path, fixture()?)?;
        assert!(
            process(
                &path,
                Some(&destination),
                &[temp.path().canonicalize()?],
                &c
            )
            .is_err()
        );
        assert!(!destination.exists());
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(process(&path, Some(&destination), &[], &c).is_err());
        assert!(!destination.exists());
        Ok(())
    }
}
