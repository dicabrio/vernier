use crate::{
    files,
    operations::{self, Control, error},
};
use eframe::egui;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const LIMIT: usize = 1024 * 1024;
type Stamp = (u64, u64, i64, i64, i64, i64);
fn stamp(meta: &fs::Metadata) -> Stamp {
    (
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    )
}
fn validate(text: &str) -> io::Result<()> {
    if text.len() > LIMIT
        || text
            .chars()
            .any(|c| c.is_control() && !['\r', '\n', '\t'].contains(&c))
    {
        return Err(error(
            "Editor: maximaal 1 MiB UTF-8-tekst, geen binaire controletekens",
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub struct Document {
    pub path: PathBuf,
    pub text: String,
    original: String,
    stamp: Option<Stamp>,
}
impl Document {
    pub fn from_text(path: PathBuf, text: String) -> io::Result<Self> {
        validate(&text)?;
        let mut document = Self::new(path);
        document.text = text;
        Ok(document)
    }
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            text: String::new(),
            original: String::new(),
            stamp: None,
        }
    }
    pub fn load(path: &Path, protected: &[PathBuf]) -> io::Result<Self> {
        files::mutable(path, protected)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT as u64 {
            return Err(error(
                "Editor vereist één gewoon bestand van maximaal 1 MiB, zonder hardlinks",
            ));
        }
        let mut text = String::new();
        (&file).take(LIMIT as u64 + 1).read_to_string(&mut text)?;
        validate(&text)?;
        if stamp(&meta) != stamp(&file.metadata()?) {
            return Err(error("Bestand gewijzigd tijdens lezen; open opnieuw"));
        }
        Ok(Self {
            path: path.to_path_buf(),
            original: text.clone(),
            text,
            stamp: Some(stamp(&meta)),
        })
    }
    pub fn dirty(&self) -> bool {
        self.stamp.is_none() || self.text != self.original
    }
    fn unchanged(&self, protected: &[PathBuf]) -> io::Result<()> {
        let current = Self::load(&self.path, protected)?;
        if current.stamp != self.stamp || current.original != self.original {
            return Err(error(
                "Bestand is extern gewijzigd of vervangen; niet overschreven. Bewaar je tekst elders en open opnieuw",
            ));
        }
        Ok(())
    }
    pub fn save_as(
        &self,
        path: &Path,
        protected: &[PathBuf],
        control: &Control,
    ) -> io::Result<Self> {
        control.check()?;
        validate(&self.text)?;
        if !path.is_absolute() {
            return Err(error("Opslaan als vereist een absoluut pad"));
        }
        files::writable(path, protected)?;
        match fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(error(
                    "Opslaan als overschrijft nooit een bestaand bestand; kies een nieuwe naam",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let parent = path
            .parent()
            .ok_or_else(|| error("Geen doelmap"))?
            .canonicalize()?;
        let path = parent.join(path.file_name().ok_or_else(|| error("Geen bestandsnaam"))?);
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(self.text.as_bytes())?;
        temp.as_file().sync_all()?;
        control.check()?;
        let file = temp.persist_noclobber(&path).map_err(|e| e.error)?;
        Ok(Self {
            path,
            text: self.text.clone(),
            original: self.text.clone(),
            stamp: Some(stamp(&file.metadata()?)),
        })
    }

    pub fn save(&self, protected: &[PathBuf], control: &Control) -> io::Result<Self> {
        if self.stamp.is_none() {
            return self.save_as(&self.path, protected, control);
        }
        control.check()?;
        validate(&self.text)?;
        self.unchanged(protected)?;
        // Honor write permissions/ACLs even when replacing through a writable parent directory.
        let _permission = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)?;
        let mut temp = tempfile::NamedTempFile::new_in(
            self.path.parent().ok_or_else(|| error("Geen doelmap"))?,
        )?;
        temp.write_all(self.text.as_bytes())?;
        operations::metadata(&self.path, temp.path())?;
        temp.as_file()
            .set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::now()))?;
        temp.as_file().sync_all()?;
        self.unchanged(protected)?;
        control.check()?;
        let file = temp.persist(&self.path).map_err(|e| e.error)?;
        Ok(Self {
            path: self.path.clone(),
            text: self.text.clone(),
            original: self.text.clone(),
            stamp: Some(stamp(&file.metadata()?)),
        })
    }
}

pub enum Event {
    Save(Box<Document>, Option<PathBuf>),
    Close { quit: bool },
}
pub struct Editor {
    pub document: Document,
    closing: bool,
    quit: bool,
    confirm_save: bool,
    save_as: bool,
    target: String,
    recovery: crate::recovery::Recovery,
}
impl Editor {
    pub fn new(document: Document) -> Self {
        Self {
            document,
            closing: false,
            quit: false,
            confirm_save: false,
            save_as: false,
            target: String::new(),
            recovery: crate::recovery::Recovery::default(),
        }
    }
    pub fn request_close(&mut self, quit: bool) {
        self.closing = true;
        self.quit |= quit;
        self.confirm_save = false;
    }
    pub fn show(&mut self, context: &egui::Context, busy: bool) -> Option<Event> {
        if busy {
            self.confirm_save = false;
        }
        if self.closing && !self.document.dirty() && !busy {
            return Some(Event::Close { quit: self.quit });
        }
        if !busy
            && context.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
            && self.document.dirty()
        {
            self.save_as = false;
            self.confirm_save = true;
        }
        let mut open = true;
        let mut event = None;
        let mut save = false;
        egui::Window::new("Teksteditor — UTF-8").id(egui::Id::new("editor")).open(&mut open).default_size([850.0, 550.0]).show(context, |ui| {
            ui.label(self.document.path.display().to_string());
            ui.label(if self.document.dirty() { "Niet opgeslagen" } else { "Opgeslagen / ongewijzigd" });
            ui.checkbox(&mut self.recovery.enabled, "Automatische privé-herstelkopie op schijf (onversleuteld, ongeveer iedere 2 seconden)");
            if self.recovery.enabled || !self.recovery.status.is_empty() { ui.small("Kopieën blijven behouden, ook na opslaan/verwerpen. Beheer ze via Herstelkopieën; F8 verplaatst een kopie naar de prullenmand."); ui.small(&self.recovery.status); }
            if self.document.text.lines().any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ")) { ui.colored_label(egui::Color32::YELLOW, "Deze tekst bevat mogelijke mergeconflictmarkeringen. Controleer en los ze op vóór gebruik."); }
            ui.add_enabled_ui(!busy, |ui| {
                if self.closing {
                    ui.colored_label(egui::Color32::YELLOW, "Er zijn onopgeslagen wijzigingen. Sla op of kies expliciet verwerpen.");
                    if ui.button("Terug naar bewerken").clicked() { self.closing = false; self.quit = false; }
                    if ui.button("Wijzigingen verwerpen en sluiten").clicked() { event = Some(Event::Close { quit: self.quit }); }
                }
                if ui.add_enabled(self.document.dirty(), egui::Button::new("Opslaan… (⌘S)")).clicked() { self.save_as = false; self.confirm_save = true; }
                if ui.button("Opslaan als…").clicked() { self.target = self.document.path.to_string_lossy().into_owned(); self.save_as = true; self.confirm_save = true; }
                if self.confirm_save {
                    if self.save_as { ui.label("Nieuw absoluut bestandspad (geen overschrijven):"); ui.text_edit_singleline(&mut self.target); }
                    else { ui.label("Bestaand document: inhoud vervangen na controle op externe wijzigingen. Nieuw document: nooit overschrijven. Geen automatische undo na opslaan."); }
                    if ui.button("Opslaan bevestigen").clicked() { self.confirm_save = false; save = true; }
                    if ui.button("Opslaan annuleren").clicked() { self.confirm_save = false; }
                }
                egui::ScrollArea::both().show(ui, |ui| { ui.add(egui::TextEdit::multiline(&mut self.document.text).id(egui::Id::new(("editor-text", &self.document.path))).char_limit(LIMIT).code_editor().desired_width(f32::INFINITY)); });
            });
        });
        self.recovery.tick(&self.document, context);
        if !open {
            self.request_close(false);
        }
        if save && event.is_none() {
            event = Some(Event::Save(
                Box::new(self.document.clone()),
                self.save_as.then(|| PathBuf::from(&self.target)),
            ));
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_and_save_as_preserve_existing_files_and_unsaved_text() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("new.txt");
        let mut document = Document::new(path.clone());
        assert!(document.dirty());
        assert!(!path.exists());
        document.text = "draft".into();
        assert!(
            document
                .save(std::slice::from_ref(&root), &Control::default())
                .is_err()
        );
        assert!(!path.exists());
        let mut document = document.save(&[], &Control::default())?;
        assert!(!document.dirty());
        document.text = "edited".into();
        fs::write(&path, "external")?;
        assert!(document.save(&[], &Control::default()).is_err());
        let copy = root.join("copy.txt");
        let saved = document.save_as(&copy, &[], &Control::default())?;
        assert_eq!(saved.path, copy);
        assert!(!saved.dirty());
        assert_eq!(fs::read_to_string(&path)?, "external");
        assert_eq!(fs::read_to_string(&copy)?, "edited");
        assert!(document.save_as(&path, &[], &Control::default()).is_err());
        assert!(
            document
                .save_as(Path::new("relative.txt"), &[], &Control::default())
                .is_err()
        );
        let c = Control::default();
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(document.save_as(&root.join("cancelled"), &[], &c).is_err());
        assert!(!root.join("cancelled").exists());
        let empty = Document::new(root.join("empty.txt")).save(&[], &Control::default())?;
        assert!(!empty.dirty());
        assert_eq!(fs::metadata(empty.path)?.len(), 0);
        Ok(())
    }

    #[test]
    fn save_conflicts_protection_cancellation_and_close_guard() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("text.txt");
        fs::write(&path, "original\r\n")?;
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
        assert!(
            std::process::Command::new("/usr/bin/xattr")
                .args(["-w", "com.vernier.editor", "preserved"])
                .arg(&path)
                .status()?
                .success()
        );
        let mut doc = Document::load(&path, &[])?;
        doc.text = "edited\r\n".into();
        assert!(doc.dirty());
        let c = Control::default();
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(doc.save(&[], &c).is_err());
        assert_eq!(fs::read_to_string(&path)?, "original\r\n");
        assert!(
            doc.save(&[temp.path().canonicalize()?], &Control::default())
                .is_err()
        );
        let saved = doc.save(&[], &Control::default())?;
        assert!(!saved.dirty());
        assert_eq!(fs::read_to_string(&path)?, "edited\r\n");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o640);
        let xattr = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.vernier.editor"])
            .arg(&path)
            .output()?;
        assert!(xattr.status.success());
        assert_eq!(String::from_utf8_lossy(&xattr.stdout).trim(), "preserved");
        let mut clean = Editor::new(saved.clone());
        clean.request_close(true);
        assert!(matches!(
            clean.show(&egui::Context::default(), false),
            Some(Event::Close { quit: true })
        ));
        let mut changed = saved.clone();
        changed.text = "my unsaved changes".into();
        fs::write(&path, "external changes")?;
        assert!(changed.save(&[], &Control::default()).is_err());
        assert_eq!(fs::read_to_string(&path)?, "external changes");
        let mut editor = Editor::new(changed);
        editor.request_close(true);
        let context = egui::Context::default();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            assert!(editor.show(ctx, false).is_none());
        });
        assert!(editor.closing && editor.quit && editor.document.dirty());
        assert!(editor.document.text.contains("unsaved"));
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(Document::load(&link, &[]).is_err());
        fs::write(&path, b"binary\0")?;
        assert!(Document::load(&path, &[]).is_err());
        fs::write(&path, vec![b'x'; LIMIT + 1])?;
        assert!(Document::load(&path, &[]).is_err());
        fs::write(&path, "new text")?;
        let mut stale = Document::load(&path, &[])?;
        stale.text = "replacement".into();
        fs::rename(&path, temp.path().join("old"))?;
        fs::write(&path, "new text")?;
        assert!(stale.save(&[], &Control::default()).is_err());
        fs::hard_link(&path, temp.path().join("hardlink"))?;
        assert!(Document::load(&path, &[]).is_err());
        Ok(())
    }
}
