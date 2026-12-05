use crate::{
    archive, files,
    operations::{Control, error, file_version},
    tools,
};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub enum Edit {
    Rename(PathBuf, String),
    Omit(Vec<PathBuf>),
    Convert,
    Import {
        locals: Vec<PathBuf>,
        directory: PathBuf,
        replace: bool,
    },
}
impl Edit {
    pub fn summary(&self) -> String {
        match self {
            Self::Import {
                locals,
                directory,
                replace,
            } => format!(
                "{} lokale bestanden/mappen recursief toevoegen in /{} van NIEUWE archiefkopie. Gelijke mappen samenvoegen; bestaande bestanden {}. Bronnen behouden.\n{}",
                locals.len(),
                directory.display(),
                if *replace { "VERVANGEN" } else { "weigeren" },
                locals
                    .iter()
                    .take(10)
                    .map(|p| crate::clipped(&p.display().to_string(), 180))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Self::Convert => "Het hele archief als nieuwe kopie/hercodering bewaren".into(),
            Self::Rename(path, name) => {
                format!("Hernoemen in nieuw archief: {} → {name}", path.display())
            }
            Self::Omit(paths) => format!(
                "Nieuw archief zonder {} geselecteerde paden/subbomen:\n{}",
                paths.len(),
                paths
                    .iter()
                    .take(10)
                    .map(|p| crate::clipped(&p.display().to_string(), 180))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        }
    }
}

pub fn create_edited(
    source: &archive::Source,
    edit: &Edit,
    destination: &Path,
    password: Option<&tools::ZipPassword>,
    protected: &[PathBuf],
    control: &Control,
) -> io::Result<String> {
    create_edited_checked(
        source,
        edit,
        destination,
        password,
        protected,
        control,
        &|| Ok(()),
    )
}

pub(crate) fn create_edited_checked(
    source: &archive::Source,
    edit: &Edit,
    destination: &Path,
    password: Option<&tools::ZipPassword>,
    protected: &[PathBuf],
    control: &Control,
    before_publish: &dyn Fn() -> io::Result<()>,
) -> io::Result<String> {
    control.check()?;
    if !archive::supported(&source.path) || !archive::writable_format(destination) {
        return Err(error(
            "Kies ZIP/TAR/TAR.GZ/TGZ/7z als bron en nieuwe bestemming",
        ));
    }
    let target_tar = crate::tar_archive::supported(destination);
    let target_seven = crate::seven_archive::supported(destination);
    if (target_tar || target_seven) && password.is_some() {
        return Err(error(
            "TAR/7z-uitvoer ondersteunt hier geen wachtwoorden; kies ZIP voor versleutelde uitvoer",
        ));
    }
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error(
            "Bewerkt archief vereist een nieuwe naam; geen overschrijven",
        ));
    }
    let browser = archive::Browser::load(&source.path, control)?;
    if browser.source.version != source.version {
        return Err(error("Archief gewijzigd; opnieuw openen"));
    }
    if (browser.encrypted() || source.encrypted_snapshot) && password.is_none() {
        return Err(error(
            "Versleutelde bron vereist een wachtwoord voor de nieuwe ZIP; geen stille ontsleuteling",
        ));
    }
    if password.is_some_and(|p| p.text().chars().count() < 12) {
        return Err(error(
            "Gebruik minimaal 12 tekens voor de nieuwe ZIP-sleutel",
        ));
    }
    let entries = browser.entries();
    let known: BTreeSet<_> = entries.iter().map(|e| e.path.as_path()).collect();
    let chosen: BTreeSet<_> = match edit {
        Edit::Rename(path, _) => std::iter::once(path.as_path()).collect(),
        Edit::Omit(paths) => paths.iter().map(PathBuf::as_path).collect(),
        Edit::Convert | Edit::Import { .. } => BTreeSet::new(),
    };
    if (!matches!(edit, Edit::Convert | Edit::Import { .. }) && chosen.is_empty())
        || chosen.len() > 100_000
        || chosen.iter().any(|p| !known.contains(*p))
    {
        return Err(error("Selectie ontbreekt in het bevestigde archief"));
    }
    let import_request = match edit {
        Edit::Import {
            locals,
            directory,
            replace,
        } => Some((locals.as_slice(), directory, *replace)),
        _ => None,
    };
    let mut imported = Vec::new();
    if let Some((locals, directory, replace)) = import_request {
        if !directory.as_os_str().is_empty()
            && !entries.iter().any(|e| e.directory && e.path == *directory)
        {
            return Err(error("Doelmap ontbreekt in het archief"));
        }
        let parent = destination
            .parent()
            .ok_or_else(|| error("Geen doelmap"))?
            .canonicalize()?;
        for local in locals {
            if fs::symlink_metadata(local)?.is_dir() && parent.starts_with(local.canonicalize()?) {
                return Err(error(
                    "Uitvoer/staging mag niet binnen een toe te voegen bronmap liggen",
                ));
            }
        }
        imported = import_inventory(locals, directory, control)?;
        let mut nodes: std::collections::BTreeMap<_, _> = entries
            .iter()
            .map(|e| {
                (
                    e.path.to_string_lossy().to_lowercase(),
                    (e.path.clone(), e.directory, e.size),
                )
            })
            .collect();
        let mut bytes: u64 = entries
            .iter()
            .filter(|e| !e.directory)
            .try_fold(0u64, |sum, e| {
                sum.checked_add(e.size)
                    .ok_or_else(|| error("Archiefinhoud te groot"))
            })?;
        for node in &imported {
            let key = node.target.to_string_lossy().to_lowercase();
            if let Some((old, directory, size)) = nodes.get(&key) {
                if *old != node.target
                    || *directory != node.directory
                    || (!node.directory && !replace)
                {
                    return Err(error(
                        "Naam-/typeconflict; bestanden vervangen vereist toestemming",
                    ));
                }
                if !node.directory {
                    bytes = bytes.saturating_sub(*size);
                }
            }
            bytes = bytes.saturating_add(node.size);
            nodes.insert(key, (node.target.clone(), node.directory, node.size));
        }
        if nodes.len() > 100_000
            || nodes.keys().map(String::len).sum::<usize>() > 8 * 1024 * 1024
            || bytes > 4 * 1024 * 1024 * 1024
        {
            return Err(error(
                "Resultaat overschrijdt archiefgrenzen: 100.000 knopen, 8 MiB namen, 4 GiB inhoud",
            ));
        }
    }
    let renamed = if let Edit::Rename(path, name) = edit {
        if name.len() > 4096 || name.contains(['\\', ':']) || name.chars().any(char::is_control) {
            return Err(error("Onveilige nieuwe archiefnaam"));
        }
        Some((path, files::rename_target(path, name)?))
    } else {
        None
    };
    let mut names = BTreeSet::new();
    let mut name_bytes = 0usize;
    for entry in &entries {
        control.check()?;
        if matches!(edit, Edit::Omit(_)) && entry.path.ancestors().any(|p| chosen.contains(p)) {
            continue;
        }
        let name = if let Some((old, new)) = &renamed {
            if let Ok(relative) = entry.path.strip_prefix(old) {
                new.join(relative)
            } else {
                entry.path.clone()
            }
        } else {
            entry.path.clone()
        };
        let key = name.to_string_lossy().to_lowercase();
        name_bytes = name_bytes.saturating_add(key.len());
        if key.len() > 4096 || name_bytes > 8 * 1024 * 1024 || !names.insert(key) {
            return Err(error(
                "Bewerking veroorzaakt conflicterende of te lange archiefnamen",
            ));
        }
    }
    if names.is_empty() && import_request.is_none() && password.is_some() {
        return Err(error(
            "Een lege ZIP kan geen versleutelde bestandsinhoud bevatten",
        ));
    }
    // ponytail: reuse bounded readers/writers; private plaintext staging, never edit in place.
    let parent = destination
        .parent()
        .ok_or_else(|| error("Geen doelmap"))?
        .canonicalize()?;
    use std::os::unix::fs::PermissionsExt;
    let stage = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    let unpacked = stage.path().join("unpacked");
    let roots = browser.root_paths();
    control.status("Archiefbewerking: alle broninhoud controleren en tijdelijk uitpakken");
    if roots.is_empty() {
        fs::create_dir(&unpacked)?;
    } else if crate::rar_archive::supported(&source.path) {
        crate::rar_archive::extract_selected(
            source,
            &roots,
            &unpacked,
            &[],
            control,
            512 * 1024 * 1024,
        )?;
    } else if crate::seven_archive::supported(&source.path) {
        crate::seven_archive::extract_selected(
            source,
            &roots,
            &unpacked,
            &[],
            control,
            512 * 1024 * 1024,
        )?;
    } else if crate::tar_archive::supported(&source.path) {
        crate::tar_archive::extract_selected(
            source,
            &roots,
            &unpacked,
            &[],
            control,
            512 * 1024 * 1024,
        )?;
    } else {
        tools::zip_extract_selected(
            &source.path,
            &unpacked,
            &[],
            control,
            Some((&roots, source.version)),
            source.password.as_ref(),
        )?;
    }
    // Different Unicode spellings can alias on macOS even when the ZIP names differ.
    let mut identities = BTreeSet::new();
    for entry in &entries {
        use std::os::unix::fs::MetadataExt;
        control.check()?;
        let metadata = fs::symlink_metadata(unpacked.join(&entry.path))?;
        if metadata.is_dir() != entry.directory
            || (!entry.directory && (!metadata.is_file() || metadata.len() != entry.size))
            || !identities.insert((metadata.dev(), metadata.ino()))
        {
            return Err(error(
                "Archiefnamen vallen samen op dit bestandssysteem of uitgepakte inhoud wijkt af",
            ));
        }
    }
    match edit {
        Edit::Import { .. } => {
            // Remove only approved old files in the private copy first, keeping staging bounded.
            for node in imported.iter().filter(|n| !n.directory) {
                if known.contains(node.target.as_path()) {
                    fs::remove_file(unpacked.join(&node.target))?;
                }
            }
            for node in &imported {
                control.check()?;
                if file_version(&fs::symlink_metadata(&node.local)?) != node.version {
                    return Err(error("Importbron gewijzigd na inventarisatie"));
                }
                let path = unpacked.join(&node.target);
                if node.directory {
                    if !known.contains(node.target.as_path()) {
                        fs::create_dir(&path)?;
                    }
                } else {
                    let snapshot = stage.path().join("import");
                    let (version, size) = snapshot_file(&node.local, &snapshot, control)?;
                    if version != node.version || size != node.size {
                        return Err(error("Importbron gewijzigd tijdens snapshot"));
                    }
                    files::move_file(&snapshot, &path, &[])?;
                }
            }
        }
        Edit::Convert => {}
        Edit::Rename(_, _) => {
            let (old, new) = renamed.as_ref().unwrap();
            let middle = stage.path().join("rename-item");
            files::move_file(&unpacked.join(old), &middle, &[])?;
            files::move_file(&middle, &unpacked.join(new), &[])?;
        }
        Edit::Omit(_) => {
            for path in &chosen {
                control.check()?;
                if path
                    .ancestors()
                    .skip(1)
                    .any(|parent| chosen.contains(parent))
                {
                    continue;
                }
                let path = unpacked.join(path);
                let metadata = fs::symlink_metadata(&path)?;
                if metadata.is_dir() {
                    fs::remove_dir_all(path)?;
                } else {
                    fs::remove_file(path)?;
                }
            }
        }
    }
    let roots: Vec<_> = fs::read_dir(&unpacked)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<_>>()?;
    let candidate = stage.path().join(
        destination
            .file_name()
            .ok_or_else(|| error("Geen archiefnaam"))?,
    );
    control.status("Archiefbewerking: nieuwe kopie opbouwen");
    if target_seven {
        crate::seven_archive::create(&roots, &candidate, &[], control)?;
    } else if roots.is_empty() {
        let mut temp = tempfile::NamedTempFile::new_in(stage.path())?;
        if target_tar {
            if candidate
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".tar")
            {
                crate::tar_archive::write_sources(&[], temp.as_file_mut(), control)?;
            } else {
                let mut gzip = flate2::write::GzEncoder::new(
                    temp.as_file_mut(),
                    flate2::Compression::default(),
                );
                crate::tar_archive::write_sources(&[], &mut gzip, control)?;
                gzip.finish()?;
            }
        } else {
            temp = zip::ZipWriter::new(temp)
                .finish()
                .map_err(io::Error::other)?;
        }
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&candidate).map_err(|e| e.error)?;
    } else if target_tar {
        crate::tar_archive::create(&roots, &candidate, &[], control)?;
    } else {
        tools::zip_create(&roots, &candidate, &[], control, password)?;
    }
    if file_version(&fs::symlink_metadata(&source.path)?) != source.version {
        return Err(error(
            "Bron gewijzigd tijdens archiefbewerking; resultaat niet gepubliceerd",
        ));
    }
    if let Some((locals, directory, _)) = import_request
        && import_inventory(locals, directory, control)? != imported
    {
        return Err(error("Importboom gewijzigd; resultaat niet gepubliceerd"));
    }
    before_publish()?;
    control.check()?;
    files::move_file(&candidate, destination, protected)?;
    control.record(format!(
        "Nieuw bewerkt archief gepubliceerd: {}",
        destination.display()
    ));
    Ok(format!(
        "Bewerkt archief: {}. Bron behouden: {}. Geen behoud van oorspronkelijke compressie, opmerkingen, rechten of extra metadata.",
        destination.display(),
        source.display_path.display()
    ))
}

