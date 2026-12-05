use crate::{
    operations::{Control, error},
    remote_browser::Entry,
    remote_tree, remote_upload,
    tools::{Protocol, Remote},
};
use std::{io, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct Plan {
    upload: remote_upload::Plan,
    description: String,
    pub(crate) _snapshot: Arc<tempfile::TempDir>,
}
pub fn destination(parent: &Remote, name: &str) -> io::Result<Remote> {
    crate::files::rename_target(std::path::Path::new("/placeholder"), name)?;
    let mut destination = parent.clone();
    destination.path.push_str(name);
    destination.path.push('/');
    Ok(destination)
}
pub(crate) fn endpoint(remote: &Remote) -> String {
    format!(
        "{} {} (poort {}) {}",
        match remote.protocol {
            Protocol::Sftp => "SFTP",
            Protocol::Ftps => "FTPS",
            Protocol::Ftp => "FTP ONVERSLEUTELD",
        },
        remote.server,
        remote
            .port
            .map_or_else(|| "standaard/SSH-config".into(), |port| port.to_string()),
        remote.path
    )
}
pub fn summary(source: &Remote, entries: &[Entry], destination: &Remote) -> String {
    format!(
        "Externe kopie: {} → NIEUWE map {}. {} hoofditems: {}. Geselecteerde namen blijven behouden binnen deze nieuwe map, ook bij één bestand/map. Eerst maximaal 4 GiB downloaden naar private ONVERSLEUTELDE tijdelijke opslag en een uploadplan maken; nog niets op de doelserver schrijven. Daarna APARTE bevestiging voor upload van die momentopname, niet van latere bronwijzigingen. Bron blijft behouden. Servermetadata is geen cryptografische snapshot. Tot circa 8,5 GiB lokale ruimte tijdens upload. Geen hervatting/rollback/secure erase; upload kan deels of onzeker gepubliceerd achterblijven.",
        endpoint(source),
        endpoint(destination),
        entries.len(),
        entries
            .iter()
            .take(10)
            .map(|entry| crate::clipped(&entry.name, 180))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
pub fn prepare(
    mut source: Remote,
    entries: Vec<Entry>,
    destination: Remote,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<Plan> {
    c.check()?;
    crate::tools::validate_remote(&source)?;
    if source
        .path
        .split('/')
        .any(|part| part == "." || part == "..")
    {
        return Err(error(
            "Externe kopie vereist een bronpad zonder puntsegmenten",
        ));
    }
    // Lexical protection only: server aliases/symlinks cannot be proven identical here.
    if source.protocol == destination.protocol
        && source.server == destination.server
        && source.port == destination.port
        && entries.iter().any(|entry| {
            destination.path == format!("{}{}", source.path, entry.name)
                || destination
                    .path
                    .starts_with(&format!("{}{}/", source.path, entry.name))
        })
    {
        return Err(error("Externe doelmap ligt in/over een geselecteerde bron"));
    }
    remote_upload::new_remote(&destination, c)?;
    let description = summary(&source, &entries, &destination);
    let snapshot = snapshot()?;
    source.local = snapshot.path().join("selection");
    let download = remote_tree::plan_selection(source.clone(), entries, protected, c)?;
    remote_tree::download(&download, protected, c)?;
    upload_plan(description, snapshot, destination, c)
}
pub(crate) fn snapshot() -> io::Result<Arc<tempfile::TempDir>> {
    Ok(Arc::new(
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?,
    ))
}
fn upload_plan(
    description: String,
    snapshot: Arc<tempfile::TempDir>,
    mut destination: Remote,
    c: &Control,
) -> io::Result<Plan> {
    destination.local = snapshot.path().join("selection");
    let upload = remote_upload::plan(destination, c)?;
    c.check()?;
    Ok(Plan {
        upload,
        description,
        _snapshot: snapshot,
    })
}
pub fn archive_summary(
    source: &crate::archive::Source,
    paths: &[PathBuf],
    destination: &Remote,
) -> String {
    format!(
        "Archiefkopie: {} → NIEUWE map {}. {} geselecteerde paden: {}. Eerst bevestigde extractie naar private ONVERSLEUTELDE opslag, daarna een APART bevestigd uploadplan. LET OP: versleutelde archiefleden worden ontsleuteld; de uitgepakte bestanden worden op de doelserver NIET opnieuw versleuteld. Namen/paden binnen het archief blijven behouden. Bronarchief blijft behouden; latere bronwijzigingen worden niet opnieuw gelezen. Maximaal 4 GiB inhoud; circa 8,5 GiB tijdelijke ruimte naast bestaande archiefsnapshots. Geen hervatting/rollback/secure erase; upload kan gedeeltelijk of onzeker achterblijven.",
        source.display_path.display(),
        endpoint(destination),
        paths.len(),
        paths
            .iter()
            .take(10)
            .map(|path| crate::clipped(&path.display().to_string(), 180))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
pub fn prepare_archive(
    source: crate::archive::Source,
    paths: Vec<PathBuf>,
    destination: Remote,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<Plan> {
    c.check()?;
    remote_upload::new_remote(&destination, c)?;
    let description = archive_summary(&source, &paths, &destination);
    let snapshot = snapshot()?;
    // Reuse the same format dispatch, version checks and extraction limits as local F5.
    crate::work::run(
        crate::work::Work::ArchiveSelected(source, paths, snapshot.path().join("selection")),
        protected,
        c,
    )?;
    upload_plan(description, snapshot, destination, c)
}
impl Plan {
    pub fn summary(&self) -> String {
        format!(
            "{}\n\nMomentopname gereed; alleen deze lokale inhoud wordt geüpload.\n{}",
            self.description,
            self.upload.summary()
        )
    }
    pub fn upload(&self, protected: &[PathBuf], c: &Control) -> io::Result<String> {
        remote_upload::upload(&self.upload, protected, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    #[test]
    fn archive_confirmation_warns_about_decryption_without_disclosing_keys() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let data = temp.path().join("data");
        std::fs::write(&data, "content")?;
        let archive = temp.path().join("encrypted.zip");
        let password = crate::tools::ZipPassword::new("private-key-not-in-summary")?;
        let c = Control::default();
        crate::tools::zip_create(&[data], &archive, &[], &c, Some(&password))?;
        let mut browser = crate::archive::Browser::load(&archive, &c)?;
        browser.source.password = Some(password.clone());
        let remote = Remote {
            protocol: Protocol::Ftp,
            server: "127.0.0.1".into(),
            port: None,
            use_netrc: false,
            ca_file: None,
            path: "/".into(),
            action: crate::tools::RemoteAction::Browse,
            local: PathBuf::new(),
            transfer: Default::default(),
        };
        let text = archive_summary(
            &browser.source,
            &browser.root_paths(),
            &destination(&remote, "copy")?,
        );
        assert!(text.contains("NIET opnieuw versleuteld") && text.contains("FTP ONVERSLEUTELD"));
        assert!(!text.contains(password.text()));
        for name in ["", ".", "..", "../escape", "/absolute", "nested/path"] {
            assert!(destination(&remote, name).is_err());
        }
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(
            prepare_archive(
                browser.source.clone(),
                browser.root_paths(),
                remote,
                &[],
                &c
            )
            .err()
            .unwrap()
            .to_string()
            .contains("Geannuleerd")
        );
        Ok(())
    }

    #[test]
    fn preparation_rejects_cancelled_and_invalid_paths_without_connecting() {
        let mut source = Remote {
            protocol: Protocol::Ftps,
            server: "127.0.0.1".into(),
            port: std::num::NonZeroU16::new(2101),
            use_netrc: false,
            ca_file: None,
            path: "/".into(),
            action: crate::tools::RemoteAction::Browse,
            local: PathBuf::new(),
            transfer: Default::default(),
        };
        let mut target = source.clone();
        target.protocol = Protocol::Ftp;
        target.port = std::num::NonZeroU16::new(2102);
        let text = summary(&source, &[], &target);
        assert!(
            text.contains("FTP ONVERSLEUTELD")
                && text.contains("FTPS")
                && text.contains("2101")
                && text.contains("2102")
        );
        let c = Control::default();
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(
            prepare(source.clone(), vec![], target.clone(), &[], &c)
                .err()
                .unwrap()
                .to_string()
                .contains("Geannuleerd")
        );
        c.cancelled.store(false, Ordering::Relaxed);
        source.path = "/parent/../".into();
        assert!(
            prepare(source.clone(), vec![], target.clone(), &[], &c)
                .err()
                .unwrap()
                .to_string()
                .contains("puntsegmenten")
        );
        source.path = "/".into();
        assert!(
            prepare(source, vec![], target, &[], &c)
                .err()
                .unwrap()
                .to_string()
                .contains("nieuwe absolute")
        );
    }
}
