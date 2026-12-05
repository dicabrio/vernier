//! Background jobs behind the Total Commander-style commands. Mutating jobs are wrapped in
//! `Work::System` and always pass the confirmation dialog; read-only jobs run directly.
use crate::{
    attributes, checksums, codec, comments, files,
    operations::{Control, error},
    split, system,
    work::Work,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Purpose {
    LoadSelection(usize),
    LoadList(usize, String),
    OpenTabs { side: usize, append: bool },
    OpenBar { which: u8, menu: bool },
    Paste { destination: PathBuf, moving: bool },
    PrintPreview(String),
    Info(String),
}

pub enum SysResult {
    Message(String),
    Report(String),
    Paths(Purpose, Vec<PathBuf>),
    Text(Purpose, String),
}

#[derive(Clone)]
pub enum SysJob {
    Attributes(Vec<PathBuf>, attributes::Change),
    Comment(PathBuf, String),
    Symlink(PathBuf, PathBuf),
    Alias(PathBuf, PathBuf),
    Split(PathBuf, PathBuf, u64),
    Combine(PathBuf, PathBuf),
    Encode(Vec<PathBuf>, PathBuf, codec::Format),
    Decode(Vec<PathBuf>, PathBuf),
    CrcCreate { sources: Vec<PathBuf>, root: PathBuf, destination: PathBuf, algorithm: checksums::Algorithm, per_file: bool },
    WriteFile(PathBuf, Vec<u8>),
    Unpack(Vec<PathBuf>, PathBuf),
    PackMove(Box<Work>, Vec<PathBuf>),
    Admin(String),
    ShareDir(PathBuf, bool),
    RenameVolume(PathBuf, String),
    Unmount(PathBuf),
    Eject(PathBuf),
    Print(Vec<PathBuf>),
    PrintText(String, String),
    Shell(String, PathBuf),
    CrcVerify(PathBuf),
    TestArchives(Vec<PathBuf>),
    Lsof(PathBuf),
    SysInfo,
    VersionInfo(PathBuf),
    VolumeInfo(PathBuf),
    Share(Vec<PathBuf>, String),
    ClipboardSet(Vec<PathBuf>),
    ClipboardRead(Purpose),
    ClipboardText(Purpose),
    ReadText(PathBuf, Purpose),
    CompareBinary(PathBuf, PathBuf),
    Listing(PathBuf, bool),
    Properties(PathBuf),
}

impl SysJob {
    pub fn summary(&self) -> String {
        let list = |paths: &[PathBuf]| paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
        match self {
            SysJob::Attributes(paths, change) => format!("Attributen wijzigen ({change:?}) van {} items:\n{}", paths.len(), list(paths)),
            SysJob::Comment(path, text) => format!("Commentaar van {} instellen op “{text}” (descript.ion)", path.display()),
            SysJob::Symlink(source, link) => format!("Symbolische link {} → {}", link.display(), source.display()),
            SysJob::Alias(source, dir) => format!("Finder-alias van {} in {}", source.display(), dir.display()),
            SysJob::Split(source, dir, size) => format!("{} splitsen in delen van {size} bytes in {}", source.display(), dir.display()),
            SysJob::Combine(first, dest) => format!("Delen vanaf {} samenvoegen naar {}", first.display(), dest.display()),
            SysJob::Encode(paths, dir, format) => format!("{} bestanden coderen als {format:?} in {}", paths.len(), dir.display()),
            SysJob::Decode(paths, dir) => format!("{} bestanden decoderen (MIME/UUE/XXE/BinHex) naar {}", paths.len(), dir.display()),
            SysJob::CrcCreate { sources, destination, algorithm, per_file, .. } => format!(
                "{} checksums maken voor {} items → {}",
                algorithm.label(),
                sources.len(),
                if *per_file { "één bestand per bestand".into() } else { destination.display().to_string() }
            ),
            SysJob::WriteFile(path, bytes) => format!("{} bytes schrijven naar {} (bestaand bestand wordt vervangen)", bytes.len(), path.display()),
            SysJob::Unpack(paths, dir) => format!("{} archieven uitpakken naar nieuwe submappen in {}", paths.len(), dir.display()),
            SysJob::PackMove(work, sources) => format!("{}\nDaarna gaan {} bronnen naar de prullenmand.", work.summary(), sources.len()),
            SysJob::Admin(cmd) => format!("Met beheerdersrechten uitvoeren (macOS vraagt je wachtwoord):\n{cmd}"),
            SysJob::ShareDir(path, on) => format!("Map {} {} (beheerdersrechten)", path.display(), if *on { "delen via Bestandsdeling" } else { "niet meer delen" }),
            SysJob::RenameVolume(path, name) => format!("Volume {} hernoemen naar {name}", path.display()),
            SysJob::Unmount(path) => format!("Volume {} ontkoppelen", path.display()),
            SysJob::Eject(path) => format!("Volume {} uitwerpen", path.display()),
            SysJob::Print(paths) => format!("{} bestanden naar de standaardprinter sturen:\n{}", paths.len(), list(paths)),
            SysJob::PrintText(title, _) => format!("Lijst “{title}” afdrukken op de standaardprinter"),
            SysJob::Shell(cmd, dir) => format!("Opdracht in {}: {cmd}", dir.display()),
            SysJob::CrcVerify(path) => format!("Checksums controleren: {}", path.display()),
            SysJob::TestArchives(paths) => format!("{} archieven testen", paths.len()),
            SysJob::Lsof(path) => format!("Wie heeft {} geopend?", path.display()),
            SysJob::SysInfo => "Systeeminformatie".into(),
            SysJob::VersionInfo(path) => format!("Versie-informatie: {}", path.display()),
            SysJob::VolumeInfo(path) => format!("Volume-informatie: {}", path.display()),
            SysJob::Share(paths, service) => format!("{} items delen via {service}", paths.len()),
            SysJob::ClipboardSet(paths) => format!("{} items naar het klembord", paths.len()),
            SysJob::ClipboardRead(_) | SysJob::ClipboardText(_) => "Klembord lezen".into(),
            SysJob::ReadText(path, _) => format!("Lezen: {}", path.display()),
            SysJob::CompareBinary(a, b) => format!("Binair vergelijken: {} ↔ {}", a.display(), b.display()),
            SysJob::Listing(path, sub) => format!("Lijst maken van {}{}", path.display(), if *sub { " met submappen" } else { "" }),
            SysJob::Properties(path) => format!("Eigenschappen: {}", path.display()),
        }
    }
}

/// The archive extraction job for any supported format, into a new folder `destination`.
pub fn extract_work(archive: &Path, destination: PathBuf) -> Option<Work> {
    let path = archive.to_path_buf();
    if crate::rar_archive::supported(archive) {
        Some(Work::RarExtract(path, destination))
    } else if crate::tar_archive::supported(archive) {
        Some(Work::TarExtract(path, destination))
    } else if crate::seven_archive::supported(archive) {
        Some(Work::SevenExtract(path, destination))
    } else if archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        Some(Work::ZipExtract(path, destination, None))
    } else {
        None
    }
}

