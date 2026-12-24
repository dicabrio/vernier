use crate::{
    editor::Document,
    files,
    operations::{error, file_version},
};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const LIMIT: u64 = 3 * 1024 * 1024;
// ponytail: one recovery writer per process, including editors closed during blocked I/O.
static WRITING: AtomicBool = AtomicBool::new(false);
struct Writer;
impl Drop for Writer {
    fn drop(&mut self) {
        WRITING.store(false, Ordering::Release);
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    source: PathBuf,
    text: String,
}
struct Saved {
    path: PathBuf,
    version: (u64, u64, u64, i64, i64, i64, i64),
}

pub fn directory() -> Option<PathBuf> {
    crate::settings::path().and_then(|p| p.parent().map(|p| p.join("Recovery")))
}

pub fn restore(path: &Path) -> io::Result<Document> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let before = file.metadata()?;
    if !before.is_file() || before.len() > LIMIT {
        return Err(error(
            "Herstelbestand moet een gewoon bestand van maximaal 3 MiB zijn",
        ));
    }
    let mut bytes = Vec::new();
    (&file).take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT || file_version(&before) != file_version(&file.metadata()?) {
        return Err(error("Herstelbestand te groot of tijdens lezen gewijzigd"));
    }
    let snapshot: Snapshot = serde_json::from_slice(&bytes)
        .map_err(|e| error(format!("Ongeldig herstelbestand: {e}")))?;
    if snapshot.version != 1 || !snapshot.source.is_absolute() {
        return Err(error(
            "Onbekende herstelversie of ongeldig oorspronkelijk pad",
        ));
    }
    // Restored documents deliberately have no original-file stamp: saving never overwrites.
    Document::from_text(snapshot.source, snapshot.text)
}

