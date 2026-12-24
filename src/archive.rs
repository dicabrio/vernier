use crate::{
    operations::{Control, error, file_version},
    tools,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 32 * 1024 * 1024;
/// Browsing reads archives from disk or a private snapshot, never whole into memory.
const BROWSE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
#[derive(Clone)]
pub struct Source {
    pub path: PathBuf,
    pub(crate) version: crate::operations::FileVersion,
    pub(crate) password: Option<tools::ZipPassword>,
    pub(crate) display_path: PathBuf,
    pub(crate) encrypted_snapshot: bool,
    depth: usize,
    _temporary: Option<std::sync::Arc<tempfile::TempDir>>,
}
impl Source {
    pub(crate) fn temporary_root(&self) -> Option<&Path> {
        self._temporary.as_ref().map(|root| root.path())
    }
    pub(crate) fn can_replace_local(&self) -> bool {
        self.depth == 0 && self._temporary.is_none() && writable_format(&self.path)
    }
}
#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub(crate) directory: bool,
    pub(crate) index: usize,
    pub(crate) size: u64,
    pub(crate) encrypted: bool,
}
pub enum Event {
    Writeback(Box<crate::archive_writeback::Request>),
    Save(crate::archive_edit::Edit, Option<tools::ZipPassword>),
    CloseAll,
    Import,
    ImportSave,
    Preview(Entry),
    Extract(Vec<PathBuf>, String),
    Edit(
        crate::archive_edit::Edit,
        String,
        Option<tools::ZipPassword>,
    ),
}
pub struct Browser {
    pub source: Source,
    pub(crate) parent: Option<Box<Browser>>,
    pub(crate) parent_member: Option<PathBuf>,
    children: BTreeMap<PathBuf, Vec<Entry>>,
    current: PathBuf,
    filter: String,
    visible: Vec<usize>,
    selected: BTreeSet<PathBuf>,
    destination: String,
    encrypted: bool,
    password_input: zeroize::Zeroizing<String>,
    password_error: String,
    edit_name: String,
    replace_import: bool,
    edited_archive: String,
    edit_password: zeroize::Zeroizing<String>,
    edit_error: String,
}
pub fn writable_format(path: &Path) -> bool {
    supported(path) && !crate::rar_archive::supported(path)
}
pub fn supported(path: &Path) -> bool {
    crate::rar_archive::supported(path)
        || crate::tar_archive::supported(path)
        || crate::seven_archive::supported(path)
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

pub(crate) fn open(path: &Path) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > BROWSE_LIMIT {
        return Err(error(
            "Archiefbrowser vereist een gewoon archief van maximaal 4 GiB",
        ));
    }
    Ok(file)
}
pub(crate) fn name<R: Read>(entry: &zip::read::ZipFile<'_, R>) -> io::Result<PathBuf> {
    // The zip crate's own check stays the first gate; the shown name follows cm_SwitchArchiveEncoding.
    entry
        .enclosed_name()
        .ok_or_else(|| error("Onveilig archiefpad"))?;
    let text = crate::encoding::zip_name(entry.name_raw());
    let path: PathBuf = text.split('/').filter(|p| !p.is_empty()).collect();
    if path.as_os_str().is_empty()
        || text.starts_with('/')
        || text.len() > 4096
        || path.components().count() > 64
        || text.contains(['\\', ':'])
        || text.chars().any(char::is_control)
        || text.split('/').any(|p| p == ".." || p == ".")
        || entry.is_symlink()
        || ![0, 0o040000, 0o100000].contains(&(entry.unix_mode().unwrap_or(0) & 0o170000))
    {
        return Err(error(
            "Onveilig archiefpad, link, speciaal bestand of te diep pad",
        ));
    }
    // Use one key for explicit directory records (a/) and implicit parents (a).
    Ok(path.components().collect())
}
impl Browser {
    pub fn load(path: &Path, control: &Control) -> io::Result<Self> {
        control.check()?;
        let file = open(path)?;
        let version = file_version(&file.metadata()?);
        let (entries, encrypted) = if crate::rar_archive::supported(path) {
            (
                crate::rar_archive::inventory(path, version, control)?,
                false,
            )
        } else if crate::seven_archive::supported(path) {
            crate::seven_archive::inventory(path, version, control)?
        } else if crate::tar_archive::supported(path) {
            (
                crate::tar_archive::inventory(path, version, control)?,
                false,
            )
        } else {
            Self::zip_entries(&file, control)?
        };
        if version != file_version(&file.metadata()?)
            || version != file_version(&fs::symlink_metadata(path)?)
        {
            return Err(error("Archief gewijzigd tijdens inventariseren"));
        }
        Self::from_entries(path, version, entries, encrypted)
    }

    fn zip_entries(file: &fs::File, control: &Control) -> io::Result<(Vec<Entry>, bool)> {
        let mut archive =
            zip::ZipArchive::new(file.try_clone()?).map_err(|e| error(e.to_string()))?;
        if archive.len() > 100_000 {
            return Err(error("ZIP bevat meer dan 100.000 leden"));
        }
        let mut nodes: BTreeMap<String, Entry> = BTreeMap::new();
        let mut explicit = BTreeSet::new();
        let mut names = 0usize;
        let mut encrypted = false;
        for index in 0..archive.len() {
            control.check()?;
            let member = archive
                .by_index_raw(index)
                .map_err(|e| error(e.to_string()))?;
            encrypted |= member.encrypted();
            let mut path = name(&member)?;
            if !explicit.insert(path.to_string_lossy().to_lowercase()) {
                return Err(error("Dubbele archiefnaam"));
            }
            let mut directory = member.is_dir();
            while !path.as_os_str().is_empty() {
                let key = path.to_string_lossy().to_lowercase();
                if let Some(old) = nodes.get(&key) {
                    if old.path != path || !old.directory || !directory {
                        return Err(error("Conflicterende archiefnamen of bestand/map-conflict"));
                    }
                } else {
                    names += key.len();
                    if nodes.len() >= 100_000 || names > 8 * 1024 * 1024 {
                        return Err(error("ZIP-boom te groot (100.000 knopen / 8 MiB namen)"));
                    }
                    nodes.insert(
                        key,
                        Entry {
                            path: path.clone(),
                            directory,
                            index,
                            size: if directory { 0 } else { member.size() },
                            encrypted: !directory && member.encrypted(),
                        },
                    );
                }
                path.pop();
                directory = true;
            }
        }
        Ok((nodes.into_values().collect(), encrypted))
    }

