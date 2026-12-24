use crate::{operations::error, panel::PanelState};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub name: String,
    pub protocol: crate::tools::Protocol,
    pub server: String,
    pub port: Option<std::num::NonZeroU16>,
    pub path: String,
    pub use_netrc: bool,
    pub ca_file: Option<PathBuf>,
}
impl Connection {
    pub fn validate(&self) -> io::Result<()> {
        if self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
            || self.server.len() > 253
            || self.path.len() > 4096
        {
            return Err(error("Ongeldige profielnaam/server/pad"));
        }
        crate::tools::validate_remote(&crate::tools::Remote {
            protocol: self.protocol,
            server: self.server.clone(),
            port: self.port,
            path: self.path.clone(),
            use_netrc: self.use_netrc,
            ca_file: self.ca_file.clone(),
            action: crate::tools::RemoteAction::List,
            local: PathBuf::new(),
            transfer: Default::default(),
        })
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
    pub moving: bool,
    pub conflict: crate::operations::Conflict,
}
impl Transfer {
    pub fn from_work(work: &crate::work::Work) -> Option<Self> {
        if let crate::work::Work::Transfer {
            sources,
            destination,
            moving,
            conflict,
        } = work
        {
            Some(Self {
                sources: sources.clone(),
                destination: destination.clone(),
                moving: *moving,
                conflict: *conflict,
            })
        } else {
            None
        }
    }
    pub fn work(&self) -> crate::work::Work {
        crate::work::Work::Transfer {
            sources: self.sources.clone(),
            destination: self.destination.clone(),
            moving: self.moving,
            conflict: self.conflict,
        }
    }
    fn validate(&self) -> io::Result<()> {
        if self.sources.is_empty() || self.sources.len() > 100_000 {
            return Err(error("Ongeldig aantal wachtrijbronnen"));
        }
        for path in self
            .sources
            .iter()
            .chain(std::iter::once(&self.destination))
        {
            let text = path
                .to_str()
                .ok_or_else(|| error("Blijvende wachtrij vereist UTF-8-paden"))?;
            if !path.is_absolute()
                || text.len() > 4096
                || text.chars().any(char::is_control)
                || path
                    .components()
                    .any(|p| matches!(p, std::path::Component::ParentDir))
            {
                return Err(error(
                    "Wachtrijpad moet absoluut zijn, zonder .. of controletekens, maximaal 4096 bytes",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub panels: Vec<PanelState>,
    pub favorites: Vec<PathBuf>,
    pub plugins: Vec<PathBuf>,
    pub connections: Vec<Connection>,
    pub remember_queue: bool,
    pub queue: Vec<Transfer>,
    pub in_flight: Option<Transfer>,
    pub config: crate::config::Config,
}
// ponytail: one settings writer per app session; no multi-instance queue merging.
pub fn lock(path: &Path) -> io::Result<fs::File> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let parent = path
        .parent()
        .ok_or_else(|| error("Ongeldig instellingenpad"))?;
    fs::create_dir_all(parent)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path.with_extension("lock"))?;
    if !file.metadata()?.is_file() {
        return Err(error("Instellingenslot moet een gewoon bestand zijn"));
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(error(format!(
            "Instellingen/wachtrij al in gebruik of niet vergrendelbaar: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(file)
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support/Vernier/settings.json"))
}
fn validate(settings: &Settings) -> io::Result<()> {
    if settings.queue.len() > 32 {
        return Err(error("Maximaal 32 opgeslagen wachtrijtaken"));
    }
    if !settings.remember_queue && (!settings.queue.is_empty() || settings.in_flight.is_some()) {
        return Err(error("Wachtrijgegevens zonder ingeschakelde opslag"));
    }
    let mut path_bytes = 0usize;
    for transfer in settings.queue.iter().chain(settings.in_flight.iter()) {
        transfer.validate()?;
        for path in transfer
            .sources
            .iter()
            .chain(std::iter::once(&transfer.destination))
        {
            path_bytes = path_bytes.saturating_add(path.as_os_str().len());
            if path_bytes > 1024 * 1024 {
                return Err(error("Opgeslagen wachtrijpaden groter dan 1 MiB"));
            }
        }
    }
    if settings.connections.len() > 128 {
        return Err(error("Maximaal 128 verbindingsprofielen"));
    }
    let mut names = std::collections::BTreeSet::new();
    for profile in &settings.connections {
        profile.validate()?;
        if !names.insert(profile.name.to_lowercase()) {
            return Err(error("Dubbele profielnaam"));
        }
    }
    Ok(())
}
pub fn load(path: &Path) -> io::Result<Settings> {
    if fs::metadata(path).is_ok_and(|meta| meta.len() > 1024 * 1024) {
        return Err(error(
            "Instellingen groter dan 1 MiB; niet geladen of overschreven",
        ));
    }
    let read = || -> io::Result<Vec<u8>> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(error("Instellingen moeten een gewoon bestand zijn"));
        }
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    match read() {
        Ok(bytes) if bytes.len() <= 1024 * 1024 => {
            let settings: Settings = serde_json::from_slice(&bytes)
                .map_err(|e| error(format!("Instellingen ongeldig (niet overschreven): {e}")))?;
            validate(&settings)?;
            Ok(settings)
        }
        Ok(_) => Err(error(
            "Instellingen groter dan 1 MiB; niet geladen of overschreven",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e),
    }
}
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    validate(settings)?;
    match fs::symlink_metadata(path) {
        Ok(_) => {
            load(path)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let bytes = serde_json::to_vec_pretty(settings).map_err(|e| error(e.to_string()))?;
    if bytes.len() > 1024 * 1024 {
        return Err(error(
            "Instellingen groter dan 1 MiB; vorige bestand behouden",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| error("Ongeldig instellingenpad"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversize_and_nonregular_settings_do_not_replace_valid_data() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        save(&path, &Settings::default())?;
        let original = fs::read(&path)?;
        let too_large = Settings {
            favorites: vec![PathBuf::from("x".repeat(1024 * 1024))],
            ..Default::default()
        };
        assert!(save(&path, &too_large).is_err());
        assert_eq!(fs::read(&path)?, original);
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(load(&link).is_err());
        assert!(load(temp.path()).is_err());
        assert!(serde_json::from_str::<Connection>(r#"{"name":"bad","protocol":"Ftp","server":"host","port":null,"path":"/","use_netrc":false,"ca_file":null,"password":"never store"}"#).is_err());
        Ok(())
    }

    #[test]
    fn settings_session_lock_is_exclusive_and_released() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        let held = lock(&path)?;
        assert!(lock(&path).is_err());
        drop(held);
        // Parallel tests can fork while the descriptor is held; CLOEXEC closes the
        // child's inherited reference only at exec, not at the parent's drop.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match lock(&path) {
                Ok(released) => {
                    drop(released);
                    break;
                }
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(error) => return Err(error),
            }
        }
        fs::remove_file(path.with_extension("lock"))?;
        let original = temp.path().join("original");
        fs::write(&original, "keep")?;
        std::os::unix::fs::symlink(&original, path.with_extension("lock"))?;
        assert!(lock(&path).is_err());
        assert_eq!(fs::read_to_string(original)?, "keep");
        Ok(())
    }

    #[test]
    fn queue_schema_is_bounded_and_invalid_records_preserve_disk() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        let transfer = Transfer {
            sources: vec![PathBuf::from("/tmp/source")],
            destination: PathBuf::from("/tmp/target"),
            moving: true,
            conflict: crate::operations::Conflict::KeepBoth,
        };
        let mut settings = Settings {
            remember_queue: true,
            queue: vec![transfer.clone()],
            in_flight: Some(transfer.clone()),
            ..Default::default()
        };
        save(&path, &settings)?;
        let original = fs::read(&path)?;
        let loaded = load(&path)?;
        assert_eq!(loaded.queue.len(), 1);
        assert!(loaded.in_flight.unwrap().moving);
        for invalid in ["relative", "/tmp/../escape", "/tmp/bad\nname"] {
            settings.queue[0].destination = invalid.into();
            assert!(save(&path, &settings).is_err());
            assert_eq!(fs::read(&path)?, original);
        }
        settings.queue = vec![transfer; 33];
        assert!(save(&path, &settings).is_err());
        assert_eq!(fs::read(&path)?, original);
        fs::write(&path, br#"{"remember_queue":true,"queue":[{"sources":["/tmp/source"],"destination":"/tmp/target","moving":false,"conflict":"execute"}]}"#)?;
        let invalid = fs::read(&path)?;
        assert!(load(&path).is_err());
        assert!(save(&path, &Settings::default()).is_err());
        assert_eq!(fs::read(&path)?, invalid);
        Ok(())
    }

    #[test]
    fn roundtrip_and_invalid_file_is_not_changed() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("nested/settings.json");
        let settings = Settings {
            favorites: vec![PathBuf::from("/tmp/é")],
            ..Default::default()
        };
        save(&path, &settings)?;
        assert_eq!(load(&path)?.favorites, settings.favorites);
        fs::write(&path, "broken")?;
        assert!(load(&path).is_err());
        assert_eq!(fs::read_to_string(path)?, "broken");
        Ok(())
    }
}
