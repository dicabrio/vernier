//! Rebuild private nested candidates from the inside out; only the outer save publishes.
use crate::{
    archive::{Browser, Source},
    archive_edit::{self, Edit},
    archive_save,
    operations::{Control, error, file_version},
    tools::ZipPassword,
};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn stamp(path: &Path, c: &Control) -> io::Result<(crate::operations::FileVersion, String)> {
    let file = crate::archive::open(path)?;
    let version = file_version(&file.metadata()?);
    let hash = crate::operations::checksum_file_bounded(file.try_clone()?, c, 32 * 1024 * 1024)?;
    if version != file_version(&file.metadata()?)
        || version != file_version(&fs::symlink_metadata(path)?)
    {
        return Err(error("Geneste kandidaat gewijzigd tijdens controle"));
    }
    Ok((version, hash))
}
#[derive(Clone)]
pub struct Request {
    source: Source,
    edit: Edit,
    password: Option<ZipPassword>,
    parents: Vec<(Source, PathBuf)>,
}
impl Request {
    pub fn new(browser: &Browser, edit: Edit, password: Option<ZipPassword>) -> io::Result<Self> {
        if !browser.can_save() || browser.parent.is_none() {
            return Err(error("Geen volledige schrijfbare geneste archiefketen"));
        }
        let mut parents = Vec::new();
        let mut child = browser;
        while let Some(parent) = &child.parent {
            if parents.len() >= 4 {
                return Err(error("Maximaal vier geneste archiefniveaus"));
            }
            if (parent.encrypted() && parent.source.password.is_none())
                || parent
                    .source
                    .password
                    .as_ref()
                    .is_some_and(|p| p.text().chars().count() < 12)
            {
                return Err(error(
                    "Stel voor iedere versleutelde ouder de bestaande bronsleutel in (minimaal 12 tekens voor herbouw); geen stille ontsleuteling",
                ));
            }
            let member = child
                .parent_member
                .clone()
                .ok_or_else(|| error("Ouderlid ontbreekt"))?;
            if member.as_os_str().is_empty()
                || member
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(error("Ongeldig ouderlid"));
            }
            parents.push((parent.source.clone(), member));
            child = parent;
        }
        Ok(Self {
            source: browser.source.clone(),
            edit,
            password,
            parents,
        })
    }

    pub(crate) fn root_source(&self) -> &Source {
        &self.parents.last().unwrap().0
    }

    pub fn summary(&self) -> String {
        format!(
            "GENEST ARCHIEF TERUGSCHRIJVEN\n{}\n{}\n{} ouder(s), buitenste bron: {}\nEerst alle niveaus volledig herbouwen en controleren; alleen de buitenste lokale bron wordt met herstelkopie omgewisseld. Ouders gebruiken hun bestaande ingestelde bronsleutel; oude versleuteling blijft behouden (ZIP wordt AES). Nieuwe-kopienaam wordt genegeerd.\n32 MiB per kandidaat, maximaal vier niveaus; circa 8 GiB + 256 MiB private PLAINTEXT-staging plus archiefkopieën/bestandsmetadata. Geen secure erase of globale race-/stroomuitvalgarantie. De herstelkopie houdt de OUDE versleuteling en kan plaintext zijn. Sluit na afloop de HELE archiefketen en open opnieuw; oude snapshots blijven oude inhoud tonen.",
            self.source.display_path.display(),
            self.edit.summary(),
            self.parents.len(),
            self.parents.last().unwrap().0.path.display()
        )
    }

    pub fn save(&self, protected: &[PathBuf], c: &Control) -> io::Result<String> {
        self.save_checked(protected, c, &|_| Ok(()))
    }
    pub(crate) fn save_checked(
        &self,
        protected: &[PathBuf],
        c: &Control,
        before_commit: &dyn Fn(&Path) -> io::Result<()>,
    ) -> io::Result<String> {
        c.check()?;
        let root = &self
            .parents
            .last()
            .ok_or_else(|| error("Geen buitenarchief"))?
            .0;
        crate::files::mutable(&root.path, protected)?;
        if !root.can_replace_local()
            || file_version(&fs::symlink_metadata(&root.path)?) != root.version
        {
            return Err(error(
                "Buitenarchief gewijzigd; sluit de hele keten en open opnieuw",
            ));
        }
        let temporary = tempfile::Builder::new()
            .prefix("vernier-writeback-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let mut source = self.source.clone();
        let mut edit = self.edit.clone();
        let mut password = self.password.clone();
        let mut verified = Vec::new();
        for (index, (parent, member)) in self.parents.iter().enumerate() {
            c.check()?;
            let directory = temporary.path().join(index.to_string());
            fs::create_dir(&directory)?;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
            let candidate =
                directory.join(member.file_name().ok_or_else(|| error("Geen lidnaam"))?);
            // Only private intermediates may shed ancestry protection. Each real encrypted
            // archive still requires its own key; the outer public save never clears provenance.
            source.encrypted_snapshot = false;
            archive_edit::create_edited(
                &source,
                &edit,
                &candidate,
                password.as_ref(),
                protected,
                c,
            )?;
            let expected = stamp(&candidate, c)?;
            archive_save::verify_candidate(&candidate, password.as_ref(), c)?;
            if stamp(&candidate, c)? != expected {
                return Err(error("Geneste kandidaat gewijzigd tijdens validatie"));
            }
            verified.push((candidate.clone(), expected));
            edit = Edit::Import {
                locals: vec![candidate],
                directory: member.parent().unwrap_or(Path::new("")).to_path_buf(),
                replace: true,
            };
            if index + 1 == self.parents.len() {
                let report = archive_save::save_checked(
                    parent,
                    &edit,
                    parent.password.as_ref(),
                    protected,
                    c,
                    &|| {
                        before_commit(temporary.path())?;
                        for (path, expected) in &verified {
                            if &stamp(path, c)? != expected {
                                return Err(error("Geneste kandidaat gewijzigd vóór publicatie"));
                            }
                        }
                        Ok(())
                    },
                )?;
                return Ok(format!(
                    "Geneste wijziging teruggeschreven. Sluit de HELE archiefketen en open opnieuw.\n{report}"
                ));
            }
            source = parent.clone();
            password = parent.password.clone();
        }
        Err(error("Geen buitenarchief"))
    }
}
#[cfg(test)]
#[path = "archive_writeback_tests.rs"]
mod tests;