    fn from_entries(
        path: &Path,
        version: crate::operations::FileVersion,
        entries: Vec<Entry>,
        encrypted: bool,
    ) -> io::Result<Self> {
        let mut children: BTreeMap<PathBuf, Vec<Entry>> = BTreeMap::new();
        children.insert(PathBuf::new(), vec![]);
        for entry in entries {
            if entry.directory {
                children.entry(entry.path.clone()).or_default();
            }
            children
                .entry(entry.path.parent().unwrap().to_path_buf())
                .or_default()
                .push(entry);
        }
        for rows in children.values_mut() {
            rows.sort_by(|a, b| {
                b.directory
                    .cmp(&a.directory)
                    .then_with(|| a.path.cmp(&b.path))
            });
        }
        let mut browser = Self {
            source: Source {
                path: path.to_path_buf(),
                version,
                password: None,
                display_path: path.to_path_buf(),
                encrypted_snapshot: false,
                depth: 0,
                _temporary: None,
            },
            parent: None,
            parent_member: None,
            children,
            current: PathBuf::new(),
            filter: String::new(),
            visible: vec![],
            selected: BTreeSet::new(),
            destination: "uitgepakt".into(),
            encrypted,
            password_input: zeroize::Zeroizing::new(String::new()),
            password_error: String::new(),
            edit_name: String::new(),
            replace_import: false,
            edited_archive: if crate::tar_archive::supported(path) {
                "bewerkt.tar.gz".into()
            } else {
                "bewerkt.zip".into()
            },
            edit_password: zeroize::Zeroizing::new(String::new()),
            edit_error: String::new(),
        };
        browser.refresh();
        Ok(browser)
    }
    fn apply_password(&mut self) {
        use zeroize::Zeroize;
        self.source.password = None;
        self.password_error.clear();
        match tools::ZipPassword::new(&self.password_input) {
            Ok(password) => self.source.password = Some(password),
            Err(error) => self.password_error = error.to_string(),
        }
        self.password_input.zeroize();
    }
    fn forget_password(&mut self) {
        use zeroize::Zeroize;
        self.source.password = None;
        self.password_input.zeroize();
        self.password_error.clear();
    }
    fn refresh(&mut self) {
        let filter = self.filter.to_lowercase();
        self.visible = self.children[&self.current]
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&filter)
            })
            .map(|(i, _)| i)
            .collect();
    }
    fn navigate(&mut self, path: PathBuf) {
        if self.children.contains_key(&path) {
            self.current = path;
            self.filter.clear();
            self.selected.clear();
            self.refresh();
        }
    }
    pub(crate) fn encrypted(&self) -> bool {
        self.encrypted
    }
    pub(crate) fn entries(&self) -> Vec<&Entry> {
        self.children.values().flatten().collect()
    }
    pub(crate) fn root_paths(&self) -> Vec<PathBuf> {
        self.children[Path::new("")]
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub(crate) fn can_save(&self) -> bool {
        if !writable_format(&self.source.path) {
            return false;
        }
        match &self.parent {
            Some(parent) => self.parent_member.is_some() && parent.can_save(),
            None => self.source.can_replace_local(),
        }
    }

    pub fn import_events(&mut self, locals: Vec<PathBuf>) -> Option<Event> {
        self.import_events_at(locals, false)
    }
    pub(crate) fn import_events_at(&mut self, locals: Vec<PathBuf>, saving: bool) -> Option<Event> {
        self.edit_event_at(
            crate::archive_edit::Edit::Import {
                locals,
                directory: self.current.clone(),
                replace: self.replace_import,
            },
            saving,
        )
    }

    pub(crate) fn import_target(&mut self) -> io::Result<crate::archive_relay::Target> {
        // Reuse output-name/key handling; real local sources arrive after staging.
        let Some(Event::Edit(
            crate::archive_edit::Edit::Import {
                directory, replace, ..
            },
            name,
            password,
        )) = self.import_events(Vec::new())
        else {
            return Err(error(
                "Controleer uitvoerformaat en sleutel in de DOELarchiefbrowser",
            ));
        };
        let mut outer = &*self;
        while let Some(parent) = outer.parent.as_deref() {
            outer = parent;
        }
        if outer.source._temporary.is_some() {
            return Err(error("Doelarchief mist een blijvende buitenste locatie"));
        }
        Ok(crate::archive_relay::Target {
            source: self.source.clone(),
            directory,
            replace,
            destination: crate::files::rename_target(&outer.source.path, &name)?,
            password,
        })
    }

    fn selection_edit(&mut self, rename: bool) -> Option<Event> {
        self.selection_edit_at(rename, false)
    }
    fn selection_edit_at(&mut self, rename: bool, saving: bool) -> Option<Event> {
        let Some(Event::Extract(paths, _)) = self.copy_event() else {
            return None;
        };
        if rename && paths.len() != 1 {
            self.edit_error = "Selecteer precies één item om te hernoemen".into();
            return None;
        }
        let edit = if rename {
            crate::archive_edit::Edit::Rename(paths[0].clone(), self.edit_name.clone())
        } else {
            crate::archive_edit::Edit::Omit(paths)
        };
        self.edit_event_at(edit, saving)
    }

    fn edit_event(&mut self, edit: crate::archive_edit::Edit) -> Option<Event> {
        self.edit_event_at(edit, false)
    }
    fn edit_event_at(&mut self, edit: crate::archive_edit::Edit, saving: bool) -> Option<Event> {
        use zeroize::Zeroize;
        self.edit_error.clear();
        if saving && !self.can_save() {
            self.edit_error = "Opslaan vereist een volledige ZIP/TAR/7z-keten naar een lokaal buitenarchief; geen RAR of losse tijdelijke bron".into();
            return None;
        }
        let password = if self.edit_password.is_empty() {
            self.source.password.clone()
        } else {
            match tools::ZipPassword::new(&self.edit_password) {
                Ok(password) => Some(password),
                Err(error) => {
                    self.edit_error = error.to_string();
                    self.edit_password.zeroize();
                    return None;
                }
            }
        };
        self.edit_password.zeroize();
        if ((self.encrypted
            || (self.source.encrypted_snapshot && !(saving && self.parent.is_some())))
            && password.is_none())
            || password
                .as_ref()
                .is_some_and(|p| p.text().chars().count() < 12)
        {
            self.edit_error = "Versleutelde uitvoer vereist minimaal 12 tekens; stel zo nodig een nieuwe uitvoersleutel in".into();
            return None;
        }
        let destination = if saving {
            &self.source.path
        } else {
            Path::new(&self.edited_archive)
        };
        if (crate::tar_archive::supported(destination)
            || crate::seven_archive::supported(destination))
            && password.is_some()
        {
            self.edit_error =
                "TAR/7z-uitvoer kent hier geen wachtwoord; kies .zip voor versleutelde uitvoer"
                    .into();
            return None;
        }
        if saving && self.parent.is_some() {
            match crate::archive_writeback::Request::new(self, edit, password) {
                Ok(request) => Some(Event::Writeback(Box::new(request))),
                Err(error) => {
                    self.edit_error = error.to_string();
                    None
                }
            }
        } else if saving {
            Some(Event::Save(edit, password))
        } else {
            Some(Event::Edit(edit, self.edited_archive.clone(), password))
        }
    }

    pub(crate) fn select_visible(&mut self) {
        self.selected = self
            .visible
            .iter()
            .map(|&i| self.children[&self.current][i].path.clone())
            .collect();
    }

    pub fn copy_event(&self) -> Option<Event> {
        let paths: Vec<_> = self
            .visible
            .iter()
            .map(|&i| &self.children[&self.current][i].path)
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect();
        (!paths.is_empty()).then(|| Event::Extract(paths, self.destination.clone()))
    }

    pub fn show(
        &mut self,
        ui: &mut eframe::egui::Ui,
        enabled: bool,
        typing: &mut bool,
    ) -> (bool, Option<Event>) {
        use eframe::egui;
        let mut open = true;
        let mut chosen = None;
        let mut navigate = None;
        let mut close_all = false;
        ui.horizontal_wrapped(|ui| {
            ui.heading(if crate::rar_archive::supported(&self.source.path) {
                "RAR/ISO/CAB/LHA/XAR/CPIO/gz/bz2/xz — alleen-lezen"
            } else if crate::seven_archive::supported(&self.source.path) {
                "7z — archiefbrowser"
            } else if crate::tar_archive::supported(&self.source.path) {
                "TAR — archiefbrowser"
            } else {
                "ZIP — archiefbrowser"
            });
            if ui
                .button(if self.source.depth == 0 {
                    "Terug naar lokale map"
                } else {
                    "Terug naar bovenliggend archief"
                })
                .clicked()
            {
                open = false;
            }
            if self.source.depth > 0 && ui.button("Deze archiefketen sluiten").clicked() {
                close_all = true;
            }
        });
        if close_all {
            return (true, Some(Event::CloseAll));
        }
        let body_height = ui.available_height();
        egui::ScrollArea::vertical().id_salt("browser-body").auto_shrink([false, false]).show(ui, |ui| {
            let content_top = ui.cursor().top();
            if !enabled { ui.disable(); }
            ui.label(self.source.display_path.to_string_lossy());
            if self.source.depth > 0 { ui.small(format!("Genest niveau {}/4: private, onversleutelde momentopname; geen terugschrijven. Bovenliggende archieven/sleutels blijven bewaard voor Terug. Sluiten is geen secure erase.", self.source.depth)); }
            if crate::rar_archive::supported(&self.source.path) { ui.small("Native macOS-lezer (libarchive/gzip in sandbox) via private TAR, volledige controle bij elke actie; 4 GiB input (private momentopname, conversie max. 10 min), 512 MiB/lid, 4 GiB inhoud. RAR4/RAR5, ISO, CAB, LHA, XAR/PKG, CPIO en gz/bz2/xz/lzma. Geen wachtwoorden, RAR-volumes, solid RAR4, links of uitvoer in deze formaten; geen totale geheugenlimiet."); }
            if crate::tar_archive::supported(&self.source.path) { ui.small("TAR leest bij openen, preview en uitpakken de hele stroom (maximaal 4 GiB inhoud); ook niet-geselecteerde leden worden gevalideerd. Geen inhoudschecksum voor kale TAR."); }
            if self.encrypted {
                ui.small("Versleutelde ZIP/7z: namen zijn zichtbaar. Stel een wachtwoord in voor previews/selectie-extractie. Alleen gekozen leden worden inhoudelijk gecontroleerd.");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Wachtwoord:");
                    let mut field = egui::TextEdit::singleline(&mut *self.password_input).password(true).char_limit(1024).show(ui);
                    *typing |= field.response.has_focus() || field.response.lost_focus();
                    field.state.clear_undoer(); field.state.store(ui.ctx(), field.response.id);
                    if ui.button("Wachtwoord toepassen").clicked() { self.apply_password(); }
                    if ui.button("Wachtwoord vergeten").clicked() { self.forget_password(); }
                });
                if self.source.password.is_some() { ui.small("Wachtwoord ingesteld; controle volgt bij lezen. Niet opgeslagen, vrijgegeven bij sluiten (lopende taken kunnen nog een kopie bezitten)."); }
                if !self.password_error.is_empty() { ui.colored_label(egui::Color32::LIGHT_RED, &self.password_error); }
                ui.small("Preview gebruikt tijdelijk onversleutelde schijfopslag. Opruimen is geen secure erase. Geen garantie tegen geheugen-/swapkopieën.");
            }
            if crate::seven_archive::supported(&self.source.path) { ui.small("7z: elke leesactie decodeert alles via private TAR-opslag (tot 4 GiB + 128 MiB), ook bij previews. Headerbudget 1 MiB, decoderbudget 64 MiB per coder, één thread; geen totaalproceslimiet. AES-7z lezen met wachtwoord (geen versleutelde namen); de 7z-bibliotheek wist het wachtwoord niet uit het geheugen. Nieuwe 7z-kopie: LZMA2, maximaal 32 MiB uitvoer, geen metadata-backup."); }
            ui.small("Bladeren/uitpakken verandert het bronarchief niet; rechtstreeks opslaan vraagt apart bevestiging. Niets wordt uitgevoerd. Kies een map om te navigeren, een ondersteund archief om genest te openen, ander bestand voor tekst/hex/beeld. Maximaal 32 MiB uitgepakt per geopend lid; vier geneste niveaus.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Archiefwortel").clicked() { navigate = Some(PathBuf::new()); }
                if ui.add_enabled(!self.current.as_os_str().is_empty(), egui::Button::new("Omhoog")).clicked() { navigate = Some(self.current.parent().unwrap().to_path_buf()); }
                ui.label(format!("/{}", self.current.display()));
            });
            ui.horizontal_wrapped(|ui| { ui.label("Filter:"); let response = ui.text_edit_singleline(&mut self.filter); *typing |= response.has_focus() || response.lost_focus(); if response.changed() { self.selected.clear(); self.refresh(); } });
            ui.label(format!("{} items · {} geselecteerd", self.visible.len(), self.selected.len()));
            ui.horizontal_wrapped(|ui| { if ui.button("Alles selecteren").clicked() { self.select_visible(); }
                if ui.button("Selectie wissen").clicked() { self.selected.clear(); } });
            ui.horizontal_wrapped(|ui| { ui.label("Nieuwe doelmap in andere paneel:"); let response = ui.text_edit_singleline(&mut self.destination); *typing |= response.has_focus() || response.lost_focus(); if ui.add_enabled(enabled && !self.selected.is_empty(), egui::Button::new("Selectie uitpakken…")).clicked() { chosen = self.copy_event(); } });
            ui.small("Na bevestiging: geselecteerde bestanden/mappen met hun archiefpaden naar een nieuwe map; nooit overschrijven. Archief blijft ongewijzigd.");
                ui.collapsing("Archief bewerken / omzetten / opslaan…", |ui| {
                    ui.small("Nieuwe-kopieacties houden de bron intact; rechtstreeks opslaan is een afzonderlijke actie onderaan. Volledig uitpakken en opnieuw comprimeren; geen behoud van oorspronkelijke metadata/compressie. Tijdelijk tot 4 GiB plaintext plus maximaal 512 MiB importsnapshot en uitvoer. Alle versleutelde leden moeten met de bronsleutel leesbaar zijn.");
                    ui.horizontal_wrapped(|ui| { ui.label("Nieuw archief (.zip/.tar/.tar.gz/.tgz/.7z):"); let response = ui.text_edit_singleline(&mut self.edited_archive); *typing |= response.has_focus() || response.lost_focus(); });
                    ui.horizontal_wrapped(|ui| { ui.label("Nieuwe naam voor één geselecteerd item:"); let response = ui.text_edit_singleline(&mut self.edit_name); *typing |= response.has_focus() || response.lost_focus(); });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Nieuwe ZIP-sleutel (leeg = ingestelde bronsleutel):");
                        let mut field = egui::TextEdit::singleline(&mut *self.edit_password).password(true).char_limit(1024).show(ui);
                        *typing |= field.response.has_focus() || field.response.lost_focus(); field.state.clear_undoer(); field.state.store(ui.ctx(), field.response.id);
                    });
                    ui.small("Geen ingestelde sleutel = onversleuteld, uitsluitend bij een onversleutelde bron zonder versleutelde bovenliggende leden. Versleutelde uitvoer gebruikt AES-256 en minimaal 12 tekens; alle bestanden met dezelfde sleutel.");
                    ui.checkbox(&mut self.replace_import, "Gelijknamig bestand vervangen bij import (geen map; kopie/opslaan vraagt bevestiging)");
                    if ui.button("Lokale selectie toevoegen aan huidige archiefmap…").clicked() { chosen = Some(Event::Import); }
                    ui.small("Bestanden/mappen recursief; 10.000 items, 512 MiB/bestand, 4 GiB inhoud. Gelijke mappen samenvoegen, geen typewissels. F5 gebruikt dezelfde instellingen; bronarchief blijft intact. Vanuit een andere browser: instellen in deze DOELbrowser; nieuwe kopie naast het buitenste doelarchief, niet in een verborgen lokaal paneel.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(self.selected.len() == 1 && !self.edit_name.is_empty(), egui::Button::new("Nieuw archief met hernoemd item…")).clicked() { chosen = self.selection_edit(true); }
                        if ui.add_enabled(!self.selected.is_empty(), egui::Button::new("Nieuw archief zonder selectie…")).clicked() { chosen = self.selection_edit(false); }
                        if ui.button("Hele archief omzetten / opnieuw bewaren…").clicked() { chosen = self.edit_event(crate::archive_edit::Edit::Convert); }
                    });
                    ui.separator();
                    ui.label("Op bronlocatie opslaan met herstelkopie (zelfde formaat):");
                    ui.colored_label(egui::Color32::YELLOW, "VERVANGT het lokale bronarchief na bevestiging. Oude versie blijft in een aparte herstelmap ernaast; kan plaintext zijn. Bij geneste archieven worden alle ouders herbouwd en het BUITENSTE archief vervangen, met bestaande oudersleutels. Geen automatisch herstel of secure erase. Elk niveau maximaal 32 MiB; sluit/heropen de HELE keten na opslaan.");
                    ui.add_enabled_ui(self.can_save(), |ui| { ui.horizontal_wrapped(|ui| {
                        if ui.button("Lokale selectie importeren en opslaan op bronlocatie…").clicked() { chosen = Some(Event::ImportSave); }
                        if ui.add_enabled(self.selected.len() == 1 && !self.edit_name.is_empty(), egui::Button::new("Hernoemen en opslaan op bronlocatie…")).clicked() { chosen = self.selection_edit_at(true, true); }
                        if ui.add_enabled(!self.selected.is_empty(), egui::Button::new("Selectie weglaten en opslaan op bronlocatie…")).clicked() { chosen = self.selection_edit_at(false, true); }
                        if ui.button("Op bronlocatie hercoderen / sleutel wijzigen…").clicked() { chosen = self.edit_event_at(crate::archive_edit::Edit::Convert, true); }
                    }); });
                    if !self.edit_error.is_empty() { ui.colored_label(egui::Color32::LIGHT_RED, &self.edit_error); }
                });
            egui::ScrollArea::vertical().id_salt("browser-rows").max_height((body_height - (ui.cursor().top() - content_top)).max(120.0)).auto_shrink([false, false]).show_rows(ui, 24.0, self.visible.len(), |ui, range| {
                for row in range {
                    let entry = &self.children[&self.current][self.visible[row]];
                    let label = format!("{} {}{}", if entry.directory { "▸" } else if entry.encrypted { "[versleuteld]" } else { "" }, entry.path.file_name().unwrap().to_string_lossy(), if entry.directory { String::new() } else { format!(" — {} bytes", entry.size) });
                    ui.horizontal(|ui| {
                        let mut selected = self.selected.contains(&entry.path);
                        let checkbox = ui.checkbox(&mut selected, "").on_hover_text(format!("Selecteer {}", entry.path.display()));
                        checkbox.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), selected, format!("Selecteer {}", entry.path.display())));
                        if checkbox.changed() { if selected { self.selected.insert(entry.path.clone()); } else { self.selected.remove(&entry.path); } }
                        if ui.add_enabled(enabled, egui::Button::new(label).truncate()).on_hover_text(entry.path.to_string_lossy()).clicked() {
                            if entry.directory { navigate = Some(entry.path.clone()); } else { chosen = Some(Event::Preview(entry.clone())); }
                        }
                    });
                }
            });
        });
        if !open {
            self.forget_password();
            return (false, None);
        }
        if let Some(path) = navigate {
            self.navigate(path);
        }
        (open, chosen)
    }
}
pub fn preview(source: &Source, entry: &Entry, control: &Control) -> io::Result<tools::View> {
    let (_temporary, path) = materialize(source, entry, control)?;
    tools::view(&path)
}

