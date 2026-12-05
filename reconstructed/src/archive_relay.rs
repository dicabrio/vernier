#[cfg(test)]
#[path = "archive_relay_tests.rs"]
mod tests;

use crate::{
    archive, archive_edit, files,
    operations::{Control, error},
    remote_browser::Entry,
    remote_relay, remote_tree, tools,
};
use std::{fs, io, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub enum Incoming {
    Archive(archive::Source, Vec<PathBuf>),
    Remote(tools::Remote, Vec<Entry>),
}
#[derive(Clone)]
pub struct Target {
    pub source: archive::Source,
    pub directory: PathBuf,
    pub replace: bool,
    pub destination: PathBuf,
    pub password: Option<tools::ZipPassword>,
}
#[derive(Clone)]
pub struct Request {
    incoming: Incoming,
    target: Target,
}
#[derive(Clone)]
pub struct Plan {
    target: Target,
    locals: Vec<PathBuf>,
    description: String,
    manifest: Vec<(PathBuf, crate::operations::FileVersion, Option<String>)>,
    pub(crate) _snapshot: Arc<tempfile::TempDir>,
}
pub(crate) fn manifest(
    root: &std::path::Path,
    c: &Control,
) -> io::Result<Vec<(PathBuf, crate::operations::FileVersion, Option<String>)>> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut result = Vec::new();
    let mut total = 0u64;
    for path in crate::operations::walk(root, c)? {
        c.check()?;
        let meta = fs::symlink_metadata(&path)?;
        if result.len() >= 10_002 || (!meta.is_file() && !meta.is_dir()) {
            return Err(error(
                "Archiefimportmomentopname: te veel items of ongeldig bestandstype",
            ));
        }
        let hash = if meta.is_file() {
            total = total
                .checked_add(meta.len())
                .ok_or_else(|| error("Momentopname te groot"))?;
            if total > 4 * 1024 * 1024 * 1024 {
                return Err(error("Momentopname groter dan 4 GiB"));
            }
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)?;
            Some(crate::operations::checksum_file_bounded(
                file,
                c,
                512 * 1024 * 1024,
            )?)
        } else {
            None
        };
        result.push((path, crate::operations::file_version(&meta), hash));
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}
impl Target {
    fn summary(&self) -> String {
        format!(
            "Doelarchief {} · import in /{} · NIEUWE lokale kopie {}. Gelijke mappen samenvoegen; gelijke bestanden {}. Uitvoer {}. Beide oorspronkelijke bronnen blijven behouden; geen wijziging in bovenliggende archieven.",
            self.source.display_path.display(),
            self.directory.display(),
            self.destination.display(),
            if self.replace {
                "VERVANGEN in de kopie"
            } else {
                "weigeren"
            },
            if self.password.is_some() {
                "AES-ZIP versleuteld"
            } else {
                "ONVERSLEUTELD"
            }
        )
    }
}
impl Request {
    pub fn new(incoming: Incoming, mut target: Target) -> io::Result<Self> {
        if let Incoming::Archive(source, _) = &incoming {
            target.source.encrypted_snapshot |=
                source.encrypted_snapshot || source.password.is_some();
        }
        if !archive::writable_format(&target.destination) {
            return Err(error(
                "Kies ZIP/TAR/TAR.GZ/TGZ/7z als uitvoer voor de nieuwe archiefkopie",
            ));
        }
        if target.source.encrypted_snapshot && target.password.is_none() {
            return Err(error(
                "Versleutelde bron/herkomst: kies .zip en stel in de DOELbrowser een uitvoersleutel van minimaal 12 tekens in",
            ));
        }
        if target
            .password
            .as_ref()
            .is_some_and(|key| key.text().chars().count() < 12)
            || (target.password.is_some()
                && (crate::tar_archive::supported(&target.destination)
                    || crate::seven_archive::supported(&target.destination)))
        {
            return Err(error(
                "Versleutelde uitvoer vereist ZIP en een sleutel van minimaal 12 tekens",
            ));
        }
        Ok(Self { incoming, target })
    }
    pub fn summary(&self) -> String {
        let source = match &self.incoming {
            Incoming::Archive(source, paths) => format!(
                "{} archiefpaden uit {}: {}",
                paths.len(),
                source.display_path.display(),
                paths
                    .iter()
                    .take(10)
                    .map(|path| crate::clipped(&path.display().to_string(), 180))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Incoming::Remote(source, entries) => format!(
                "{} externe items uit {}: {}",
                entries.len(),
                remote_relay::endpoint(source),
                entries
                    .iter()
                    .take(10)
                    .map(|entry| crate::clipped(&entry.name, 180))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        format!(
            "{source}\n{}\nEerst bevestigde download/extractie naar private PLAINTEXT-opslag (maximaal 4 GiB), nog geen uitvoerarchief. Daarna APARTE bevestiging om de nieuwe kopie te maken. Paden/basisnamen blijven behouden; latere bronwijzigingen worden niet opnieuw gelezen. Doelarchiefversie wordt bij uitvoering hercontroleerd. Geen in-place writeback, hervatting, secure erase of crashherstel; tot circa 12,5 GiB tijdelijke ruimte naast geopende archiefsnapshots.",
            self.target.summary()
        )
    }
    pub fn prepare(self, protected: &[PathBuf], c: &Control) -> io::Result<Plan> {
        c.check()?;
        files::writable(&self.target.destination, protected)?;
        match fs::symlink_metadata(&self.target.destination) {
            Ok(_) => return Err(error("Nieuw uitvoerarchief bestaat al")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        if crate::operations::file_version(&fs::symlink_metadata(&self.target.source.path)?)
            != self.target.source.version
        {
            return Err(error("Doelarchief gewijzigd; open het opnieuw"));
        }
        let description = self.summary();
        let snapshot = remote_relay::snapshot()?;
        let destination = snapshot.path().join("selection");
        match self.incoming {
            Incoming::Archive(source, paths) => {
                crate::work::run(
                    crate::work::Work::ArchiveSelected(source, paths, destination.clone()),
                    protected,
                    c,
                )?;
            }
            Incoming::Remote(mut source, entries) => {
                source.local = destination.clone();
                let plan = remote_tree::plan_selection(source, entries, protected, c)?;
                remote_tree::download(&plan, protected, c)?;
            }
        }
        let mut locals = fs::read_dir(destination)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        locals.sort();
        if locals.is_empty() {
            return Err(error("Selecteer ten minste één archiefpad of extern item"));
        }
        c.check()?;
        let manifest = manifest(snapshot.path(), c)?;
        Ok(Plan {
            target: self.target,
            locals,
            description,
            manifest,
            _snapshot: snapshot,
        })
    }
}
impl Plan {
    pub fn summary(&self) -> String {
        format!(
            "{}\n\nMomentopname gereed. Nu afzonderlijk bevestigen: nieuwe archiefkopie maken; oorspronkelijke bestanden blijven behouden.",
            self.description
        )
    }
    fn verify(&self, c: &Control) -> io::Result<()> {
        if manifest(self._snapshot.path(), c)? != self.manifest {
            return Err(error(
                "Private archiefimportmomentopname gewijzigd; maak een nieuw plan",
            ));
        }
        Ok(())
    }
    pub fn create(&self, protected: &[PathBuf], c: &Control) -> io::Result<String> {
        self.verify(c)?;
        archive_edit::create_edited_checked(
            &self.target.source,
            &archive_edit::Edit::Import {
                locals: self.locals.clone(),
                directory: self.target.directory.clone(),
                replace: self.target.replace,
            },
            &self.target.destination,
            self.target.password.as_ref(),
            protected,
            c,
            &|| self.verify(c),
        )
    }
}