#[derive(PartialEq, Eq)]
struct ImportNode {
    local: PathBuf,
    target: PathBuf,
    directory: bool,
    size: u64,
    version: crate::operations::FileVersion,
}

fn import_inventory(
    locals: &[PathBuf],
    directory: &Path,
    c: &Control,
) -> io::Result<Vec<ImportNode>> {
    if locals.is_empty() || locals.len() > 10_000 {
        return Err(error("Selecteer 1–10.000 bronnen"));
    }
    let mut nodes = Vec::new();
    let mut names = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut bytes = 0u64;
    let mut name_bytes = 0usize;
    for root in locals {
        c.check()?;
        let meta = fs::symlink_metadata(root)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(error(
                "Links en speciale importbronnen zijn niet toegestaan",
            ));
        }
        let root_name = root.file_name().ok_or_else(|| error("Geen bronnaam"))?;
        let canonical = root.canonicalize()?;
        for local in crate::operations::walk(&canonical, c)? {
            c.check()?;
            let target: PathBuf = directory
                .join(root_name)
                .join(local.strip_prefix(&canonical).unwrap())
                .components()
                .collect();
            let text = target
                .to_str()
                .ok_or_else(|| error("Archiefnamen moeten UTF-8 zijn"))?;
            if text.len() > 4096
                || target.components().count() > 64
                || text.contains(['\\', ':'])
                || text.chars().any(char::is_control)
            {
                return Err(error("Onveilige of te lange archiefnaam"));
            }
            let key = text.to_lowercase();
            name_bytes += key.len();
            if !names.insert(key) || !sources.insert(local.clone()) {
                return Err(error("Dubbele namen of overlappende importbronnen"));
            }
            let meta = fs::symlink_metadata(&local)?;
            if !meta.is_file() && !meta.is_dir() {
                return Err(error("Link/speciaal lid in importboom"));
            }
            let size = if meta.is_dir() { 0 } else { meta.len() };
            bytes = bytes.saturating_add(size);
            if nodes.len() >= 10_000
                || name_bytes > 8 * 1024 * 1024
                || size > 512 * 1024 * 1024
                || bytes > 4 * 1024 * 1024 * 1024
            {
                return Err(error(
                    "Importlimiet: 10.000 items, 8 MiB namen, 512 MiB/bestand, 4 GiB inhoud",
                ));
            }
            nodes.push(ImportNode {
                local,
                target,
                directory: meta.is_dir(),
                size,
                version: file_version(&meta),
            });
        }
    }
    nodes.sort_by(|a, b| a.target.cmp(&b.target));
    Ok(nodes)
}