fn checkpoint(
    directory: &Path,
    snapshot: &Snapshot,
    previous: Option<&Saved>,
    protected: &[PathBuf],
) -> io::Result<Saved> {
    if !directory.is_absolute() || !snapshot.source.is_absolute() {
        return Err(error("Herstelpaden moeten absoluut zijn"));
    }
    Document::from_text(snapshot.source.clone(), snapshot.text.clone())?;
    let bytes = serde_json::to_vec(snapshot).map_err(|e| error(e.to_string()))?;
    if bytes.len() as u64 > LIMIT {
        return Err(error("Herstelkopie te groot"));
    }
    let mut ancestor = directory;
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or_else(|| error("Geen herstelmap"))?;
    }
    files::writable(&ancestor.join("recovery-write-check"), protected)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let directory = directory.canonicalize()?;
    let mut temp = tempfile::Builder::new()
        .prefix(".writing-")
        .rand_bytes(24)
        .tempfile_in(&directory)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    let target = if let Some(saved) = previous {
        if saved.path.parent() != Some(directory.as_path()) {
            return Err(error("Herstelmap gewijzigd; vorige kopie behouden"));
        }
        match fs::symlink_metadata(&saved.path) {
            Ok(meta) if !meta.is_file() || file_version(&meta) != saved.version => {
                return Err(error("Herstelkopie extern gewijzigd; niet overschreven"));
            }
            Ok(_) => Some(saved.path.clone()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let (path, file) = if let Some(path) = target {
        files::writable(&path, protected)?;
        let file = temp.persist(&path).map_err(|e| e.error)?;
        (path, file)
    } else {
        let name: String = snapshot
            .source
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect();
        let path = directory.join(format!(
            "draft-{name}-{}.json",
            temp.path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .trim_start_matches(".writing-")
        ));
        files::writable(&path, protected)?;
        let file = temp.persist_noclobber(&path).map_err(|e| e.error)?;
        (path, file)
    };
    Ok(Saved {
        path,
        version: file_version(&file.metadata()?),
    })
}

#[derive(Default)]
pub struct Recovery {
    pub enabled: bool,
    pub status: String,
    saved: Option<Saved>,
    snapshot: Option<Snapshot>,
    pending: Option<mpsc::Receiver<io::Result<(Saved, Snapshot)>>>,
    attempted: Option<Instant>,
}
impl Recovery {
    pub fn tick(&mut self, document: &Document, context: &eframe::egui::Context) {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(Ok((saved, snapshot))) => {
                    self.status = format!("Herstelkopie: {}", saved.path.display());
                    self.saved = Some(saved);
                    self.snapshot = Some(snapshot);
                    self.pending = None;
                }
                Ok(Err(e)) => {
                    self.status = format!("Herstelkopie NIET bijgewerkt: {e}");
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Herstelworker onverwacht gestopt; eerdere kopie behouden".into();
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.pending.is_some() {
            context.request_repaint_after(Duration::from_secs(1));
            return;
        }
        if !self.enabled
            || !document.dirty()
            || self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.source == document.path && s.text == document.text)
        {
            return;
        }
        context.request_repaint_after(Duration::from_millis(500));
        if self
            .attempted
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.attempted = Some(Instant::now());
        let Some(directory) = directory() else {
            self.status = "Geen herstelmap beschikbaar".into();
            return;
        };
        let snapshot = Snapshot {
            version: 1,
            source: document.path.clone(),
            text: document.text.clone(),
        };
        let previous = self.saved.as_ref().map(|s| Saved {
            path: s.path.clone(),
            version: s.version,
        });
        if WRITING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            self.status =
                "Herstelkopie wacht op een eerdere schrijver; handmatig opslaan blijft beschikbaar"
                    .into();
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = if self.saved.is_some() {
            "Herstelkopie wordt bijgewerkt; vorige bevestigde kopie blijft behouden"
        } else {
            "Eerste herstelkopie wordt geschreven; nog niet bevestigd"
        }
        .into();
        let context = context.clone();
        let spawned = std::thread::Builder::new()
            .name("editor-recovery".into())
            .spawn(move || {
                let result = {
                    let _writer = Writer;
                    checkpoint(
                        &directory,
                        &snapshot,
                        previous.as_ref(),
                        &files::protected_roots(),
                    )
                    .map(|saved| (saved, snapshot))
                };
                let _ = tx.send(result);
                context.request_repaint();
            });
        if let Err(error) = spawned {
            WRITING.store(false, Ordering::Release);
            self.pending = None;
            self.status = format!("Herstelworker niet gestart: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoint_survives_process_exit_without_destructors() -> io::Result<()> {
        const ENV: &str = "VERNIER_OWN_RECOVERY_EXIT_FIXTURE";
        if let Some(root) = std::env::var_os(ENV) {
            let root = PathBuf::from(root).canonicalize()?;
            assert!(root.starts_with(std::env::temp_dir().canonicalize()?));
            assert!(
                root.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("vernier-recovery-exit-")
            );
            assert_eq!(fs::read_to_string(root.join("original"))?, "unchanged");
            assert_eq!(
                PathBuf::from(std::env::var_os("HOME").unwrap()).canonicalize()?,
                root
            );
            let mut document = Document::from_text(root.join("original"), "first draft".into())?;
            let mut state = Recovery {
                enabled: true,
                ..Default::default()
            };
            let context = eframe::egui::Context::default();
            state.tick(&document, &context);
            assert!(state.pending.is_some());
            let deadline = Instant::now() + Duration::from_secs(5);
            while state.pending.is_some() {
                state.tick(&document, &context);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(state.saved.is_some(), "{}", state.status);
            document.text = "retained after exit".into();
            state.attempted = None;
            state.tick(&document, &context);
            while state.pending.is_some() {
                state.tick(&document, &context);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(
                restore(&state.saved.as_ref().unwrap().path)?.text,
                document.text
            );
            std::process::exit(0); // No Rust destructors or normal app shutdown.
        }
        let fixture = tempfile::Builder::new()
            .prefix("vernier-recovery-exit-")
            .tempdir()?;
        fs::write(fixture.path().join("original"), "unchanged")?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "recovery::tests::checkpoint_survives_process_exit_without_destructors",
            ])
            .env(ENV, fixture.path())
            .env("HOME", fixture.path())
            .status()?;
        assert!(status.success());
        let entries: Vec<_> = fs::read_dir(
            fixture
                .path()
                .join("Library/Application Support/Vernier/Recovery"),
        )?
        .collect::<io::Result<_>>()?;
        assert_eq!(entries.len(), 1);
        assert_eq!(restore(&entries[0].path())?.text, "retained after exit");
        assert_eq!(
            fs::read_to_string(fixture.path().join("original"))?,
            "unchanged"
        );
        Ok(())
    }

    #[test]
    fn private_checkpoints_restore_without_overwriting_and_reject_changes() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("original.txt");
        fs::write(&source, "original")?;
        let directory = temp.path().join("recovery");
        let mut snapshot = Snapshot {
            version: 1,
            source: source.clone(),
            text: "unsaved".into(),
        };
        assert!(checkpoint(&directory, &snapshot, None, &[temp.path().canonicalize()?]).is_err());
        assert!(!directory.exists());
        let saved = checkpoint(&directory, &snapshot, None, &[])?;
        assert_eq!(
            fs::metadata(&saved.path)?.permissions().mode() & 0o777,
            0o600
        );
        snapshot.text = "latest edit".into();
        let saved = checkpoint(&directory, &snapshot, Some(&saved), &[])?;
        let restored = restore(&saved.path)?;
        assert!(restored.dirty());
        assert_eq!(restored.text, "latest edit");
        assert!(
            restored
                .save(&[], &crate::operations::Control::default())
                .is_err()
        );
        assert_eq!(fs::read_to_string(&source)?, "original");
        restored.save_as(
            &temp.path().join("recovered.txt"),
            &[],
            &crate::operations::Control::default(),
        )?;
        fs::write(&saved.path, "externally changed")?;
        assert!(checkpoint(&directory, &snapshot, Some(&saved), &[]).is_err());
        assert_eq!(fs::read_to_string(&saved.path)?, "externally changed");
        assert!(restore(&saved.path).is_err());
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&saved.path, &link)?;
        assert!(restore(&link).is_err());
        Ok(())
    }
}