pub fn nested(source: &Source, entry: &Entry, control: &Control) -> io::Result<Browser> {
    control.check()?;
    if source.depth >= 4 || !supported(&entry.path) {
        return Err(error("Maximaal vier geneste archiefniveaus"));
    }
    let (temporary, path) = materialize(source, entry, control)?;
    let mut browser = Browser::load(&path, control)?;
    browser.source.display_path = PathBuf::from(format!(
        "{} !/ {}",
        source.display_path.display(),
        entry.path.display()
    ));
    browser.source.depth = source.depth + 1;
    browser.parent_member = Some(entry.path.clone());
    browser.source.encrypted_snapshot = source.encrypted_snapshot || entry.encrypted;
    browser.source._temporary = Some(std::sync::Arc::new(temporary));
    control.check()?;
    Ok(browser)
}

/// Several members at once: one decode pass for TAR/7z/RAR-route archives, per member for ZIP.
pub(crate) fn materialize_many(
    source: &Source,
    entries: &[&Entry],
    control: &Control,
) -> io::Result<(Vec<tempfile::TempDir>, Vec<PathBuf>)> {
    if entries.is_empty() {
        return Ok((vec![], vec![]));
    }
    let batched = crate::rar_archive::supported(&source.path)
        || crate::seven_archive::supported(&source.path)
        || crate::tar_archive::supported(&source.path);
    if !batched {
        let mut temps = vec![];
        let mut paths = vec![];
        for entry in entries {
            let (temp, path) = materialize(source, entry, control)?;
            temps.push(temp);
            paths.push(path);
        }
        return Ok((temps, paths));
    }
    if entries.iter().any(|e| e.directory || e.size > LIMIT) {
        return Err(error("Ongeldig lid of groter dan 32 MiB"));
    }
    let temp = tempfile::Builder::new().permissions(fs::Permissions::from_mode(0o700)).tempdir()?;
    let destination = temp.path().join("members");
    let wanted: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
    if crate::rar_archive::supported(&source.path) {
        crate::rar_archive::extract_selected(source, &wanted, &destination, &[], control, LIMIT)?;
    } else if crate::seven_archive::supported(&source.path) {
        crate::seven_archive::extract_selected(source, &wanted, &destination, &[], control, LIMIT)?;
    } else {
        crate::tar_archive::extract_selected(source, &wanted, &destination, &[], control, LIMIT)?;
    }
    let paths = wanted.iter().map(|p| destination.join(p)).collect();
    Ok((vec![temp], paths))
}