// ponytail: one bounded data-only snapshot; no metadata/resource-fork copying into archives.
fn snapshot_file(
    source: &Path,
    destination: &Path,
    c: &Control,
) -> io::Result<(crate::operations::FileVersion, u64)> {
    use std::{
        io::{Read, Write},
        os::unix::fs::OpenOptionsExt,
    };
    let mut input = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let metadata = input.metadata()?;
    if !metadata.is_file() || metadata.len() > 512 * 1024 * 1024 {
        return Err(error(
            "Kies één gewoon bestand van maximaal 512 MiB; geen mappen of links",
        ));
    }
    let version = file_version(&metadata);
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)?;
    let mut remaining = metadata.len();
    let mut buffer = vec![0; 256 * 1024];
    while remaining > 0 {
        c.check()?;
        let length = buffer.len().min(remaining as usize);
        let n = input.read(&mut buffer[..length])?;
        if n == 0 {
            return Err(error("Lokaal bestand ingekort"));
        }
        output.write_all(&buffer[..n])?;
        remaining -= n as u64;
        c.bytes
            .fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
    }
    if file_version(&input.metadata()?) != version
        || file_version(&fs::symlink_metadata(source)?) != version
    {
        return Err(error("Lokaal bestand gewijzigd tijdens snapshot"));
    }
    output.sync_all()?;
    Ok((version, metadata.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn fixture(path: &Path) -> io::Result<()> {
        let mut zip = zip::ZipWriter::new(fs::File::create(path)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for name in ["folder/a.txt", "folder/child/é.txt", "root.txt", "keep.txt"] {
            zip.start_file(name, options)?;
            zip.write_all(name.as_bytes())?;
        }
        zip.add_directory("folder/empty/", options.unix_permissions(0o755))?;
        zip.finish()?;
        Ok(())
    }

    #[test]
    fn recursive_multi_import_merges_and_revalidates_bounded_trees() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let original_path = temp.path().join("original.zip");
        fixture(&original_path)?;
        let original = fs::read(&original_path)?;
        let source = archive::Browser::load(&original_path, &c)?.source;
        let input = temp.path().join("input");
        fs::create_dir(&input)?;
        let folder = input.join("folder");
        fs::create_dir_all(folder.join("new/empty"))?;
        fs::write(folder.join("new/é.txt"), "unicode")?;
        fs::write(folder.join("a.txt"), "replacement")?;
        let extra = input.join("extra.bin");
        fs::write(&extra, [0, 255, 17])?;
        let locals = vec![folder.clone(), extra.clone()];
        let baseline = import_inventory(&locals, Path::new(""), &c)?;
        let refused = temp.path().join("refused.zip");
        assert!(
            create_edited(
                &source,
                &Edit::Import {
                    locals: locals.clone(),
                    directory: PathBuf::new(),
                    replace: false
                },
                &refused,
                None,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!refused.exists());
        for suffix in ["zip", "tar", "tar.gz", "tgz"] {
            let output = temp.path().join(format!("merged.{suffix}"));
            create_edited(
                &source,
                &Edit::Import {
                    locals: locals.clone(),
                    directory: PathBuf::new(),
                    replace: true,
                },
                &output,
                None,
                &[],
                &c,
            )?;
            let data = temp.path().join(format!("data-{suffix}"));
            if suffix == "zip" {
                tools::zip_extract(&output, &data, &[], &c)?;
            } else {
                crate::tar_archive::process(&output, Some(&data), &[], &c)?;
            }
            assert_eq!(fs::read(data.join("folder/a.txt"))?, b"replacement");
            assert_eq!(fs::read(data.join("folder/new/é.txt"))?, b"unicode");
            assert!(data.join("folder/new/empty").is_dir());
            assert_eq!(
                fs::read(data.join("folder/child/é.txt"))?,
                "folder/child/é.txt".as_bytes()
            );
            assert_eq!(fs::read(data.join("extra.bin"))?, [0, 255, 17]);
        }
        assert!(baseline == import_inventory(&locals, Path::new(""), &c)?);
        fs::write(folder.join("late"), "changed")?;
        assert!(baseline != import_inventory(&locals, Path::new(""), &c)?);
        fs::remove_file(folder.join("late"))?;
        let nested = folder.join("a.txt");
        assert!(import_inventory(&[folder.clone(), nested], Path::new(""), &c).is_err());
        assert!(import_inventory(&[], Path::new(""), &c).is_err());
        assert!(import_inventory(&vec![extra.clone(); 10_001], Path::new(""), &c).is_err());
        let sparse = temp.path().join("sparse");
        fs::create_dir(&sparse)?;
        for i in 0..9 {
            fs::File::create(sparse.join(format!("{i}")))?.set_len(512 * 1024 * 1024)?;
        }
        assert!(import_inventory(&[sparse], Path::new(""), &c).is_err());
        let alias_root = temp.path().join("alias");
        fs::create_dir(&alias_root)?;
        let alias = alias_root.join("extra.bin");
        fs::write(&alias, [])?;
        assert!(import_inventory(&[extra.clone(), alias], Path::new(""), &c).is_err());
        let link = folder.join("link");
        std::os::unix::fs::symlink(&extra, &link)?;
        assert!(import_inventory(&locals, Path::new(""), &c).is_err());
        fs::remove_file(link)?;
        let deep: PathBuf = (0..64).map(|_| "level").collect();
        assert!(import_inventory(&locals, &deep, &c).is_err());
        let oversized = folder.join("oversized");
        fs::File::create(&oversized)?.set_len(512 * 1024 * 1024 + 1)?;
        assert!(import_inventory(&locals, Path::new(""), &c).is_err());
        fs::remove_file(oversized)?;
        // Refuse staging inside an imported tree, before creating the staging directory.
        let self_output = folder.join("self.zip");
        assert!(
            create_edited(
                &source,
                &Edit::Import {
                    locals: locals.clone(),
                    directory: PathBuf::new(),
                    replace: true
                },
                &self_output,
                None,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!self_output.exists());
        assert_eq!(fs::read(&original_path)?, original);
        assert_eq!(fs::read(&extra)?, [0, 255, 17]);
        assert!(
            !fs::read_dir(temp.path())?.any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tmp"))
        );
        Ok(())
    }

    #[test]
    fn import_into_empty_and_encrypted_zip_checks_keys() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let path = temp.path().join("empty.zip");
        zip::ZipWriter::new(fs::File::create(&path)?).finish()?;
        let source = archive::Browser::load(&path, &c)?.source;
        let local = temp.path().join("empty.txt");
        fs::write(&local, [])?;
        let edit = Edit::Import {
            locals: vec![local],
            directory: PathBuf::new(),
            replace: true,
        };
        let key = tools::ZipPassword::new("import output secret")?;
        let target = temp.path().join("encrypted.zip");
        create_edited(&source, &edit, &target, Some(&key), &[], &c)?;
        let mut browser = archive::Browser::load(&target, &c)?;
        assert!(browser.encrypted());
        browser.source.password = Some(key.clone());
        let copy = temp.path().join("encrypted-copy.zip");
        assert!(create_edited(&browser.source, &edit, &copy, None, &[], &c).is_err());
        create_edited(&browser.source, &edit, &copy, Some(&key), &[], &c)?;
        let out = temp.path().join("plain");
        tools::zip_extract_selected(&copy, &out, &[], &c, None, Some(&key))?;
        assert_eq!(fs::metadata(out.join("empty.txt"))?.len(), 0);
        browser.source.password = Some(tools::ZipPassword::new("incorrect source key")?);
        let failed = temp.path().join("wrong.zip");
        assert!(create_edited(&browser.source, &edit, &failed, Some(&key), &[], &c).is_err());
        assert!(!failed.exists());
        Ok(())
    }

    #[test]
    fn import_file_add_replace_preservation_and_bounds() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let source_path = temp.path().join("source.zip");
        fixture(&source_path)?;
        let source = archive::Browser::load(&source_path, &c)?.source;
        let original = fs::read(&source_path)?;
        let local = temp.path().join("a.txt");
        fs::write(&local, b"new contents")?;
        for suffix in ["zip", "tar", "tar.gz", "tgz"] {
            for replace in [false, true] {
                let directory: PathBuf = if replace {
                    "folder".into()
                } else {
                    PathBuf::new()
                };
                let edit = Edit::Import {
                    locals: vec![local.clone()],
                    directory: directory.clone(),
                    replace,
                };
                let output = temp.path().join(format!("added-{replace}.{suffix}"));
                create_edited(&source, &edit, &output, None, &[], &c)?;
                let browser = archive::Browser::load(&output, &c)?;
                let roots = browser.root_paths();
                assert_eq!(roots.iter().collect::<BTreeSet<_>>().len(), roots.len());
                let data = temp.path().join(format!("data-{replace}-{suffix}"));
                if suffix == "zip" {
                    tools::zip_extract(&output, &data, &[], &c)?;
                } else {
                    crate::tar_archive::process(&output, Some(&data), &[], &c)?;
                }
                assert_eq!(
                    fs::read(data.join(&directory).join("a.txt"))?,
                    b"new contents"
                );
                assert_eq!(fs::read(data.join("keep.txt"))?, b"keep.txt");
                // A TAR source can also receive a file; exercise a second import into this result.
                let fresh = temp.path().join("fresh");
                fs::write(&fresh, b"second")?;
                let second = temp.path().join(format!("second-{replace}.{suffix}"));
                create_edited(
                    &browser.source,
                    &Edit::Import {
                        locals: vec![fresh],
                        directory: "folder".into(),
                        replace: false,
                    },
                    &second,
                    None,
                    &[],
                    &c,
                )?;
                assert!(
                    archive::Browser::load(&second, &c)?
                        .entries()
                        .iter()
                        .any(|e| e.path == Path::new("folder/fresh"))
                );
            }
        }
        let output = temp.path().join("refused.zip");
        for (directory, replace) in [("folder", false), ("missing", true), ("../escape", true)] {
            assert!(
                create_edited(
                    &source,
                    &Edit::Import {
                        locals: vec![local.clone()],
                        directory: directory.into(),
                        replace
                    },
                    &output,
                    None,
                    &[],
                    &c
                )
                .is_err()
            );
            assert!(!output.exists());
        }
        let aliases = temp.path().join("aliases");
        fs::create_dir(&aliases)?;
        let alias = aliases.join("A.txt");
        fs::write(&alias, b"case alias")?;
        assert!(
            create_edited(
                &source,
                &Edit::Import {
                    locals: vec![alias],
                    directory: "folder".into(),
                    replace: true
                },
                &output,
                None,
                &[],
                &c
            )
            .is_err()
        );
        let folder = temp.path().join("root.txt");
        fs::create_dir(&folder)?;
        let symlink = temp.path().join("link");
        std::os::unix::fs::symlink(&local, &symlink)?;
        let big = temp.path().join("oversized");
        fs::File::create(&big)?.set_len(512 * 1024 * 1024 + 1)?;
        for path in [folder, symlink, big] {
            assert!(
                create_edited(
                    &source,
                    &Edit::Import {
                        locals: vec![path],
                        directory: PathBuf::new(),
                        replace: false
                    },
                    &output,
                    None,
                    &[],
                    &c
                )
                .is_err()
            );
            assert!(!output.exists());
        }
        let edit = Edit::Import {
            locals: vec![local.clone()],
            directory: PathBuf::new(),
            replace: false,
        };
        assert!(
            create_edited(
                &source,
                &edit,
                &output,
                None,
                &[temp.path().canonicalize()?],
                &c
            )
            .is_err()
        );
        let cancelled = Control::default();
        cancelled
            .cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(create_edited(&source, &edit, &output, None, &[], &cancelled).is_err());
        assert!(!output.exists());
        assert_eq!(fs::read(&source_path)?, original);
        assert_eq!(fs::read(&local)?, b"new contents");
        assert!(
            !fs::read_dir(temp.path())?.any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tmp"))
        );
        Ok(())
    }

    #[test]
    fn all_formats_edit_convert_and_make_empty_archives() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let folder = temp.path().join("folder");
        fs::create_dir_all(folder.join("child"))?;
        fs::create_dir(folder.join("empty"))?;
        fs::write(folder.join("a.txt"), "folder/a.txt")?;
        fs::write(folder.join("child/é.txt"), "folder/child/é.txt")?;
        let root = temp.path().join("root.txt");
        fs::write(&root, "root.txt")?;
        let keep = temp.path().join("keep.txt");
        fs::write(&keep, "keep.txt")?;
        for from in ["zip", "tar", "tar.gz", "tgz"] {
            let source_path = temp.path().join(format!("source.{from}"));
            if from == "zip" {
                fixture(&source_path)?;
            } else {
                crate::tar_archive::create(
                    &[folder.clone(), root.clone(), keep.clone()],
                    &source_path,
                    &[],
                    &c,
                )?;
            }
            let original = fs::read(&source_path)?;
            let browser = archive::Browser::load(&source_path, &c)?;
            for to in ["zip", "tar", "tar.gz", "tgz"] {
                for (label, edit) in [
                    ("rename", Edit::Rename("folder".into(), "renamed".into())),
                    ("convert", Edit::Convert),
                    (
                        "omit",
                        Edit::Omit(vec!["folder".into(), "folder/a.txt".into()]),
                    ),
                    ("empty", Edit::Omit(browser.root_paths())),
                ] {
                    let target = temp.path().join(format!("{from}-{label}.{to}"));
                    create_edited(&browser.source, &edit, &target, None, &[], &c)?;
                    let output = archive::Browser::load(&target, &c)?;
                    let unpacked = temp.path().join(format!("{from}-{label}-{to}-data"));
                    if to == "zip" {
                        tools::zip_extract(&target, &unpacked, &[], &c)?;
                    } else {
                        crate::tar_archive::process(&target, Some(&unpacked), &[], &c)?;
                        let native = std::process::Command::new("/usr/bin/tar")
                            .arg("-tf")
                            .arg(&target)
                            .output()?;
                        assert!(
                            native.status.success(),
                            "native TAR reader: {}",
                            String::from_utf8_lossy(&native.stderr)
                        );
                    }
                    if label == "empty" {
                        assert!(output.entries().is_empty());
                        assert_eq!(fs::read_dir(&unpacked)?.count(), 0);
                        let empty_copy = temp.path().join(format!("{from}-{to}-empty-copy.tar.gz"));
                        create_edited(&output.source, &Edit::Convert, &empty_copy, None, &[], &c)?;
                        assert!(
                            archive::Browser::load(&empty_copy, &c)?
                                .entries()
                                .is_empty()
                        );
                    } else {
                        assert_eq!(fs::read_to_string(unpacked.join("root.txt"))?, "root.txt");
                        let directory = if label == "rename" {
                            "renamed"
                        } else {
                            "folder"
                        };
                        if label == "omit" {
                            assert!(!unpacked.join(directory).exists());
                        } else {
                            assert_eq!(
                                fs::read_to_string(unpacked.join(directory).join("child/é.txt"))?,
                                "folder/child/é.txt"
                            );
                            assert!(unpacked.join(directory).join("empty").is_dir());
                        }
                    }
                    let before = fs::read(&target)?;
                    assert!(
                        create_edited(&browser.source, &Edit::Convert, &target, None, &[], &c)
                            .is_err()
                    );
                    assert_eq!(fs::read(&target)?, before);
                }
                assert_eq!(fs::read(&source_path)?, original);
            }
        }
        Ok(())
    }

    #[test]
    fn tar_conversion_rejects_bad_crc_and_passwords_and_handles_hidden_empty_name() -> io::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let file = temp.path().join("payload");
        fs::write(&file, "fixture")?;
        let path = temp.path().join("source.tgz");
        crate::tar_archive::create(&[file], &path, &[], &c)?;
        let source = archive::Browser::load(&path, &c)?.source;
        let target = temp.path().join("no-password.tar");
        let key = tools::ZipPassword::new("output fixture password")?;
        assert!(create_edited(&source, &Edit::Convert, &target, Some(&key), &[], &c).is_err());
        assert!(!target.exists());
        let encrypted = temp.path().join("converted.zip");
        create_edited(&source, &Edit::Convert, &encrypted, Some(&key), &[], &c)?;
        assert!(archive::Browser::load(&encrypted, &c)?.encrypted());
        let hidden = temp.path().join(".tar");
        create_edited(
            &source,
            &Edit::Omit(vec!["payload".into()]),
            &hidden,
            None,
            &[],
            &c,
        )?;
        assert!(archive::Browser::load(&hidden, &c)?.entries().is_empty());
        let mut bytes = fs::read(&path)?;
        let crc = bytes.len() - 8;
        bytes[crc] ^= 1;
        fs::write(&path, bytes)?;
        let mut stale = source;
        stale.version = file_version(&fs::metadata(&path)?);
        assert!(create_edited(&stale, &Edit::Convert, &target, None, &[], &c).is_err());
        assert!(!target.exists());
        Ok(())
    }

    #[test]
    fn rename_omit_empty_and_noclobber_preserve_source() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("source.zip");
        fixture(&path)?;
        let original = fs::read(&path)?;
        let c = Control::default();
        let browser = archive::Browser::load(&path, &c)?;
        let renamed = temp.path().join("renamed.zip");
        create_edited(
            &browser.source,
            &Edit::Rename("folder".into(), "renamed".into()),
            &renamed,
            None,
            &[],
            &c,
        )?;
        let out = temp.path().join("out");
        tools::zip_extract(&renamed, &out, &[], &c)?;
        assert_eq!(
            fs::read_to_string(out.join("renamed/child/é.txt"))?,
            "folder/child/é.txt"
        );
        assert!(out.join("renamed/empty").is_dir());
        assert!(!out.join("folder").exists());
        let case = temp.path().join("case.zip");
        create_edited(
            &browser.source,
            &Edit::Rename("root.txt".into(), "ROOT.txt".into()),
            &case,
            None,
            &[],
            &c,
        )?;
        assert!(tools::zip_list(&case, &c)?.contains("ROOT.txt"));
        let omitted = temp.path().join("omitted.zip");
        create_edited(
            &browser.source,
            &Edit::Omit(vec!["folder".into(), "folder/a.txt".into()]),
            &omitted,
            None,
            &[],
            &c,
        )?;
        let mut reader = zip::ZipArchive::new(fs::File::open(&omitted)?)?;
        assert_eq!(reader.len(), 2);
        let mut text = String::new();
        reader.by_name("keep.txt")?.read_to_string(&mut text)?;
        assert_eq!(text, "keep.txt");
        let empty = temp.path().join("empty.zip");
        create_edited(
            &browser.source,
            &Edit::Omit(browser.root_paths()),
            &empty,
            None,
            &[],
            &c,
        )?;
        assert!(zip::ZipArchive::new(fs::File::open(empty)?)?.is_empty());
        let rejected = temp.path().join("rejected.zip");
        let count = fs::read_dir(temp.path())?.count();
        for edit in [
            Edit::Rename("root.txt".into(), "keep.txt".into()),
            Edit::Rename("folder".into(), "../escape".into()),
            Edit::Rename("folder".into(), "bad\\name".into()),
            Edit::Rename("missing".into(), "other".into()),
            Edit::Omit(vec!["../escape".into()]),
            Edit::Omit(vec![]),
        ] {
            assert!(create_edited(&browser.source, &edit, &rejected, None, &[], &c).is_err());
            assert!(!rejected.exists());
            assert_eq!(fs::read_dir(temp.path())?.count(), count);
        }
        let edit = Edit::Rename("root.txt".into(), "new.txt".into());
        assert!(create_edited(&browser.source, &edit, &path, None, &[], &c).is_err());
        assert!(
            create_edited(
                &browser.source,
                &edit,
                &rejected,
                None,
                &[temp.path().canonicalize()?],
                &c
            )
            .is_err()
        );
        std::os::unix::fs::symlink(temp.path().join("missing-target"), &rejected)?;
        assert!(create_edited(&browser.source, &edit, &rejected, None, &[], &c).is_err());
        fs::remove_file(&rejected)?;
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(create_edited(&browser.source, &edit, &rejected, None, &[], &c).is_err());
        c.cancelled
            .store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(fs::read(&path)?, original);
        fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"changed")?;
        assert!(create_edited(&browser.source, &edit, &rejected, None, &[], &c).is_err());
        assert!(!rejected.exists());
        Ok(())
    }

    #[test]
    fn encrypted_edits_require_keys_and_never_downgrade_nested_snapshots() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("secret.txt");
        fs::write(&file, "private fixture")?;
        let source = temp.path().join("encrypted.zip");
        let c = Control::default();
        let key = tools::ZipPassword::new("source fixture password")?;
        let output_key = tools::ZipPassword::new("different output password")?;
        tools::zip_create(std::slice::from_ref(&file), &source, &[], &c, Some(&key))?;
        let original = fs::read(&source)?;
        let mut browser = archive::Browser::load(&source, &c)?;
        browser.source.password = Some(key.clone());
        let edit = Edit::Rename("secret.txt".into(), "new.txt".into());
        let output = temp.path().join("edited.zip");
        assert!(create_edited(&browser.source, &edit, &output, None, &[], &c).is_err());
        assert!(
            create_edited(
                &browser.source,
                &edit,
                &output,
                Some(&tools::ZipPassword::new("short")?),
                &[],
                &c
            )
            .is_err()
        );
        browser.source.password = Some(tools::ZipPassword::new("wrong source password")?);
        let count = fs::read_dir(temp.path())?.count();
        assert!(
            create_edited(&browser.source, &edit, &output, Some(&output_key), &[], &c).is_err()
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), count);
        browser.source.password = Some(key.clone());
        for suffix in ["tar", "tar.gz", "tgz"] {
            let forbidden = temp.path().join(format!("unencrypted.{suffix}"));
            assert!(
                create_edited(&browser.source, &Edit::Convert, &forbidden, None, &[], &c).is_err()
            );
            assert!(
                create_edited(
                    &browser.source,
                    &Edit::Convert,
                    &forbidden,
                    Some(&output_key),
                    &[],
                    &c
                )
                .is_err()
            );
            assert!(!forbidden.exists());
        }
        let work = crate::work::Work::ArchiveEdit(
            browser.source.clone(),
            edit,
            output.clone(),
            Some(output_key.clone()),
        );
        assert!(!work.summary().contains(key.text()));
        assert!(!work.summary().contains(output_key.text()));
        crate::work::run(work, &[], &c)?;
        assert!(archive::Browser::load(&output, &c)?.encrypted());
        let target = temp.path().join("decoded");
        tools::zip_extract_selected(&output, &target, &[], &c, None, Some(&output_key))?;
        assert_eq!(
            fs::read_to_string(target.join("new.txt"))?,
            "private fixture"
        );
        assert_eq!(fs::read(&source)?, original);
        let legacy = temp.path().join("short-key.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&legacy)?);
        writer.start_file(
            "secret.txt",
            zip::write::SimpleFileOptions::default()
                .with_aes_encryption(zip::AesMode::Aes256, "tiny"),
        )?;
        writer.write_all(b"short-key fixture")?;
        writer.finish()?;
        let mut legacy_source = archive::Browser::load(&legacy, &c)?.source;
        legacy_source.password = Some(tools::ZipPassword::new("tiny")?);
        create_edited(
            &legacy_source,
            &Edit::Rename("secret.txt".into(), "new.txt".into()),
            &temp.path().join("upgraded.zip"),
            Some(&output_key),
            &[],
            &c,
        )?;
        let inner = temp.path().join("plain-inner.zip");
        tools::zip_create(&[file], &inner, &[], &c, None)?;
        let outer = temp.path().join("outer.zip");
        tools::zip_create(&[inner], &outer, &[], &c, Some(&key))?;
        let mut parent = archive::Browser::load(&outer, &c)?;
        parent.source.password = Some(key);
        let entry = parent
            .entries()
            .into_iter()
            .find(|e| e.path == Path::new("plain-inner.zip"))
            .unwrap()
            .clone();
        let nested = archive::nested(&parent.source, &entry, &c)?;
        assert!(nested.source.encrypted_snapshot);
        assert!(!nested.encrypted());
        for suffix in ["tar", "tar.gz", "tgz"] {
            let target = temp.path().join(format!("nested-forbidden.{suffix}"));
            assert!(create_edited(&nested.source, &Edit::Convert, &target, None, &[], &c).is_err());
            assert!(
                create_edited(
                    &nested.source,
                    &Edit::Convert,
                    &target,
                    Some(&output_key),
                    &[],
                    &c
                )
                .is_err()
            );
            assert!(!target.exists());
        }
        let target = temp.path().join("nested-edited.zip");
        let edit = Edit::Rename("secret.txt".into(), "renamed.txt".into());
        assert!(create_edited(&nested.source, &edit, &target, None, &[], &c).is_err());
        create_edited(&nested.source, &edit, &target, Some(&output_key), &[], &c)?;
        assert!(archive::Browser::load(&target, &c)?.encrypted());
        Ok(())
    }

    #[test]
    fn filesystem_aliases_are_refused_before_editing() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let first = temp.path().join("é");
        let second = temp.path().join("e\u{301}");
        fs::create_dir(&first)?;
        if fs::create_dir(&second).is_ok() {
            return Ok(());
        } // This volume distinguishes these names.
        let path = temp.path().join("aliases.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path)?);
        for name in ["é/one", "e\u{301}/two"] {
            writer.start_file(name, zip::write::SimpleFileOptions::default())?;
            writer.write_all(b"keep")?;
        }
        writer.finish()?;
        let original = fs::read(&path)?;
        let c = Control::default();
        let source = archive::Browser::load(&path, &c)?.source;
        let target = temp.path().join("edited.zip");
        let error = create_edited(
            &source,
            &Edit::Omit(vec!["é".into()]),
            &target,
            None,
            &[],
            &c,
        )
        .unwrap_err();
        assert!(error.to_string().contains("vallen samen"));
        assert!(!target.exists());
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn write_failure_leaves_no_publication_or_staging() -> io::Result<()> {
        const KEY: &str = "VERNIER_ZIP_EDIT_WRITE_FAILURE";
        if let Some(root) = std::env::var_os(KEY) {
            let root = PathBuf::from(root);
            let path = root.join("source.zip");
            let original = fs::read(&path)?;
            let c = Control::default();
            let source = archive::Browser::load(&path, &c)?.source;
            let input = root.join("input");
            fs::create_dir(&input)?;
            fs::write(input.join("payload"), [7u8; 256])?;
            unsafe {
                let mut limit: libc::rlimit = std::mem::zeroed();
                assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
                limit.rlim_cur = limit.rlim_max.min(128);
                assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
                assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
            }
            for suffix in ["zip", "tar", "tar.gz", "tgz"] {
                let target = root.join(format!("edited.{suffix}"));
                assert!(
                    create_edited(
                        &source,
                        &Edit::Rename("root.txt".into(), "renamed.txt".into()),
                        &target,
                        None,
                        &[],
                        &c
                    )
                    .is_err()
                );
                assert!(!target.exists());
                assert_eq!(fs::read_dir(&root)?.count(), 2);
                assert!(
                    create_edited(
                        &source,
                        &Edit::Import {
                            locals: vec![input.clone()],
                            directory: PathBuf::new(),
                            replace: false
                        },
                        &target,
                        None,
                        &[],
                        &c
                    )
                    .is_err()
                );
                assert!(!target.exists());
                assert_eq!(fs::read_dir(&root)?.count(), 2);
            }
            assert_eq!(fs::read(path)?, original);
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        fixture(&temp.path().join("source.zip"))?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "archive_edit::tests::write_failure_leaves_no_publication_or_staging",
                "--nocapture",
            ])
            .env(KEY, temp.path())
            // Capture through pipes: the child file-size limit must not affect redirected test logs.
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), 2);
        assert_eq!(fs::read(temp.path().join("input/payload"))?, [7u8; 256]);
        Ok(())
    }

    #[test]
    fn corrupt_omitted_content_is_still_checked_before_publication() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("corrupt.zip");
        fixture(&path)?;
        let mut bytes = fs::read(&path)?;
        let mut reader = zip::ZipArchive::new(std::io::Cursor::new(&bytes))?;
        let start = reader.by_name("root.txt")?.data_start() as usize;
        drop(reader);
        bytes[start] ^= 1;
        fs::write(&path, &bytes)?;
        let c = Control::default();
        let browser = archive::Browser::load(&path, &c)?;
        let target = temp.path().join("edited.zip");
        assert!(
            create_edited(
                &browser.source,
                &Edit::Omit(vec!["root.txt".into()]),
                &target,
                None,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!target.exists());
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    }
}
