//! Archive-to-local F6: publish a checked copy, then separately confirm omission.
use crate::{
    archive::{Browser, Source},
    archive_edit::Edit,
    archive_relay, archive_save, archive_writeback, files,
    operations::{Control, FileVersion, error, file_version},
    work::{self, Work},
};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
type Manifest = Vec<(PathBuf, FileVersion, Option<String>)>;

#[derive(Clone)]
pub struct Plan {
    source: Source,
    paths: Vec<PathBuf>,
    destination: PathBuf,
    temporary_roots: Vec<PathBuf>,
    writeback: Option<archive_writeback::Request>,
}
#[derive(Clone)]
pub struct Copied {
    plan: Plan,
    manifest: Manifest,
}
impl Plan {
    pub fn new(browser: &Browser, paths: Vec<PathBuf>, destination: PathBuf) -> io::Result<Self> {
        if !browser.can_save() || paths.is_empty() || paths.len() > 10_000 {
            return Err(error(
                "F6 vereist een schrijfbare lokale archiefketen en 1–10.000 geselecteerde items",
            ));
        }
        let entries = browser.entries();
        if paths.iter().any(|p| !entries.iter().any(|e| &e.path == p)) {
            return Err(error("Archiefselectie ontbreekt"));
        }
        let selected = |path: &Path| paths.iter().any(|p| path.starts_with(p));
        if entries.iter().filter(|e| selected(&e.path)).count() > 10_000 {
            return Err(error("F6-selectie bevat meer dan 10.000 items"));
        }
        if (browser.encrypted()
            && (browser.source.password.is_none()
                || !entries.iter().any(|e| !e.directory && !selected(&e.path))))
            || browser
                .source
                .password
                .as_ref()
                .is_some_and(|p| p.text().chars().count() < 12)
        {
            return Err(error(
                "F6: versleutelde herbouw vereist een ingestelde sleutel van minimaal 12 tekens en minstens één achterblijvend bestand; geen stille ontsleuteling",
            ));
        }
        let writeback = if browser.parent.is_some() {
            Some(archive_writeback::Request::new(
                browser,
                Edit::Omit(paths.clone()),
                browser.source.password.clone(),
            )?)
        } else {
            None
        };
        let mut temporary_roots = Vec::new();
        let mut current = Some(browser);
        while let Some(node) = current {
            if let Some(root) = node.source.temporary_root() {
                temporary_roots.push(root.to_path_buf());
            }
            current = node.parent.as_deref();
        }
        Ok(Self {
            source: browser.source.clone(),
            paths,
            destination,
            temporary_roots,
            writeback,
        })
    }
    fn root(&self) -> &Source {
        self.writeback
            .as_ref()
            .map_or(&self.source, |request| request.root_source())
    }
    fn destination_safe(&self, protected: &[PathBuf]) -> io::Result<()> {
        files::writable(&self.destination, protected)?;
        let resolved = self
            .destination
            .parent()
            .ok_or_else(|| error("Geen doelmap"))?
            .canonicalize()?
            .join(
                self.destination
                    .file_name()
                    .ok_or_else(|| error("Geen doelnaam"))?,
            );
        for root in &self.temporary_roots {
            if resolved.starts_with(root.canonicalize()?) {
                return Err(error(
                    "F6-doel mag niet in een tijdelijke archiefsnapshot liggen",
                ));
            }
        }
        Ok(())
    }
    pub fn summary(&self) -> String {
        format!(
            "F6 ARCHIEF → LOKALE MAP — STAP 1: ALLEEN KOPIËREN\n{}\n{} selecties → {}\nUitpakken naar een NIEUWE map, maximaal 10.000 items/512 MiB per bestand/4 GiB inhoud. Lokale bestanden zijn PLAINTEXT; archiefversleuteling en oorspronkelijke lidmetadata worden niet behouden.\nDe bron blijft nu ongewijzigd. Pas na een APARTE bevestiging en hercontrole van de gehele doelboom worden de bronvermeldingen weggelaten uit {} (met herstelkopie). Geen automatische herhaling, samenvoegen, rollback of permanente verwijdering van de oude archiefversie.",
            self.source.display_path.display(),
            self.paths.len(),
            self.destination.display(),
            self.root().path.display()
        ) + "\n"
            + &self.selection()
    }
    fn selection(&self) -> String {
        format!(
            "Selectie (eerste 20 van {}):\n{}",
            self.paths.len(),
            self.paths
                .iter()
                .take(20)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        )
    }
    pub fn copy(&self, protected: &[PathBuf], c: &Control) -> io::Result<Copied> {
        self.copy_checked(protected, c, &|_| Ok(()))
    }
    fn copy_checked(
        &self,
        protected: &[PathBuf],
        c: &Control,
        after_publish: &dyn Fn(&Path) -> io::Result<()>,
    ) -> io::Result<Copied> {
        c.check()?;
        self.destination_safe(protected)?;
        crate::resume_copy::absent(&self.destination)?;
        files::mutable(&self.root().path, protected)?;
        if file_version(&fs::symlink_metadata(&self.root().path)?) != self.root().version {
            return Err(error("Buitenarchief gewijzigd; hele keten opnieuw openen"));
        }
        let stage = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .prefix("vernier-move-copy-")
            .tempdir_in(self.destination.parent().unwrap())?;
        let payload = stage.path().join("payload");
        work::run(
            Work::ArchiveSelected(self.source.clone(), self.paths.clone(), payload.clone()),
            protected,
            c,
        )?;
        let expected = archive_relay::manifest(&payload, c)?;
        self.destination_safe(protected)?;
        c.check()?;
        files::move_file(&payload, &self.destination, protected)?;
        // Once published, any failure must say that the copy remains; it is never rolled back.
        let result = (|| {
            after_publish(&self.destination)?;
            let actual = archive_relay::manifest(&self.destination, c)?;
            if expected.len() != actual.len()
                || !expected
                    .iter()
                    .zip(&actual)
                    .all(|((a, _, ha), (b, _, hb))| {
                        a.strip_prefix(&payload).is_ok_and(|relative| {
                            b.strip_prefix(&self.destination)
                                .is_ok_and(|other| relative == other && ha == hb)
                        })
                    })
            {
                return Err(error(
                    "Gepubliceerde kopie wijkt af van gecontroleerde momentopname",
                ));
            }
            Ok(Copied {
                plan: self.clone(),
                manifest: actual,
            })
        })();
        result.map_err(|e|error(format!("Kopie gepubliceerd in {}; BRON NIET GEWIJZIGD. Controle/annulering: {e}. Geen automatische bronopruiming.",self.destination.display())))
    }
}
impl Copied {
    pub fn summary(&self) -> String {
        format!(
            "F6 — STAP 2: BRONVERMELDINGEN WEGLATEN\nGecontroleerde lokale kopie: {}\nArchiefselectie uit {} weglaten; buitenste bron: {}\nDe HELE doelboom wordt vóór bronwijziging opnieuw op paden/types/versies/SHA-256 gecontroleerd. Bij afwijking blijft de bron behouden. Oude buitenversie blijft als herstelkopie bestaan, met OUDE versleuteling (mogelijk plaintext). Private plaintext-herbouw; geen secure erase, globale race-/stroomuitvalgarantie of automatische herhaling. Sluit/heropen de hele archiefketen na afloop.",
            self.plan.destination.display(),
            self.plan.source.display_path.display(),
            self.plan.root().path.display()
        ) + "\n"
            + &self.plan.selection()
    }
    fn verify(&self, protected: &[PathBuf], c: &Control) -> io::Result<()> {
        self.plan.destination_safe(protected)?;
        if archive_relay::manifest(&self.plan.destination, c)? != self.manifest {
            return Err(error(
                "Lokale kopie gewijzigd/ontbreekt; bronvermeldingen blijven behouden",
            ));
        }
        Ok(())
    }
    pub fn finish(&self, protected: &[PathBuf], c: &Control) -> io::Result<String> {
        self.finish_checked(protected, c, &|| Ok(()))
    }
    fn finish_checked(
        &self,
        protected: &[PathBuf],
        c: &Control,
        before_commit: &dyn Fn() -> io::Result<()>,
    ) -> io::Result<String> {
        self.verify(protected, c)?;
        let verify = || {
            before_commit()?;
            self.verify(protected, c)
        };
        let report = match &self.plan.writeback {
            Some(request) => request.save_checked(protected, c, &|_| verify())?,
            None => archive_save::save_checked(
                &self.plan.source,
                &Edit::Omit(self.plan.paths.clone()),
                self.plan.source.password.as_ref(),
                protected,
                c,
                &verify,
            )?,
        };
        Ok(format!(
            "F6 voltooid: lokale kopie in {}; bronvermeldingen weggelaten. De oude archiefversie blijft als herstelkopie bestaan.\n{report}",
            self.plan.destination.display()
        ))
    }
}
#[cfg(test)]
#[path = "archive_move_tests.rs"]
mod tests;