pub(crate) fn materialize(
    source: &Source,
    entry: &Entry,
    control: &Control,
) -> io::Result<(tempfile::TempDir, PathBuf)> {
    control.check()?;
    let file = open(&source.path)?;
    if file_version(&file.metadata()?) != source.version {
        return Err(error(
            "Archief gewijzigd; sluit en open de archiefbrowser opnieuw",
        ));
    }
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    if crate::rar_archive::supported(&source.path) {
        if entry.directory || entry.size > LIMIT {
            return Err(error("Ongeldig voorbeeld of groter dan 32 MiB"));
        }
        let destination = temp.path().join("preview");
        crate::rar_archive::extract_selected(
            source,
            std::slice::from_ref(&entry.path),
            &destination,
            &[],
            control,
            LIMIT,
        )?;
        return Ok((temp, destination.join(&entry.path)));
    }
    if crate::seven_archive::supported(&source.path) {
        if entry.directory || entry.size > LIMIT {
            return Err(error("Ongeldig 7z-voorbeeld of groter dan 32 MiB"));
        }
        let destination = temp.path().join("preview");
        crate::seven_archive::extract_selected(
            source,
            std::slice::from_ref(&entry.path),
            &destination,
            &[],
            control,
            LIMIT,
        )?;
        return Ok((temp, destination.join(&entry.path)));
    }
    if crate::tar_archive::supported(&source.path) {
        // ponytail: reuse the bounded full scan; add a seek index only if large TAR previews need it.
        if entry.directory || entry.size > LIMIT {
            return Err(error("Ongeldig TAR-voorbeeld of groter dan 32 MiB"));
        }
        let destination = temp.path().join("preview");
        crate::tar_archive::extract_selected(
            source,
            std::slice::from_ref(&entry.path),
            &destination,
            &[],
            control,
            LIMIT,
        )?;
        control.check()?;
        return Ok((temp, destination.join(&entry.path)));
    }
    let mut archive = zip::ZipArchive::new(file.try_clone()?).map_err(|e| error(e.to_string()))?;
    let mut member = match &source.password {
        Some(password) => archive.by_index_decrypt(entry.index, password.text().as_bytes()),
        None => archive.by_index(entry.index),
    }
    .map_err(|e| error(e.to_string()))?;
    if name(&member)? != entry.path || member.is_dir() || member.size() > LIMIT {
        return Err(error("Ongeldig archieflid of groter dan 32 MiB"));
    }
    let path = temp.path().join(
        entry
            .path
            .file_name()
            .ok_or_else(|| error("Geen archiefbestandsnaam"))?,
    );
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        control.check()?;
        let n = member.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > LIMIT {
            return Err(error("Uitgepakt voorbeeld groter dan 32 MiB"));
        }
        output.write_all(&buffer[..n])?;
    }
    tools::zip_encryption_complete(&member, &file)?;
    drop(output);
    if total != member.size()
        || file_version(&file.metadata()?) != source.version
        || file_version(&fs::symlink_metadata(&source.path)?) != source.version
    {
        return Err(error("Archief gewijzigd of onjuiste lidgrootte"));
    }
    control.check()?;
    Ok((temp, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_names_without_utf8_flag_follow_the_chosen_code_page() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let source = temp.path().join("xA.txt");
        fs::write(&source, "inhoud")?;
        let path = temp.path().join("oem.zip");
        tools::zip_create(std::slice::from_ref(&source), &path, &[], &c, None)?;
        // Turn the ASCII name into the single OEM byte 0x82 (CP437 'é', Windows-1252 '‚') in both headers.
        let mut bytes = fs::read(&path)?;
        let positions: Vec<usize> = bytes.windows(6).enumerate().filter(|(_, w)| *w == b"xA.txt").map(|(i, _)| i + 1).collect();
        assert_eq!(positions.len(), 2);
        for i in positions {
            bytes[i] = 0x82;
        }
        fs::write(&path, bytes)?;
        let names = |browser: &Browser| browser.entries().iter().map(|e| e.path.display().to_string()).collect::<Vec<_>>();
        // Other tests reset the process-wide choice to CP437 (index 0); only that one is used here.
        let browser = Browser::load(&path, &c)?;
        assert_eq!(names(&browser), vec!["xé.txt"]);
        let entry = browser.entries()[0].clone();
        let tools::View::Text(text) = preview(&browser.source, &entry, &c)? else { panic!("tekst verwacht") };
        assert!(text.contains("inhoud"), "uitpakken vindt het lid onder dezelfde naam");
        use crate::encoding::{Encoding, zip_name_with};
        assert_eq!(zip_name_with(b"x\x82.txt", Encoding::Windows1252), "x\u{201a}.txt");
        assert_eq!(zip_name_with(b"x\x82.txt", Encoding::Cp850), "xé.txt");
        assert_eq!(zip_name_with(b"x\x82.txt", Encoding::Latin1), "x\u{fffd}.txt");
        assert_eq!(zip_name_with("é.txt".as_bytes(), Encoding::Cp437), "é.txt");
        Ok(())
    }

    #[test]
    fn f5_multi_import_confirms_frozen_selection_and_directory() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let local_dir = temp.path().join("local");
        fs::create_dir(&local_dir)?;
        let folder = local_dir.join("tree");
        fs::create_dir(&folder)?;
        fs::write(folder.join("leaf"), "data")?;
        fs::write(local_dir.join("extra"), "extra")?;
        let old = temp.path().join("archive-dir");
        fs::create_dir(&old)?;
        let path = temp.path().join("source.zip");
        tools::zip_create(&[old], &path, &[], &c, None)?;
        for side in [0, 1] {
            let mut app = crate::App::new(local_dir.clone(), false);
            for panel in &mut app.panels {
                panel.wait();
                panel.select_all();
            }
            let mut browser = Browser::load(&path, &c)?;
            browser.current = "archive-dir".into();
            browser.refresh();
            app.archive = Some(browser);
            app.browser_side = side;
            app.active = 1 - side;
            let ctx = eframe::egui::Context::default();
            let _ = ctx.run(
                eframe::egui::RawInput {
                    events: vec![eframe::egui::Event::Key {
                        key: eframe::egui::Key::F5,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
                |ctx| app.shortcuts(ctx),
            );
            let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
                panic!("multi import confirmation: {}", app.status);
            };
            let crate::work::Work::ArchiveEdit(
                _,
                crate::archive_edit::Edit::Import {
                    locals,
                    directory,
                    replace,
                },
                destination,
                _,
            ) = &work
            else {
                panic!("multi import work");
            };
            assert_eq!(locals.len(), 2);
            assert_eq!(directory, Path::new("archive-dir"));
            assert!(!replace);
            assert!(summary.contains("2 lokale"));
            assert!(!destination.exists());
            assert!(app.pending.is_none());
            let destination = destination.clone();
            app.archive.as_mut().unwrap().current = PathBuf::new();
            crate::work::run(work, &[], &c)?;
            let browser = Browser::load(&destination, &c)?;
            assert!(
                browser
                    .entries()
                    .iter()
                    .any(|e| e.path == Path::new("archive-dir/tree/leaf"))
            );
            assert!(
                browser
                    .entries()
                    .iter()
                    .any(|e| e.path == Path::new("archive-dir/extra"))
            );
            fs::remove_file(destination)?;
        }
        Ok(())
    }

    #[test]
    fn local_f5_import_is_confirmed_for_either_browser_side() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let local_dir = temp.path().join("local");
        fs::create_dir(&local_dir)?;
        let local = local_dir.join("incoming.txt");
        fs::write(&local, "imported")?;
        let old = temp.path().join("old.txt");
        fs::write(&old, "old")?;
        let path = temp.path().join("archive.zip");
        tools::zip_create(&[old], &path, &[], &c, None)?;
        for side in [0, 1] {
            let mut app = crate::App::new(local_dir.clone(), false);
            for panel in &mut app.panels {
                panel.wait();
                panel.select_step(true);
            }
            app.archive = Some(Browser::load(&path, &c)?);
            app.browser_side = side;
            app.active = 1 - side;
            let ctx = eframe::egui::Context::default();
            let _ = ctx.run(
                eframe::egui::RawInput {
                    events: vec![eframe::egui::Event::Key {
                        key: eframe::egui::Key::F5,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
                |ctx| app.shortcuts(ctx),
            );
            let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
                panic!("F5 import must require confirmation: {}", app.status);
            };
            let crate::work::Work::ArchiveEdit(
                _,
                crate::archive_edit::Edit::Import {
                    locals: selected,
                    directory,
                    replace,
                },
                destination,
                _,
            ) = &work
            else {
                panic!("import work");
            };
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].canonicalize()?, local.canonicalize()?);
            assert!(directory.as_os_str().is_empty());
            assert!(!replace);
            assert!(summary.contains("Bronnen behouden"));
            assert!(!destination.exists());
            assert!(app.pending.is_none());
            let destination = destination.clone();
            crate::work::run(work, &[], &c)?;
            assert!(
                Browser::load(&destination, &c)?
                    .entries()
                    .iter()
                    .any(|e| e.path == Path::new("incoming.txt"))
            );
            fs::remove_file(destination)?;
            assert_eq!(fs::read(&local)?, b"imported");
        }
        Ok(())
    }

    #[test]
    fn tar_edit_and_conversion_ui_require_confirmation_without_selection() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let payload = temp.path().join("file.txt");
        fs::write(&payload, "fixture")?;
        let c = Control::default();
        for suffix in ["tar", "tar.gz", "tgz"] {
            let path = temp.path().join(format!("source.{suffix}"));
            crate::tar_archive::create(std::slice::from_ref(&payload), &path, &[], &c)?;
            let mut browser = Browser::load(&path, &c)?;
            assert!(browser.selected.is_empty());
            assert_eq!(browser.edited_archive, "bewerkt.tar.gz");
            browser.edited_archive = "converted.zip".into();
            let event = browser
                .edit_event(crate::archive_edit::Edit::Convert)
                .expect("conversion without selection");
            let mut app = crate::App::new(temp.path().into(), false);
            for panel in &mut app.panels {
                panel.wait();
            }
            app.archive = Some(browser);
            app.browser_side = 1;
            app.active = 0;
            let ctx = eframe::egui::Context::default();
            app.show_tools(&ctx, None, Some((true, Some(event))));
            let Some(crate::Dialog::Execute {
                work:
                    crate::work::Work::ArchiveEdit(
                        source,
                        crate::archive_edit::Edit::Convert,
                        destination,
                        password,
                    ),
                summary,
            }) = app.dialog.take()
            else {
                panic!("conversion confirmation");
            };
            assert_eq!(source.path, path);
            assert_eq!(destination, app.panels[0].directory.join("converted.zip"));
            assert!(password.is_none());
            assert!(summary.contains("NIEUW ARCHIEF"));
            assert!(!destination.exists());
            assert!(app.pending.is_none());
            let browser = app.archive.as_mut().unwrap();
            browser.selected.insert("file.txt".into());
            browser.edit_name = "renamed.txt".into();
            assert!(matches!(
                browser.selection_edit(true),
                Some(Event::Edit(crate::archive_edit::Edit::Rename(_, _), _, _))
            ));
        }
        Ok(())
    }

    #[test]
    fn nested_writeback_ui_confirms_outer_source_on_both_sides_without_plaintext_downgrade()
    -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let item = temp.path().join("item.txt");
        fs::write(&item, b"nested UI")?;
        let inner = temp.path().join("inner.tar");
        crate::tar_archive::create(&[item], &inner, &[], &c)?;
        let root = temp.path().join("outer.zip");
        let key = tools::ZipPassword::new("outer UI fixture key")?;
        tools::zip_create(&[inner], &root, &[], &c, Some(&key))?;
        let original = fs::read(&root)?;
        for side in [0, 1] {
            let mut parent = Browser::load(&root, &c)?;
            parent.source.password = Some(key.clone());
            let entry = parent
                .entries()
                .into_iter()
                .find(|e| e.path == Path::new("inner.tar"))
                .unwrap()
                .clone();
            let mut child = nested(&parent.source, &entry, &c)?;
            child.parent = Some(Box::new(parent));
            let snapshot = child.source.path.clone();
            assert!(child.source.encrypted_snapshot);
            assert!(
                child
                    .edit_event(crate::archive_edit::Edit::Convert)
                    .is_none()
            );
            let event = child
                .edit_event_at(crate::archive_edit::Edit::Convert, true)
                .expect("nested save event");
            let mut app = crate::App::new(temp.path().into(), false);
            app.archive = Some(child);
            app.other_archive = Some(Browser::load(&root, &c)?);
            app.browser_side = side;
            app.active = side;
            app.show_tools(
                &eframe::egui::Context::default(),
                None,
                Some((true, Some(event))),
            );
            let Some(crate::Dialog::Execute {
                work: crate::work::Work::ArchiveWriteback(request),
                summary,
            }) = app.dialog.take()
            else {
                panic!("writeback confirmation")
            };
            assert!(summary.contains("GENEST ARCHIEF TERUGSCHRIJVEN"));
            assert!(summary.contains(&root.display().to_string()));
            assert!(!summary.contains(key.text()));
            assert!(app.pending.is_none());
            assert_eq!(fs::read(&root)?, original);
            app.archive = None;
            assert!(snapshot.exists());
            drop(request);
            assert!(!snapshot.exists());
        }
        Ok(())
    }

    #[test]
    fn save_ui_pins_source_with_two_browsers_and_requires_confirmation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let item = temp.path().join("item.txt");
        fs::write(&item, b"fixture")?;
        let source = temp.path().join("source.zip");
        let other = temp.path().join("other.zip");
        let c = Control::default();
        for path in [&source, &other] {
            tools::zip_create(std::slice::from_ref(&item), path, &[], &c, None)?;
        }
        let original = fs::read(&source)?;
        for side in [0, 1] {
            let mut browser = Browser::load(&source, &c)?;
            browser.selected.insert("item.txt".into());
            browser.edit_name = "renamed.txt".into();
            browser.edited_archive = "irrelevant.tar".into();
            browser.edit_password.push_str("public test output key");
            let event = browser.selection_edit_at(true, true).expect("save event");
            assert!(browser.edit_password.is_empty());
            let mut app = crate::App::new(temp.path().into(), false);
            app.archive = Some(browser);
            app.other_archive = Some(Browser::load(&other, &c)?);
            app.browser_side = side;
            app.active = side;
            app.show_tools(
                &eframe::egui::Context::default(),
                None,
                Some((true, Some(event))),
            );
            let Some(crate::Dialog::Execute {
                work: crate::work::Work::ArchiveSave(saved, _, key),
                summary,
            }) = app.dialog.take()
            else {
                panic!("save confirmation")
            };
            assert_eq!(saved.path, source);
            assert!(key.is_some());
            assert!(summary.contains("OP BRONLOCATIE"));
            assert!(!summary.contains("public test output key"));
            assert!(app.pending.is_none());
            assert_eq!(fs::read(&source)?, original);
            assert_eq!(fs::read(&other)?, original);
            app.show_tools(
                &eframe::egui::Context::default(),
                None,
                Some((true, Some(Event::ImportSave))),
            );
            assert!(app.dialog.is_none());
            assert!(app.status.contains("zichtbaar lokaal"));
            app.other_archive = None;
            let incoming = temp.path().join(format!("incoming-{side}"));
            fs::create_dir(&incoming)?;
            let imported = incoming.join("extra.txt");
            fs::write(&imported, b"import")?;
            app.panels[1 - side].navigate(incoming);
            app.panels[1 - side].wait();
            app.panels[1 - side].select_all();
            app.show_tools(
                &eframe::egui::Context::default(),
                None,
                Some((true, Some(Event::ImportSave))),
            );
            let Some(crate::Dialog::Execute {
                work:
                    crate::work::Work::ArchiveSave(
                        saved,
                        crate::archive_edit::Edit::Import { locals, .. },
                        _,
                    ),
                ..
            }) = app.dialog.take()
            else {
                panic!("import/save confirmation")
            };
            assert_eq!(saved.path, source);
            assert_eq!(locals, vec![imported.canonicalize()?]);
            assert!(app.pending.is_none());
            assert_eq!(fs::read(&source)?, original);
        }
        Ok(())
    }

    #[test]
    fn edit_ui_requires_confirmation_and_clears_output_key() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("file.txt");
        fs::write(&file, "fixture")?;
        let path = temp.path().join("source.zip");
        tools::zip_create(&[file], &path, &[], &Control::default(), None)?;
        let original = fs::read(&path)?;
        for side in [0, 1] {
            let mut browser = Browser::load(&path, &Control::default())?;
            browser.selected.insert("file.txt".into());
            browser.edit_name = "new.txt".into();
            browser
                .edit_password
                .push_str("new output fixture password");
            let event = browser.selection_edit(true).expect("edit event");
            assert!(browser.edit_password.is_empty());
            let mut app = crate::App::new(temp.path().into(), false);
            for panel in &mut app.panels {
                panel.wait();
            }
            app.archive = Some(browser);
            app.browser_side = side;
            app.active = 1 - side;
            app.show_tools(
                &eframe::egui::Context::default(),
                None,
                Some((true, Some(event))),
            );
            let Some(crate::Dialog::Execute {
                work: crate::work::Work::ArchiveEdit(source, _, destination, password),
                summary,
            }) = app.dialog.take()
            else {
                panic!("confirmation");
            };
            assert_eq!(source.path, path);
            assert_eq!(
                destination,
                app.panels[1 - side].directory.join("bewerkt.zip")
            );
            assert!(password.is_some());
            assert!(!summary.contains("new output fixture password"));
            assert!(!destination.exists());
            assert!(app.pending.is_none());
        }
        assert_eq!(fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn browser_text_focus_suppresses_f5_and_mouse_keeps_source_side() -> io::Result<()> {
        use eframe::egui;
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("file.txt");
        fs::write(&source, "fixture")?;
        let path = temp.path().join("archive.zip");
        tools::zip_create(&[source], &path, &[], &Control::default(), None)?;
        let mut app = crate::App::new(temp.path().into(), false);
        for panel in &mut app.panels {
            panel.wait();
        }
        let mut browser = Browser::load(&path, &Control::default())?;
        browser.selected.insert("file.txt".into());
        app.archive = Some(browser);
        app.browser_side = 0;
        app.active = 1;
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| app.draw(ctx));
        let filter = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text)
                    if text.galley.text() == "Filter:" && text.pos.x < 600.0 =>
                {
                    Some(
                        text.pos
                            + egui::vec2(text.galley.size().x + 40.0, text.galley.size().y * 0.5),
                    )
                }
                _ => None,
            })
            .expect("browser filter");
        let click = |pos| egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(click(filter), |ctx| app.draw(ctx));
        assert!(app.typing);
        assert_eq!(app.active, 0);
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F5,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        );
        assert!(app.dialog.is_none());
        assert!(app.pending.is_none());
        let _ = ctx.run(click(egui::pos2(1100.0, 550.0)), |ctx| app.draw(ctx));
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.draw(ctx));
        assert_eq!(
            app.active, 1,
            "stale browser field focus must not override a local-pane click"
        );
        Ok(())
    }

    #[test]
    fn f5_archive_uses_visible_selection_and_never_hidden_local_source() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("file.txt");
        fs::write(&source, "fixture")?;
        let ctx = eframe::egui::Context::default();
        let key = |app: &mut crate::App, key, modifiers| {
            let _ = ctx.run(
                eframe::egui::RawInput {
                    modifiers,
                    events: vec![eframe::egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ctx| app.shortcuts(ctx),
            );
        };
        for suffix in ["zip", "tgz"] {
            let path = temp.path().join(format!("archive.{suffix}"));
            if suffix == "zip" {
                tools::zip_create(
                    std::slice::from_ref(&source),
                    &path,
                    &[],
                    &Control::default(),
                    None,
                )?;
            } else {
                crate::tar_archive::create(
                    std::slice::from_ref(&source),
                    &path,
                    &[],
                    &Control::default(),
                )?;
            }
            for side in [0, 1] {
                let mut app = crate::App::new(temp.path().into(), false);
                for panel in &mut app.panels {
                    panel.wait();
                }
                let mut browser = Browser::load(&path, &Control::default())?;
                browser.selected.insert("file.txt".into());
                app.archive = Some(browser);
                app.browser_side = side;
                app.active = side;
                key(
                    &mut app,
                    eframe::egui::Key::F5,
                    eframe::egui::Modifiers::NONE,
                );
                let Some(crate::Dialog::Execute {
                    work: crate::work::Work::ArchiveSelected(saved, paths, target),
                    ..
                }) = app.dialog.take()
                else {
                    panic!("F5 confirmation");
                };
                assert_eq!(saved.path, path);
                assert_eq!(paths, vec![PathBuf::from("file.txt")]);
                assert_eq!(target, app.panels[1 - side].directory.join("uitgepakt"));
                assert!(!target.exists());
                assert!(app.pending.is_none());
                app.typing = true;
                key(
                    &mut app,
                    eframe::egui::Key::F5,
                    eframe::egui::Modifiers::NONE,
                );
                assert!(app.dialog.is_none());
                app.typing = false;
                key(
                    &mut app,
                    eframe::egui::Key::F6,
                    eframe::egui::Modifiers::NONE,
                );
                let Some(crate::Dialog::Execute {
                    work: crate::work::Work::ArchiveMoveCopy(_),
                    summary,
                }) = app.dialog.take()
                else {
                    panic!("F6 copy confirmation")
                };
                assert!(summary.contains("STAP 1: ALLEEN KOPIËREN"));
                assert!(!target.exists());
                assert!(app.pending.is_none());
                key(
                    &mut app,
                    eframe::egui::Key::Tab,
                    eframe::egui::Modifiers::CTRL,
                );
                assert_eq!(app.active, 1 - side);
                key(
                    &mut app,
                    eframe::egui::Key::F5,
                    eframe::egui::Modifiers::NONE,
                );
                assert!(app.status.contains("naar een archief"));
                assert!(app.dialog.is_none());
                key(
                    &mut app,
                    eframe::egui::Key::Tab,
                    eframe::egui::Modifiers::NONE,
                );
                assert_eq!(app.active, 1 - side);
                app.active = side;
                let browser = app.archive.as_mut().unwrap();
                browser.filter = "hidden".into();
                browser.refresh();
                assert!(browser.copy_event().is_none());
                key(
                    &mut app,
                    eframe::egui::Key::F5,
                    eframe::egui::Modifiers::NONE,
                );
                assert!(app.dialog.is_none());
            }
        }
        assert_eq!(fs::read_to_string(source)?, "fixture");
        Ok(())
    }

    #[test]
    fn nested_mixed_formats_keys_snapshots_and_cleanup() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let payload = temp.path().join("secret.txt");
        fs::write(&payload, "nested fixture")?;
        let inner = temp.path().join("inner.zip");
        let inner_key = tools::ZipPassword::new("inner fixture password")?;
        tools::zip_create(
            std::slice::from_ref(&payload),
            &inner,
            &[],
            &Control::default(),
            Some(&inner_key),
        )?;
        for suffix in ["zip", "tar", "tar.gz", "tgz"] {
            let outer = temp.path().join(format!("outer.{suffix}"));
            let key = tools::ZipPassword::new("outer fixture password")?;
            let c = Control::default();
            if suffix == "zip" {
                tools::zip_create(std::slice::from_ref(&inner), &outer, &[], &c, Some(&key))?;
            } else {
                crate::tar_archive::create(std::slice::from_ref(&inner), &outer, &[], &c)?;
            }
            let mut parent = Browser::load(&outer, &c)?;
            let entry = parent.children[Path::new("")][0].clone();
            if suffix == "zip" {
                assert!(nested(&parent.source, &entry, &c).is_err());
                parent.password_input.push_str("wrong fixture password");
                parent.apply_password();
                assert!(nested(&parent.source, &entry, &c).is_err());
                parent.password_input.push_str(key.text());
                parent.apply_password();
            }
            let mut child = nested(&parent.source, &entry, &c)?;
            assert_eq!(child.source.depth, 1);
            assert!(
                child
                    .source
                    .display_path
                    .to_string_lossy()
                    .contains(" !/ inner.zip")
            );
            assert!(
                child.source.password.is_none(),
                "outer key must not become the inner key"
            );
            let member = child.children[Path::new("")][0].clone();
            assert!(preview(&child.source, &member, &c).is_err());
            child.password_input.push_str(inner_key.text());
            child.apply_password();
            assert!(
                matches!(preview(&child.source, &member, &c)?, tools::View::Text(text) if text.contains("nested fixture"))
            );
            // The child is a verified private snapshot, not a live view of later outer-file edits.
            fs::write(&outer, "outer changed")?;
            assert!(nested(&parent.source, &entry, &c).is_err());
            assert!(
                matches!(preview(&child.source, &member, &c)?, tools::View::Text(text) if text.contains("nested fixture"))
            );
            let snapshot = child.source.path.clone();
            let target = temp.path().join(format!("selected-{suffix}"));
            let work = crate::work::Work::ArchiveSelected(
                child.source.clone(),
                vec![member.path],
                target.clone(),
            );
            assert!(work.summary().contains(" !/ inner.zip"));
            assert!(!work.summary().contains(&snapshot.display().to_string()));
            drop(child);
            assert!(snapshot.exists(), "pending work owns its snapshot");
            crate::work::run(work, &[], &c)?;
            assert!(!snapshot.exists());
            assert_eq!(
                fs::read_to_string(target.join("secret.txt"))?,
                "nested fixture"
            );
            assert_eq!(fs::read_to_string(&outer)?, "outer changed");
        }
        Ok(())
    }

    #[test]
    fn nested_depth_bad_content_cancellation_and_parent_state() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let payload = temp.path().join("text.txt");
        fs::write(&payload, "fixture")?;
        let mut path = payload;
        for depth in 0..=5 {
            let next = temp.path().join(format!(
                "level-{depth}.{}",
                if depth % 2 == 0 { "zip" } else { "tgz" }
            ));
            if depth % 2 == 0 {
                tools::zip_create(&[path], &next, &[], &c, None)?;
            } else {
                crate::tar_archive::create(&[path], &next, &[], &c)?;
            }
            path = next;
        }
        let mut browser = Browser::load(&path, &c)?;
        browser.filter = "level".into();
        browser.refresh();
        let mut snapshots = vec![];
        for depth in 1..=4 {
            let entry = browser.children[Path::new("")][0].clone();
            browser.selected.insert(entry.path.clone());
            let mut child = nested(&browser.source, &entry, &c)?;
            assert_eq!(child.source.depth, depth);
            snapshots.push(child.source.path.clone());
            child.parent = Some(Box::new(browser));
            browser = child;
        }
        let entry = browser.children[Path::new("")][0].clone();
        assert!(nested(&browser.source, &entry, &c).is_err());
        assert!(snapshots.iter().all(|p| p.exists()));
        while let Some(parent) = browser.parent.take() {
            let snapshot = browser.source.path.clone();
            browser = *parent;
            assert!(!snapshot.exists());
            assert!(!browser.selected.is_empty());
        }
        assert_eq!(browser.filter, "level");
        assert!(snapshots.iter().all(|p| !p.exists()));
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let entry = browser.children[Path::new("")][0].clone();
        assert!(nested(&browser.source, &entry, &c).is_err());
        c.cancelled
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let bad = temp.path().join("bad.zip");
        fs::write(&bad, "not an archive")?;
        let outer = temp.path().join("bad-outer.tar");
        crate::tar_archive::create(&[bad], &outer, &[], &c)?;
        let browser = Browser::load(&outer, &c)?;
        let entry = browser.children[Path::new("")][0].clone();
        assert!(nested(&browser.source, &entry, &c).is_err());
        let huge = temp.path().join("huge.zip");
        fs::File::create(&huge)?.set_len(LIMIT + 1)?;
        let oversized = temp.path().join("oversized-member.zip");
        tools::zip_create(&[huge], &oversized, &[], &c, None)?;
        let browser = Browser::load(&oversized, &c)?;
        let mut entry = browser.children[Path::new("")][0].clone();
        entry.size = 0;
        assert!(
            nested(&browser.source, &entry, &c)
                .err()
                .unwrap()
                .to_string()
                .contains("32 MiB")
        );
        Ok(())
    }

    #[test]
    fn tar_browser_previews_selection_and_preservation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let png_path = temp.path().join("tiny.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
            .save(&png_path)
            .map_err(io::Error::other)?;
        let png = fs::read(&png_path)?;
        let mut tar = tar::Builder::new(Vec::new());
        for (name, data) in [
            ("folder/é space.txt", b"hello".as_slice()),
            ("folder/zero", b"".as_slice()),
            ("folder/utf16.txt", b"\xff\xfeh\0i\0".as_slice()),
            ("tiny.png", png.as_slice()),
            ("outside.bin", b"\0\xff".as_slice()),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            tar.append_data(&mut header, name, data)?;
        }
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o700);
        header.set_cksum();
        tar.append_data(&mut header, "empty", io::empty())?;
        let bytes = tar.into_inner()?;
        for suffix in ["tar", "tar.gz", "tgz"] {
            let path = temp.path().join(format!("fixture.{suffix}"));
            if suffix == "tar" {
                fs::write(&path, &bytes)?;
            } else {
                let mut gzip = flate2::write::GzEncoder::new(
                    fs::File::create(&path)?,
                    flate2::Compression::default(),
                );
                gzip.write_all(&bytes)?;
                gzip.finish()?;
            }
            let original = fs::read(&path)?;
            let c = Control::default();
            let mut browser = Browser::load(&path, &c)?;
            assert!(!browser.encrypted);
            assert_eq!(browser.children[Path::new("")].len(), 4);
            for (name, image) in [("tiny.png", true), ("outside.bin", false)] {
                let entry = browser.children[Path::new("")]
                    .iter()
                    .find(|e| e.path == Path::new(name))
                    .unwrap();
                match preview(&browser.source, entry, &c)? {
                    tools::View::Image { size, rgba } if image => {
                        assert_eq!(size, [2, 1]);
                        assert_eq!(rgba, [1, 2, 3, 255, 1, 2, 3, 255]);
                    }
                    tools::View::Text(text) if !image => assert!(text.contains("Hexviewer")),
                    _ => panic!("wrong viewer"),
                }
            }
            assert!(browser.children[Path::new("empty")].is_empty());
            browser.navigate("folder".into());
            assert_eq!(browser.visible.len(), 3);
            let utf16 = browser.children[Path::new("folder")]
                .iter()
                .find(|e| e.path.ends_with("utf16.txt"))
                .unwrap();
            assert!(
                matches!(preview(&browser.source, utf16, &c)?, tools::View::Text(text) if text.contains("UTF-16") && text.contains("hi"))
            );
            let text_entry = browser.children[Path::new("folder")]
                .iter()
                .find(|e| e.size == 5)
                .unwrap()
                .clone();
            let tools::View::Text(text) = preview(&browser.source, &text_entry, &c)? else {
                panic!("text");
            };
            assert!(text.contains("hello"));
            browser.filter = "é".into();
            browser.refresh();
            assert_eq!(browser.visible.len(), 1);
            browser.selected.insert(text_entry.path.clone());
            browser.navigate(PathBuf::new());
            assert!(browser.selected.is_empty());
            let destination = temp.path().join(format!("selected-{suffix}"));
            crate::work::run(
                crate::work::Work::ArchiveSelected(
                    browser.source.clone(),
                    vec!["folder".into(), text_entry.path.clone(), "empty".into()],
                    destination.clone(),
                ),
                &[],
                &c,
            )?;
            assert_eq!(fs::read(destination.join("folder/é space.txt"))?, b"hello");
            assert_eq!(fs::metadata(destination.join("folder/zero"))?.len(), 0);
            assert!(destination.join("empty").is_dir());
            assert!(!destination.join("outside.bin").exists());
            let extract = |paths: &[PathBuf], target: &Path, protected: &[PathBuf], limit| {
                crate::tar_archive::extract_selected(
                    &browser.source,
                    paths,
                    target,
                    protected,
                    &c,
                    limit,
                )
            };
            assert!(
                extract(
                    std::slice::from_ref(&text_entry.path),
                    &destination,
                    &[],
                    512 * 1024 * 1024
                )
                .is_err()
            );
            let refused = temp.path().join(format!("refused-{suffix}"));
            for selection in [
                vec![],
                vec!["missing".into()],
                vec!["../escape".into()],
                vec!["/absolute".into()],
            ] {
                assert!(extract(&selection, &refused, &[], 512 * 1024 * 1024).is_err());
                assert!(!refused.exists());
            }
            assert!(extract(std::slice::from_ref(&text_entry.path), &refused, &[], 4).is_err());
            assert!(
                extract(
                    std::slice::from_ref(&text_entry.path),
                    &refused,
                    &[temp.path().canonicalize()?],
                    512 * 1024 * 1024
                )
                .is_err()
            );
            assert_eq!(fs::read(&path)?, original);
            c.cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(preview(&browser.source, &text_entry, &c).is_err());
            c.cancelled
                .store(false, std::sync::atomic::Ordering::Relaxed);
            fs::OpenOptions::new()
                .append(true)
                .open(&path)?
                .write_all(b"changed")?;
            assert!(preview(&browser.source, &text_entry, &c).is_err());
            assert!(extract(&[text_entry.path], &refused, &[], 512 * 1024 * 1024).is_err());
            assert!(!refused.exists());
        }
        Ok(())
    }

    #[test]
    fn tar_preview_limit_crc_and_unsafe_unselected_members() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("large.tgz");
        let gzip =
            flate2::write::GzEncoder::new(fs::File::create(&path)?, flate2::Compression::default());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(LIMIT + 1);
        header.set_mode(0o600);
        header.set_cksum();
        tar.append_data(&mut header, "big", io::repeat(0).take(LIMIT + 1))?;
        tar.into_inner()?.finish()?;
        let c = Control::default();
        let browser = Browser::load(&path, &c)?;
        let mut entry = browser.children[Path::new("")][0].clone();
        assert!(preview(&browser.source, &entry, &c).is_err());
        entry.size = 0; // Even misleading UI metadata cannot bypass the extraction limit.
        assert!(preview(&browser.source, &entry, &c).is_err());
        let mut bytes = fs::read(&path)?;
        let crc = bytes.len() - 8;
        bytes[crc] ^= 1;
        fs::write(&path, bytes)?;
        assert!(Browser::load(&path, &c).is_err());
        let path = temp.path().join("unsafe.tar");
        let mut tar = tar::Builder::new(fs::File::create(&path)?);
        header.set_size(2);
        header.set_cksum();
        tar.append_data(&mut header, "good", b"ok".as_slice())?;
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("good")?;
        header.set_cksum();
        tar.append_data(&mut header, "unselected-link", io::empty())?;
        tar.finish()?;
        drop(tar);
        assert!(Browser::load(&path, &c).is_err());
        let source = Source {
            version: file_version(&fs::metadata(&path)?),
            path: path.clone(),
            password: None,
            display_path: path.clone(),
            encrypted_snapshot: false,
            depth: 0,
            _temporary: None,
        };
        let before = fs::read_dir(temp.path())?.count();
        let destination = temp.path().join("no-publication");
        assert!(
            crate::tar_archive::extract_selected(
                &source,
                &["good".into()],
                &destination,
                &[],
                &c,
                LIMIT
            )
            .is_err()
        );
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(temp.path())?.count(), before);
        Ok(())
    }

    #[test]
    fn encrypted_browser_preview_selection_and_forgetting() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("mixed.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("public.txt", options)?;
        writer.write_all(b"public fixture")?;
        writer.start_file(
            "folder/secret.txt",
            options.with_aes_encryption(zip::AesMode::Aes256, "first fixture password"),
        )?;
        writer.write_all(b"private fixture")?;
        writer.start_file(
            "different-key.txt",
            options.with_aes_encryption(zip::AesMode::Aes256, "second fixture password"),
        )?;
        writer.write_all(b"other fixture")?;
        writer.finish()?;
        let original = fs::read(&path)?;
        let c = Control::default();
        let mut browser = Browser::load(&path, &c)?;
        assert!(browser.encrypted);
        assert!(browser.source.password.is_none());
        assert!(tools::zip_list(&path, &c)?.contains("secret.txt"));
        let public = browser.children[&PathBuf::new()]
            .iter()
            .find(|e| e.path == Path::new("public.txt"))
            .unwrap()
            .clone();
        let private = browser.children[Path::new("folder")][0].clone();
        assert!(private.encrypted);
        assert!(!public.encrypted);
        assert!(preview(&browser.source, &private, &c).is_err());
        assert!(matches!(
            preview(&browser.source, &public, &c)?,
            tools::View::Text(_)
        ));
        let public_out = temp.path().join("public-out");
        crate::work::run(
            crate::work::Work::ArchiveSelected(
                browser.source.clone(),
                vec![public.path.clone()],
                public_out.clone(),
            ),
            &[],
            &c,
        )?;
        assert_eq!(fs::read(public_out.join("public.txt"))?, b"public fixture");
        assert!(!public_out.join("folder").exists());
        *browser.password_input = "wrong fixture password".into();
        browser.apply_password();
        assert!(browser.password_input.is_empty());
        assert!(preview(&browser.source, &private, &c).is_err());
        let rejected = temp.path().join("wrong-out");
        assert!(
            crate::work::run(
                crate::work::Work::ArchiveSelected(
                    browser.source.clone(),
                    vec![private.path.clone()],
                    rejected.clone()
                ),
                &[],
                &c
            )
            .is_err()
        );
        assert!(!rejected.exists());
        *browser.password_input = "first fixture password".into();
        let ctx = eframe::egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            eframe::egui::CentralPanel::default().show(ctx, |ui| {
                assert!(browser.show(ui, true, &mut false).1.is_none());
            });
        });
        browser.apply_password();
        assert!(browser.password_error.is_empty());
        assert!(browser.password_input.is_empty());
        let tools::View::Text(text) = preview(&browser.source, &private, &c)? else {
            panic!("text expected");
        };
        assert!(text.contains("private fixture"));
        let selected = temp.path().join("selected");
        let work = crate::work::Work::ArchiveSelected(
            browser.source.clone(),
            vec![PathBuf::from("folder")],
            selected.clone(),
        );
        assert!(!work.summary().contains("first fixture password"));
        crate::work::run(work, &[], &c)?;
        assert_eq!(
            fs::read(selected.join("folder/secret.txt"))?,
            b"private fixture"
        );
        assert!(!selected.join("different-key.txt").exists());
        let pending_source = browser.source.clone();
        browser.forget_password();
        assert!(browser.source.password.is_none());
        assert!(preview(&browser.source, &private, &c).is_err());
        assert!(preview(&pending_source, &private, &c).is_ok());
        browser.apply_password();
        assert!(!browser.password_error.is_empty());
        let cancel = Control::default();
        cancel
            .cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(preview(&pending_source, &private, &cancel).is_err());
        assert_eq!(fs::read(&path)?, original);
        // Corrupt the AES authentication tag; metadata browsing still works, preview must not.
        let mut reader = zip::ZipArchive::new(fs::File::open(&path)?)?;
        let member = reader.by_name_decrypt("folder/secret.txt", b"first fixture password")?;
        let end = (member.data_start() + member.compressed_size()) as usize;
        let mut damaged = original;
        damaged[end - 1] ^= 1;
        fs::write(&path, damaged)?;
        assert!(
            preview(&pending_source, &private, &c).is_err(),
            "stale source rejected"
        );
        let mut corrupt = Browser::load(&path, &c)?;
        *corrupt.password_input = "first fixture password".into();
        corrupt.apply_password();
        assert!(
            preview(&corrupt.source, &private, &c).is_err(),
            "bad authentication tag rejected"
        );
        let stored = temp.path().join("empty-stored.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&stored)?);
        writer.start_file(
            "empty",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .with_aes_encryption(zip::AesMode::Aes256, "first fixture password"),
        )?;
        writer.finish()?;
        let mut empty = Browser::load(&stored, &c)?;
        *empty.password_input = "first fixture password".into();
        empty.apply_password();
        assert!(
            preview(&empty.source, &empty.children[&PathBuf::new()][0], &c).is_err(),
            "cipher EOF guard also applies to previews"
        );
        Ok(())
    }

    #[test]
    fn selected_extraction_is_confirmable_noclobber_and_stale_safe() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("select.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
        for name in [
            "folder/a.txt",
            "folder/sub/b.txt",
            "folder-other/not.txt",
            "root.txt",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(name.as_bytes())?;
        }
        zip.finish()?;
        let before = fs::read(&path)?;
        let mut browser = Browser::load(&path, &Control::default())?;
        browser.selected.insert("folder".into());
        browser.navigate("folder".into());
        assert!(browser.selected.is_empty());
        let paths = vec![PathBuf::from("folder"), PathBuf::from("root.txt")];
        let destination = temp.path().join("new");
        let work = crate::work::Work::ArchiveSelected(
            browser.source.clone(),
            paths.clone(),
            destination.clone(),
        );
        assert!(work.summary().contains("NIEUWE"));
        crate::work::run(work.clone(), &[], &Control::default())?;
        assert_eq!(
            fs::read_to_string(destination.join("folder/sub/b.txt"))?,
            "folder/sub/b.txt"
        );
        assert!(destination.join("root.txt").is_file());
        assert!(!destination.join("folder-other").exists());
        assert!(crate::work::run(work, &[], &Control::default()).is_err());
        for paths in [
            vec![PathBuf::from("missing")],
            vec![PathBuf::from("../escape")],
            vec![],
        ] {
            let destination = temp.path().join("rejected");
            assert!(
                tools::zip_extract_selected(
                    &path,
                    &destination,
                    &[],
                    &Control::default(),
                    Some((&paths, browser.source.version)),
                    None,
                )
                .is_err()
            );
            assert!(!destination.exists());
        }
        let destination = temp.path().join("protected");
        assert!(
            tools::zip_extract_selected(
                &path,
                &destination,
                &[temp.path().canonicalize()?],
                &Control::default(),
                Some((&paths, browser.source.version)),
                None,
            )
            .is_err()
        );
        assert_eq!(fs::read(&path)?, before);
        fs::write(&path, b"changed")?;
        assert!(
            tools::zip_extract_selected(
                &path,
                &destination,
                &[],
                &Control::default(),
                Some((&paths, browser.source.version)),
                None,
            )
            .is_err()
        );
        assert!(!destination.exists());
        Ok(())
    }

    #[test]
    fn rejects_links_large_previews_corruption_and_cancellation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("test.zip");
        let c = Control::default();
        let mut writer = zip::ZipWriter::new(fs::File::create(&path)?);
        writer.add_symlink("link", "/tmp", zip::write::SimpleFileOptions::default())?;
        writer.finish()?;
        assert!(Browser::load(&path, &c).is_err());
        let mut writer = zip::ZipWriter::new(fs::File::create(&path)?);
        writer.start_file(
            "large",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )?;
        for _ in 0..33 {
            writer.write_all(&vec![0; 1024 * 1024])?;
        }
        writer.finish()?;
        let browser = Browser::load(&path, &c)?;
        assert!(preview(&browser.source, &browser.children[&PathBuf::new()][0], &c).is_err());
        let mut writer = zip::ZipWriter::new(fs::File::create(&path)?);
        writer.start_file(
            "crc.txt",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )?;
        writer.write_all(b"unique CRC payload")?;
        writer.finish()?;
        let mut bytes = fs::read(&path)?;
        let index = bytes
            .windows(18)
            .position(|s| s == b"unique CRC payload")
            .unwrap();
        bytes[index] ^= 1;
        fs::write(&path, bytes)?;
        let browser = Browser::load(&path, &c)?;
        assert!(preview(&browser.source, &browser.children[&PathBuf::new()][0], &c).is_err());
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(Browser::load(&path, &c).is_err());
        assert!(preview(&browser.source, &browser.children[&PathBuf::new()][0], &c).is_err());
        let large = temp.path().join("oversize.zip");
        fs::File::create(&large)?.set_len(LIMIT + 1)?;
        assert!(Browser::load(&large, &Control::default()).is_err());
        let link = temp.path().join("link.zip");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(Browser::load(&link, &Control::default()).is_err());
        Ok(())
    }

    #[test]
    fn browse_preview_filter_conflicts_and_stale_archive() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("sample.zip");
        let build = |names: &[&str]| -> io::Result<()> {
            let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
                zip.write_all(b"hello archive")?;
            }
            zip.finish()?;
            Ok(())
        };
        build(&["folder/deep/text.txt", "root.txt"])?;
        let bytes = fs::read(&path)?;
        let c = Control::default();
        let mut browser = Browser::load(&path, &c)?;
        assert_eq!(browser.visible.len(), 2);
        browser.navigate("folder/deep".into());
        assert_eq!(browser.visible.len(), 1);
        let entry = browser.children[&browser.current][0].clone();
        let tools::View::Text(text) = preview(&browser.source, &entry, &c)? else {
            panic!("expected text")
        };
        assert!(text.contains("hello archive"));
        browser.filter = "missing".into();
        browser.refresh();
        assert!(browser.visible.is_empty());
        browser.navigate(PathBuf::new());
        assert_eq!(browser.visible.len(), 2);
        let context = eframe::egui::Context::default();
        let _ = context.run(Default::default(), |ctx| {
            eframe::egui::CentralPanel::default().show(ctx, |ui| {
                assert!(browser.show(ui, true, &mut false).0);
            });
        });
        assert_eq!(fs::read(&path)?, bytes);
        build(&["replacement"])?;
        assert!(preview(&browser.source, &entry, &c).is_err());
        for names in [
            vec!["../escape"],
            vec!["file", "file/child"],
            vec!["Case/a", "case/b"],
            vec!["bad\\name"],
        ] {
            build(&names)?;
            assert!(Browser::load(&path, &c).is_err());
        }
        Ok(())
    }
}
