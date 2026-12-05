use crate::{
    operations::{Control, error},
    tools::{self, Remote, RemoteAction},
};
use std::{collections::BTreeSet, io};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    pub directory: Option<bool>,
    pub size: Option<u64>,
    modified: Option<String>,
    unique: Option<String>,
}
pub enum Event {
    Navigate(String),
    Download(String, String),
    DownloadTree(String, String),
    DownloadSelection(Vec<Entry>, String),
    Upload(String),
    Preview(Entry),
}
pub struct Browser {
    pub remote: Remote,
    pub(crate) entries: Vec<Entry>,
    filter: String,
    download_name: String,
    upload_name: String,
    selected: BTreeSet<usize>,
}
fn parse(text: &str) -> io::Result<Vec<Entry>> {
    if text.len() > 4 * 1024 * 1024 {
        return Err(error("Remote lijst groter dan 4 MiB"));
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.split_terminator('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let (facts, name) = line
            .split_once(' ')
            .ok_or_else(|| error("Ongeldige MLSD-regel; geen onveilige LIST-fallback"))?;
        let mut kind = None;
        let mut size = None;
        let mut modified = None;
        let mut unique = None;
        let mut keys = BTreeSet::new();
        if !facts.ends_with(';') {
            return Err(error("Onvolledige MLSD-feiten"));
        }
        for fact in facts.trim_end_matches(';').split(';') {
            let (key, value) = fact
                .split_once('=')
                .ok_or_else(|| error("Ongeldig MLSD-feit"))?;
            let key = key.to_ascii_lowercase();
            if !keys.insert(key.clone()) {
                return Err(error("Dubbele MLSD-feiten"));
            }
            match key.as_str() {
                "type" => kind = Some(value.to_ascii_lowercase()),
                "modify" | "unique" => {
                    if value.len() > 256 || value.chars().any(char::is_control) {
                        return Err(error("Ongeldige remote identiteit/tijd"));
                    }
                    if key == "modify" {
                        modified = Some(value.into());
                    } else {
                        unique = Some(value.into());
                    }
                }
                "size" => {
                    size = Some(
                        value
                            .parse::<u64>()
                            .map_err(|_| error("Ongeldige externe grootte"))?,
                    )
                }
                _ => {}
            }
        }
        let kind = kind.ok_or_else(|| error("MLSD type ontbreekt"))?;
        if kind == "cdir" || kind == "pdir" {
            continue;
        }
        if name.is_empty()
            || name.len() > 4096
            || name == "."
            || name == ".."
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
            || !seen.insert(name.to_owned())
        {
            return Err(error("Onveilige of dubbele externe naam"));
        }
        if entries.len() >= 10_000 {
            return Err(error(
                "Meer dan 10.000 externe items; geen gedeeltelijke lijst",
            ));
        }
        entries.push(Entry {
            name: name.into(),
            directory: match kind.as_str() {
                "dir" => Some(true),
                "file" => Some(false),
                _ => None,
            },
            size,
            modified,
            unique,
        });
    }
    entries.sort_by(|a, b| {
        (b.directory == Some(true))
            .cmp(&(a.directory == Some(true)))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}
const PREVIEW_LIMIT: u64 = 32 * 1024 * 1024;

pub fn preview(remote: &Remote, entry: &Entry, control: &Control) -> io::Result<tools::View> {
    control.check()?;
    let size = entry
        .size
        .filter(|&size| size <= PREVIEW_LIMIT)
        .filter(|_| entry.directory == Some(false))
        .ok_or_else(|| {
            error("Voorbeeld vereist een gewoon bestand met bekende grootte van maximaal 32 MiB")
        })?;
    // Compare only the chosen file: unrelated directory changes need not abort the preview.
    let verify = || -> io::Result<()> {
        control.check()?;
        let current = Browser::load(remote.clone(), control)?;
        if current.entries.iter().find(|item| item.name == entry.name) != Some(entry) {
            return Err(error("Extern bestand gewijzigd; vernieuw de browser"));
        }
        Ok(())
    };
    verify()?;
    let temporary = tempfile::tempdir()?;
    let extension = std::path::Path::new(&entry.name)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let extension = if ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&extension.as_str()) {
        extension.as_str()
    } else {
        "bin"
    };
    let path = temporary.path().join(format!("preview.{extension}"));
    let mut download = remote.clone();
    download.path.push_str(&entry.name);
    download.local = path.clone();
    download.action = RemoteAction::Download;
    tools::download_exact(&download, size, &[], control)?;
    verify()?;
    control.check()?;
    tools::view(&path)
}

impl Browser {
    pub fn load(mut remote: Remote, control: &Control) -> io::Result<Self> {
        remote.action = RemoteAction::Browse;
        let result = tools::remote(&remote, &[], control)?;
        let text = result
            .strip_prefix("Netwerktaak voltooid\n")
            .ok_or_else(|| error("Onverwacht netwerkresultaat"))?;
        Ok(Self {
            remote,
            entries: parse(text)?,
            filter: String::new(),
            download_name: String::new(),
            upload_name: String::new(),
            selected: BTreeSet::new(),
        })
    }
    pub(crate) fn selection_for(&self, event: &Event) -> Option<(Vec<Entry>, String)> {
        match event {
            Event::Download(name, output) | Event::DownloadTree(name, output) => self
                .entries
                .iter()
                .find(|entry| &entry.name == name)
                .map(|entry| (vec![entry.clone()], output.clone())),
            Event::DownloadSelection(entries, output) => Some((entries.clone(), output.clone())),
            _ => None,
        }
    }
    pub fn copy_event(&self) -> Option<Event> {
        let mut entries = Vec::new();
        for index in &self.selected {
            let entry = self.entries.get(*index)?;
            if entry.directory.is_none()
                || !entry
                    .name
                    .to_lowercase()
                    .contains(&self.filter.to_lowercase())
            {
                return None;
            }
            entries.push(entry.clone());
        }
        if entries.len() > 1 {
            return Some(Event::DownloadSelection(
                entries,
                if self.download_name.is_empty() {
                    "selectie".into()
                } else {
                    self.download_name.clone()
                },
            ));
        }
        let entry = entries.first()?;
        if !entry
            .name
            .to_lowercase()
            .contains(&self.filter.to_lowercase())
        {
            return None;
        }
        let local = if self.download_name.is_empty() {
            entry.name.clone()
        } else {
            self.download_name.clone()
        };
        entry.directory.map(|directory| {
            if directory {
                Event::DownloadTree(entry.name.clone(), local)
            } else {
                Event::Download(entry.name.clone(), local)
            }
        })
    }

    pub(crate) fn select_visible(&mut self) {
        let filter = self.filter.to_lowercase();
        self.selected = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.directory.is_some() && e.name.to_lowercase().contains(&filter))
            .map(|(i, _)| i)
            .collect();
    }

    pub fn upload_event(&self) -> Event {
        Event::Upload(self.upload_name.clone())
    }

    pub fn show(
        &mut self,
        ui: &mut eframe::egui::Ui,
        enabled: bool,
        typing: &mut bool,
    ) -> (bool, Option<Event>) {
        use eframe::egui;
        let mut open = true;
        let mut event = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading("Externe bestanden");
            if ui.button("Terug naar lokale map").clicked() {
                open = false;
            }
        });
        let body_height = ui.available_height();
        egui::ScrollArea::vertical().id_salt("browser-body").auto_shrink([false, false]).show(ui, |ui| {
            let content_top = ui.cursor().top();
            if !enabled { ui.disable(); }
            ui.label(format!("{}:{}", self.remote.server, self.remote.path));
            ui.small("Serverlijst is geen momentopname. Download vereist bevestiging en een nieuwe lokale bestandsnaam. Als link/speciaal gemelde items worden niet geopend; servermetadata is geen garantie tegen latere wijzigingen. Geen externe verwijdering.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Vernieuwen").clicked() { event = Some(Event::Navigate(self.remote.path.clone())); }
                if ui.add_enabled(self.remote.path != "/", egui::Button::new("Omhoog")).clicked() {
                    let trimmed = self.remote.path.trim_end_matches('/');
                    let parent = trimmed.rfind('/').unwrap_or(0);
                    event = Some(Event::Navigate(trimmed[..=parent].to_owned()));
                }
                ui.label("Filter:"); let response = ui.text_edit_singleline(&mut self.filter); *typing |= response.has_focus() || response.lost_focus(); if response.changed() { self.selected.clear(); }
            });
            ui.small("Voorbeeld: maximaal 32 MiB, alleen lezen via private tijdelijke download. Tekst/hex/beeld; geen uitvoering. Tijdelijke data is onversleuteld; opruimen is geen secure erase.");
            ui.horizontal_wrapped(|ui| { ui.label("Doelnaam (leeg = externe naam; multiselect = selectie):"); let response = ui.text_edit_singleline(&mut self.download_name); *typing |= response.has_focus() || response.lost_focus(); });
            ui.horizontal_wrapped(|ui| { ui.label("Externe naam (leeg = lokale naam; multiselect = selectie):"); let response = ui.text_edit_singleline(&mut self.upload_name); *typing |= response.has_focus() || response.lost_focus(); if ui.button("Lokale selectie uploaden…").clicked() { event = Some(self.upload_event()); } });
            ui.small("F5: selectie downloaden; tegenover een externe browser wordt Doelnaam een NIEUWE map daar, met behoud van de geselecteerde namen erbinnen. Eerst bevestigde private download, daarna apart bevestigde upload. Vanuit lokaal bestanden/mappen uploaden. F6 niet ondersteund.");
            ui.horizontal_wrapped(|ui| { if ui.add_enabled(!self.selected.is_empty(), egui::Button::new("F5 Download selectie…")).clicked() { event = self.copy_event(); }
                if ui.button("Alles zichtbaar selecteren").clicked() { self.select_visible(); }
                if ui.button("Selectie wissen").clicked() { self.selected.clear(); } });
            ui.small("Eén map of meerdere bronnen: eerst een leesplan en bevestiging naar één nieuwe externe map. Geen samenvoegen; fouten kunnen gedeeltelijke inhoud achterlaten. Eén bestand behoudt de afzonderlijke uploadroute.");
            let filter = self.filter.to_lowercase();
            let visible: Vec<_> = self.entries.iter().enumerate().filter(|(_, e)| e.name.to_lowercase().contains(&filter)).collect();
            ui.label(format!("{} items · {} geselecteerd", visible.len(), self.selected.len()));
            ui.small("Meerdere items: eerst een alleen-lezen plan, daarna bevestigen naar één nieuwe lokale map. Geen gedeeltelijke publicatie.");
            egui::ScrollArea::vertical().id_salt("browser-rows").max_height((body_height - (ui.cursor().top() - content_top)).max(120.0)).auto_shrink([false, false]).show_rows(ui, 24.0, visible.len(), |ui, range| {
                for row in range {
                    let (index, entry) = visible[row];
                    let label = format!("{} {}{}", match entry.directory { Some(true) => "Map openen:", Some(false) => "Download:", None => "Niet ondersteund:" }, entry.name, entry.size.map(|s| format!(" — {s} bytes")).unwrap_or_default());
                    ui.horizontal(|ui| {
                    let mut selected = self.selected.contains(&index);
                    let checkbox = ui.add_enabled(entry.directory.is_some(), egui::Checkbox::new(&mut selected, "")).on_hover_text(format!("Selecteer {} voor F5", entry.name));
                    checkbox.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled() && entry.directory.is_some(), selected, format!("Selecteer {}", entry.name)));
                    if checkbox.changed() { if selected { self.selected.insert(index); } else { self.selected.remove(&index); } }
                    if entry.directory == Some(false) && ui.add_enabled(entry.size.is_some_and(|size| size <= PREVIEW_LIMIT), egui::Button::new("Voorbeeld")).on_hover_text(format!("Voorbeeld van {}", entry.name)).clicked() { event = Some(Event::Preview(entry.clone())); }
                    if entry.directory == Some(true) && ui.add_sized([160.0, 22.0], egui::Button::new(format!("Download map {}…", entry.name)).truncate()).on_hover_text(&entry.name).clicked() { event = Some(Event::DownloadTree(entry.name.clone(), if self.download_name.is_empty() { entry.name.clone() } else { self.download_name.clone() })); }
                    if ui.add_enabled(entry.directory.is_some(), egui::Button::new(label).truncate()).on_hover_text(&entry.name).clicked() {
                        event = Some(if entry.directory == Some(true) { Event::Navigate(format!("{}{}/", self.remote.path, entry.name)) } else { Event::Download(entry.name.clone(), if self.download_name.is_empty() { entry.name.clone() } else { self.download_name.clone() }) });
                    }
                    });
                }
            });
        });
        (open, if open { event } else { None })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_selection_is_visible_supported_and_snapshotted() -> io::Result<()> {
        let mut browser = Browser {
            remote: Remote {
                protocol: tools::Protocol::Ftps,
                server: "fixture.invalid".into(),
                port: None,
                use_netrc: false,
                ca_file: None,
                path: "/".into(),
                action: RemoteAction::Browse,
                local: Default::default(),
            },
            entries: parse(
                "type=file;size=1; alpha.txt\ntype=file;size=2; beta.txt\ntype=dir; folder\ntype=OS.unix=slink; link\n",
            )?,
            filter: String::new(),
            download_name: String::new(),
            upload_name: String::new(),
            selected: BTreeSet::new(),
        };
        browser.select_visible();
        let Some(Event::DownloadSelection(entries, target)) = browser.copy_event() else {
            panic!("multiple selection");
        };
        assert_eq!(entries.len(), 3);
        assert_eq!(target, "selectie");
        assert!(entries.iter().all(|e| e.directory.is_some()));
        browser.entries[0].name = "changed".into();
        assert!(entries.iter().all(|e| e.name != "changed"));
        browser.filter = "alpha".into();
        assert!(browser.copy_event().is_none()); // Never silently download a partial hidden selection.
        browser.select_visible();
        assert_eq!(browser.selected.len(), 1);
        assert!(
            matches!(browser.copy_event(), Some(Event::Download(name, _)) if name == "alpha.txt")
        );
        browser.selected.insert(usize::MAX);
        assert!(browser.copy_event().is_none());
        browser.filter.clear();
        browser.select_visible();
        browser.download_name = "chosen-name".into();
        assert!(
            matches!(browser.copy_event(), Some(Event::DownloadSelection(_, name)) if name == "chosen-name")
        );
        browser.selected = browser
            .entries
            .iter()
            .position(|e| e.name == "link")
            .into_iter()
            .collect();
        assert!(browser.copy_event().is_none());
        Ok(())
    }

    #[test]
    fn f5_routes_by_pane_and_rejects_hidden_or_unsupported_selection() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("local");
        std::fs::create_dir(&local)?;
        std::fs::write(local.join("local.txt"), "fixture")?;
        for side in [0, 1] {
            let mut app = crate::App::new(local.clone(), false);
            for panel in &mut app.panels {
                panel.wait();
                panel.select_step(true);
            }
            app.remote_browser = Some(Browser {
                remote: Remote {
                    protocol: tools::Protocol::Ftps,
                    server: "fixture.invalid".into(),
                    port: None,
                    use_netrc: false,
                    ca_file: None,
                    path: "/pub/".into(),
                    action: RemoteAction::Browse,
                    local: Default::default(),
                },
                entries: parse(
                    "type=file;size=7; remote.txt\ntype=dir; folder\ntype=OS.unix=slink; link\n",
                )?,
                filter: String::new(),
                download_name: String::new(),
                upload_name: String::new(),
                selected: BTreeSet::new(),
            });
            let browser = app.remote_browser.as_mut().unwrap();
            browser.selected = browser
                .entries
                .iter()
                .position(|e| e.name == "remote.txt")
                .into_iter()
                .collect();
            app.browser_side = side;
            app.active = side;
            let ctx = eframe::egui::Context::default();
            let f5 = |app: &mut crate::App| {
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
            };
            f5(&mut app);
            let Some(crate::Dialog::Execute {
                work: crate::work::Work::Remote(download),
                ..
            }) = app.dialog.take()
            else {
                panic!("download confirmation");
            };
            assert!(download.action == RemoteAction::Download);
            assert_eq!(download.path, "/pub/remote.txt");
            assert_eq!(
                download.local,
                app.panels[1 - side].directory.join("remote.txt")
            );
            app.active = 1 - side;
            f5(&mut app);
            let Some(crate::Dialog::Execute {
                work: crate::work::Work::Remote(upload),
                summary,
            }) = app.dialog.take()
            else {
                panic!("upload confirmation");
            };
            assert!(upload.action == RemoteAction::Upload);
            assert_eq!(upload.path, "/pub/local.txt");
            assert_eq!(
                upload.local,
                app.panels[1 - side].directory.join("local.txt")
            );
            assert!(summary.contains("kan extern vervangen"));
            app.request(crate::Action::Move, &ctx);
            assert!(app.dialog.is_none());
            assert!(app.status.contains("F6"));
            app.typing = true;
            f5(&mut app);
            assert!(app.dialog.is_none());
            app.typing = false;
            app.active = side;
            app.remote_browser.as_mut().unwrap().filter = "absent".into();
            f5(&mut app);
            assert!(app.dialog.is_none());
            let browser = app.remote_browser.as_mut().unwrap();
            browser.filter.clear();
            browser.selected = browser
                .entries
                .iter()
                .position(|e| e.name == "link")
                .into_iter()
                .collect();
            assert!(browser.copy_event().is_none());
            browser.selected = browser
                .entries
                .iter()
                .position(|e| e.name == "folder")
                .into_iter()
                .collect();
            browser.download_name = "new-folder".into();
            assert!(
                matches!(browser.copy_event(), Some(Event::DownloadTree(name, target)) if name == "folder" && target == "new-folder")
            );
            browser.selected.clear();
            assert!(browser.copy_event().is_none());
            assert!(
                app.pending.is_none(),
                "no DNS or transfer before confirmation"
            );
            assert!(!local.join("remote.txt").exists());
            std::fs::write(local.join("extra.txt"), "extra")?;
            app.panels[1 - side].refresh();
            app.panels[1 - side].wait();
            app.panels[1 - side].select_all();
            app.active = 1 - side;
            app.remote_browser.as_mut().unwrap().upload_name = "../invalid".into();
            f5(&mut app);
            assert!(app.dialog.is_none());
            assert!(app.pending.is_none());
            assert!(app.status.contains("Ongeldige"));
            std::fs::remove_file(local.join("extra.txt"))?;
            app.panels[1 - side].navigate(local.join("missing"));
            f5(&mut app);
            assert!(app.status.contains("geladen"));
            assert!(app.dialog.is_none() && app.pending.is_none());
            app.panels[1 - side].wait();
        }
        assert_eq!(std::fs::read_to_string(local.join("local.txt"))?, "fixture");
        Ok(())
    }

    #[test]
    fn mlsd_names_facts_types_and_ambiguity() -> io::Result<()> {
        let entries = parse(
            "type=cdir; .\r\ntype=pdir; ..\r\ntype=file;size=42; é space#.txt\r\ntype=dir; folder\r\ntype=OS.unix=slink; link\r\n",
        )?;
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "folder");
        assert_eq!(entries[2].size, Some(42));
        assert_eq!(entries[1].directory, None);
        for text in [
            "plain LIST output",
            "type=file; ../escape\r\n",
            "type=file; dir/file\r\n",
            "type=file;size=-1; file\r\n",
            "type=file;type=dir; x\r\n",
            "size=1; x\r\n",
            "type=file; same\r\ntype=file; same\r\n",
            "type=file; bad\nname\r\n",
            "type=file; bad\tname\r\n",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
        assert!(parse("")?.is_empty());
        Ok(())
    }
}