fn stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for suffix in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if name.to_lowercase().ends_with(suffix) {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Write `bytes` to `path`, replacing an existing regular file atomically (after confirmation).
pub fn write_file(path: &Path, bytes: &[u8], protected: &[PathBuf]) -> io::Result<()> {
    files::writable(path, protected)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.is_file()
    {
        return Err(error("Doel bestaat en is geen gewoon bestand"));
    }
    let parent = path.parent().ok_or_else(|| error("Geen map"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn listing(root: &Path, sub: bool, c: &Control) -> io::Result<String> {
    let mut text = format!("Inhoud van {}\n\n", root.display());
    let mut stack = vec![root.to_path_buf()];
    let mut lines = 0;
    while let Some(dir) = stack.pop() {
        c.check()?;
        let mut items: Vec<_> = fs::read_dir(&dir)?.filter_map(Result::ok).collect();
        items.sort_by_key(|i| i.file_name());
        if dir != root {
            text.push_str(&format!("\n{}\n", dir.strip_prefix(root).unwrap_or(&dir).display()));
        }
        for item in items {
            let meta = fs::symlink_metadata(item.path())?;
            let time = meta.modified().map(crate::panel::format_time).unwrap_or_default();
            if meta.is_dir() {
                text.push_str(&format!("  {:<50} {:>14} {time}\n", item.file_name().to_string_lossy(), "<MAP>"));
                if sub {
                    stack.push(item.path());
                }
            } else {
                text.push_str(&format!("  {:<50} {:>14} {time}\n", item.file_name().to_string_lossy(), meta.len()));
            }
            lines += 1;
            if lines > 100_000 {
                text.push_str("\n[afgekapt na 100.000 regels]\n");
                return Ok(text);
            }
        }
    }
    Ok(text)
}

fn compare_binary(a: &Path, b: &Path, c: &Control) -> io::Result<String> {
    use std::io::Read;
    let (ma, mb) = (fs::metadata(a)?, fs::metadata(b)?);
    let mut fa = io::BufReader::new(fs::File::open(a)?);
    let mut fb = io::BufReader::new(fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    let mut offset = 0u64;
    let mut differences = Vec::new();
    loop {
        c.check()?;
        let na = fa.read(&mut ba)?;
        let nb = fb.read(&mut bb)?;
        let n = na.min(nb);
        for i in 0..n {
            if ba[i] != bb[i] && differences.len() < 100 {
                differences.push(format!("0x{:010X}: {:02X} ≠ {:02X}", offset + i as u64, ba[i], bb[i]));
            }
        }
        offset += n as u64;
        if na == 0 || nb == 0 || differences.len() >= 100 {
            break;
        }
    }
    Ok(if differences.is_empty() && ma.len() == mb.len() {
        format!("Bestanden zijn identiek ({} bytes).", ma.len())
    } else {
        format!(
            "Bestanden verschillen. Groottes: {} / {} bytes.\nEerste verschillen (max. 100):\n{}",
            ma.len(),
            mb.len(),
            differences.join("\n")
        )
    })
}

fn properties(path: &Path, c: &Control) -> io::Result<String> {
    let info = attributes::describe(path)?;
    let meta = fs::symlink_metadata(path)?;
    let mut text = format!(
        "Pad: {}\nGrootte: {} bytes\nModus: {} ({:o})\nEigenaar: {} / groep: {}\nVerborgen: {} · Vergrendeld: {}\nGewijzigd: {}\nGeopend: {}\n",
        path.display(),
        meta.len(),
        info.mode,
        info.octal,
        info.owner,
        info.group,
        if info.hidden { "ja" } else { "nee" },
        if info.locked { "ja" } else { "nee" },
        crate::panel::format_time(info.modified),
        crate::panel::format_time(info.accessed),
    );
    if let Some(created) = info.created {
        text.push_str(&format!("Aangemaakt: {}\n", crate::panel::format_time(created)));
    }
    if !info.acl.is_empty() {
        text.push_str(&format!("ACL:\n  {}\n", info.acl.join("\n  ")));
    }
    if !info.xattrs.is_empty() {
        text.push_str(&format!("Uitgebreide attributen: {}\n", info.xattrs.join(", ")));
    }
    if meta.is_file() && meta.len() <= 512 * 1024 * 1024 {
        text.push_str(&format!("SHA-256: {}\n", crate::operations::checksum(path, c)?));
    }
    text.push_str(&format!("\n{}", system::version_info(path, c)));
    Ok(text)
}

pub fn run(job: SysJob, protected: &[PathBuf], c: &Control) -> io::Result<SysResult> {
    use SysResult::*;
    c.check()?;
    Ok(match job {
        SysJob::Attributes(paths, change) => Report(attributes::apply(&paths, &change, protected, c)?),
        SysJob::Comment(path, text) => {
            let file = comments::set(&path, &text, protected)?;
            Message(format!("Commentaar opgeslagen in {}", file.display()))
        }
        SysJob::Symlink(source, link) => {
            files::writable(&link, protected)?;
            std::os::unix::fs::symlink(&source, &link)?;
            Message(format!("Link gemaakt: {}", link.display()))
        }
        SysJob::Alias(source, dir) => {
            files::writable(&dir.join("alias"), protected)?;
            system::make_alias(&source, &dir, c)?;
            Message(format!("Finder-alias gemaakt in {}", dir.display()))
        }
        SysJob::Split(source, dir, size) => Report(split::split(&source, &dir, size, protected, c)?),
        SysJob::Combine(first, dest) => Report(split::combine(&first, &dest, protected, c)?),
        SysJob::Encode(paths, dir, format) => {
            let mut out = Vec::new();
            for path in paths {
                out.push(codec::encode(&path, &dir, format, protected, c)?.display().to_string());
            }
            Report(format!("Gecodeerd:\n{}", out.join("\n")))
        }
        SysJob::Decode(paths, dir) => {
            let mut out = Vec::new();
            for path in paths {
                out.extend(codec::decode(&path, &dir, protected, c)?.into_iter().map(|p| p.display().to_string()));
            }
            Report(format!("Gedecodeerd:\n{}", out.join("\n")))
        }
        SysJob::CrcCreate { sources, root, destination, algorithm, per_file } => {
            Report(checksums::create(&sources, &root, &destination, algorithm, per_file, protected, c)?)
        }
        SysJob::WriteFile(path, bytes) => {
            write_file(&path, &bytes, protected)?;
            Message(format!("Opgeslagen: {}", path.display()))
        }
        SysJob::Unpack(paths, dir) => {
            let mut report = String::new();
            for archive in paths {
                let destination = dir.join(stem(&archive));
                let work = extract_work(&archive, destination.clone())
                    .ok_or_else(|| error(format!("Geen ondersteund archief: {}", archive.display())))?;
                let output = crate::work::run(work, protected, c)?;
                report.push_str(&format!("{} → {}\n{}\n", archive.display(), destination.display(), output.text));
            }
            Report(report)
        }
        SysJob::PackMove(work, sources) => {
            let output = crate::work::run(*work, protected, c)?;
            let trashed = crate::operations::trash_items(&sources, protected, c)?;
            Report(format!("{}\n{trashed}", output.text))
        }
        SysJob::Admin(cmd) => Report(system::admin(&cmd, c)?),
        SysJob::ShareDir(path, on) => Report(system::share_directory(&path, on, c)?),
        SysJob::RenameVolume(path, name) => Report(system::rename_volume(&path, &name, c)?),
        SysJob::Unmount(path) => Report(system::unmount(&path, c)?),
        SysJob::Eject(path) => Report(system::eject(&path, c)?),
        SysJob::Print(paths) => Message(format!("Afdrukopdracht verstuurd: {}", system::print_files(&paths, c)?.trim())),
        SysJob::PrintText(title, text) => Message(format!("Afdrukopdracht verstuurd: {}", system::print_text(&title, &text, c)?.trim())),
        SysJob::Shell(cmd, dir) => match system::shell(&cmd, &dir, c) {
            Ok(out) => Report(format!("$ {cmd}\n{out}")),
            Err(e) => Report(format!("$ {cmd}\n{e}")),
        },
        SysJob::CrcVerify(path) => Report(checksums::verify_any(&path, c)?),
        SysJob::TestArchives(paths) => {
            let mut report = String::new();
            for archive in paths {
                let temp = tempfile::tempdir()?;
                let result = extract_work(&archive, temp.path().join("test"))
                    .ok_or_else(|| error("Geen ondersteund archief"))
                    .and_then(|work| crate::work::run(work, &[], c));
                report.push_str(&match result {
                    Ok(_) => format!("OK: {}\n", archive.display()),
                    Err(e) => format!("FOUT: {}: {e}\n", archive.display()),
                });
            }
            Report(report)
        }
        SysJob::Lsof(path) => Report(system::lsof(&path, c)?),
        SysJob::SysInfo => Report(system::system_info(c)),
        SysJob::VersionInfo(path) => Report(system::version_info(&path, c)),
        SysJob::VolumeInfo(path) => Report(system::volume_info(&path, c)?),
        SysJob::Share(paths, service) => Message(format!("Delen: {}", system::share(&paths, &service, c)?.trim())),
        SysJob::ClipboardSet(paths) => {
            system::clipboard_set_files(&paths, c)?;
            Message(format!("{} items op het klembord (ook plakbaar in Finder)", paths.len()))
        }
        SysJob::ClipboardRead(purpose) => Paths(purpose, system::clipboard_files(c)?),
        SysJob::ClipboardText(purpose) => Text(purpose, system::clipboard_text(c)?),
        SysJob::ReadText(path, purpose) => {
            let meta = fs::metadata(&path)?;
            if meta.len() > 4 * 1024 * 1024 {
                return Err(error("Bestand groter dan 4 MiB"));
            }
            let bytes = fs::read(&path)?;
            let encoding = crate::encoding::detect(&bytes);
            Text(purpose, crate::encoding::decode(&bytes, encoding))
        }
        SysJob::CompareBinary(a, b) => Report(compare_binary(&a, &b, c)?),
        SysJob::Listing(path, sub) => {
            let title = path.display().to_string();
            Text(Purpose::PrintPreview(title), listing(&path, sub, c)?)
        }
        SysJob::Properties(path) => Text(Purpose::Info(format!("Eigenschappen: {}", path.display())), properties(&path, c)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pack_and_move_keeps_sources_when_packing_fails() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("a.txt");
        fs::write(&source, "a").unwrap();
        let archive = temp.path().join("x.zip");
        fs::write(&archive, "bestaand").unwrap();
        let job = SysJob::PackMove(Box::new(Work::ZipCreate(vec![source.clone()], archive.clone(), None)), vec![source.clone()]);
        assert!(run(job, &[], &Control::default()).is_err());
        assert!(source.exists(), "bron mag niet naar de prullenmand als inpakken mislukt");
        assert_eq!(fs::read(&archive).unwrap(), b"bestaand");
    }

    #[test]
    fn unpack_test_symlink_write_listing_and_binary_compare() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("a.txt"), "hallo").unwrap();
        let c = Control::default();
        let zip = root.join("pak.zip");
        crate::work::run(Work::ZipCreate(vec![root.join("a.txt")], zip.clone(), None), &[], &c).unwrap();
        let SysResult::Report(text) = run(SysJob::TestArchives(vec![zip.clone(), root.join("a.txt")]), &[], &c).unwrap() else { panic!() };
        assert!(text.contains("OK:") && text.contains("FOUT:"), "{text}");
        let out = root.join("uit");
        fs::create_dir(&out).unwrap();
        run(SysJob::Unpack(vec![zip], out.clone()), &[], &c).unwrap();
        assert_eq!(fs::read_to_string(out.join("pak/a.txt")).unwrap(), "hallo");
        run(SysJob::Symlink(root.join("a.txt"), root.join("link")), &[], &c).unwrap();
        assert!(fs::symlink_metadata(root.join("link")).unwrap().file_type().is_symlink());
        assert!(run(SysJob::Symlink(root.join("a.txt"), root.join("link")), &[], &c).is_err());
        run(SysJob::WriteFile(root.join("w.txt"), b"1".to_vec()), &[], &c).unwrap();
        run(SysJob::WriteFile(root.join("w.txt"), b"2".to_vec()), &[], &c).unwrap();
        assert_eq!(fs::read(root.join("w.txt")).unwrap(), b"2");
        assert!(run(SysJob::WriteFile(root.join("w.txt"), b"3".to_vec()), &[root.clone()], &c).is_err());
        let SysResult::Text(_, list) = run(SysJob::Listing(root.clone(), true), &[], &c).unwrap() else { panic!() };
        assert!(list.contains("a.txt") && list.contains("pak"));
        fs::write(root.join("b.txt"), "hallO").unwrap();
        let SysResult::Report(diff) = run(SysJob::CompareBinary(root.join("a.txt"), root.join("b.txt")), &[], &c).unwrap() else { panic!() };
        assert!(diff.contains("0x0000000004"), "{diff}");
        let SysResult::Text(_, props) = run(SysJob::Properties(root.join("a.txt")), &[], &c).unwrap() else { panic!() };
        assert!(props.contains("SHA-256"));
        assert_eq!(stem(Path::new("/x/a.tar.gz")), "a");
    }
}
