use eframe::egui;
use std::{
    collections::BTreeSet,
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

struct Entry {
    path: PathBuf,
    name: String,
    directory: bool,
    regular: bool,
    size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Sort {
    Name,
    Extension,
    Size,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct PanelState {
    tabs: Vec<PathBuf>,
    tab_index: usize,
    hidden: bool,
    sort: Sort,
    descending: bool,
}

struct Scan {
    generation: u64,
    result: io::Result<(PathBuf, Vec<Entry>)>,
}

fn scan_directory(
    path: PathBuf,
    generation: &AtomicU64,
    expected: u64,
) -> io::Result<(PathBuf, Vec<Entry>)> {
    let directory = path.canonicalize()?;
    let mut entries = Vec::new();
    for item in fs::read_dir(&directory)? {
        if generation.load(Ordering::Relaxed) != expected {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Verouderde mapscan",
            ));
        }
        let item = item?;
        let metadata = fs::symlink_metadata(item.path())?;
        entries.push(Entry {
            path: item.path(),
            name: item.file_name().to_string_lossy().into_owned(),
            directory: metadata.is_dir(),
            regular: metadata.is_file(),
            size: metadata.len(),
        });
        if entries.len() > 100_000 {
            return Err(io::Error::other(
                "Meer dan 100.000 mapitems; gebruik een kleinere map",
            ));
        }
    }
    Ok((directory, entries))
}

pub struct Panel {
    scan_tx: mpsc::Sender<Scan>,
    scan_rx: mpsc::Receiver<Scan>,
    generation: Arc<AtomicU64>,
    in_flight: usize,
    queued: Option<(u64, PathBuf)>,
    loading: bool,
    pub directory: PathBuf,
    location: String,
    entries: Vec<Entry>,
    selected: Option<usize>,
    marked: BTreeSet<usize>,
    tabs: Vec<PathBuf>,
    tab_index: usize,
    pub error: String,
    filter: String,
    hidden: bool,
    sort: Sort,
    descending: bool,
    scroll_to_selection: bool,
}

impl Panel {
    pub fn new(directory: PathBuf) -> Self {
        let (scan_tx, scan_rx) = mpsc::channel();
        let mut panel = Self {
            scan_tx,
            scan_rx,
            generation: Arc::new(AtomicU64::new(0)),
            in_flight: 0,
            queued: None,
            loading: false,
            directory: directory.clone(),
            location: String::new(),
            entries: vec![],
            selected: None,
            marked: BTreeSet::new(),
            tabs: vec![directory.clone()],
            tab_index: 0,
            error: String::new(),
            filter: String::new(),
            hidden: true,
            sort: Sort::Name,
            descending: false,
            scroll_to_selection: false,
        };
        panel.navigate(directory);
        panel
    }

    pub fn navigate(&mut self, directory: PathBuf) {
        if self.loading && directory == self.directory {
            return;
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.directory = directory.clone();
        self.location = directory.to_string_lossy().into_owned();
        self.tabs[self.tab_index] = directory.clone();
        self.entries.clear();
        self.selected = None;
        self.marked.clear();
        self.error.clear();
        self.loading = true;
        self.queued = Some((generation, directory));
        self.dispatch_scan();
    }

    fn dispatch_scan(&mut self) {
        // ponytail: two workers/pane allow leaving one blocked folder; use isolated processes if hard cancellation is required.
        if self.in_flight >= 2 {
            return;
        }
        let Some((expected, directory)) = self.queued.take() else {
            return;
        };
        let tx = self.scan_tx.clone();
        let generation = self.generation.clone();
        self.in_flight += 1;
        if let Err(error) = std::thread::Builder::new()
            .name("vernier-panel".into())
            .spawn(move || {
                let result = scan_directory(directory, &generation, expected);
                let _ = tx.send(Scan {
                    generation: expected,
                    result,
                });
            })
        {
            self.in_flight -= 1;
            self.loading = false;
            self.error = error.to_string();
        }
    }

    pub fn poll(&mut self) {
        while let Ok(scan) = self.scan_rx.try_recv() {
            self.in_flight -= 1;
            if scan.generation != self.generation.load(Ordering::Relaxed) {
                continue;
            }
            self.loading = false;
            match scan.result {
                Ok((directory, entries)) => {
                    self.location = directory.to_string_lossy().into_owned();
                    self.directory = directory;
                    self.tabs[self.tab_index] = self.directory.clone();
                    self.entries = entries;
                    self.error.clear();
                }
                Err(error) => self.error = error.to_string(),
            }
        }
        self.dispatch_scan();
    }

    pub fn ready(&self) -> bool {
        !self.loading && self.error.is_empty()
    }

    #[cfg(test)]
    pub fn wait(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while self.loading {
            self.poll();
            assert!(std::time::Instant::now() < deadline, "Mapscan bleef hangen");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub fn state(&self) -> PanelState {
        PanelState {
            tabs: self.tabs.clone(),
            tab_index: self.tab_index,
            hidden: self.hidden,
            sort: self.sort,
            descending: self.descending,
        }
    }
    pub fn restore(&mut self, state: PanelState) {
        if state.tabs.is_empty() {
            return;
        }
        self.tabs = state.tabs.into_iter().take(32).collect();
        self.tab_index = state.tab_index.min(self.tabs.len() - 1);
        self.hidden = state.hidden;
        self.sort = state.sort;
        self.descending = state.descending;
        self.navigate(self.tabs[self.tab_index].clone());
    }
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self
                .selected_entry()
                .filter(|e| e.regular || e.directory)
                .map(|e| vec![e.path.clone()])
                .unwrap_or_default();
        }
        self.visible()
            .into_iter()
            .filter(|i| {
                self.marked.contains(i) && (self.entries[*i].regular || self.entries[*i].directory)
            })
            .map(|i| self.entries[i].path.clone())
            .collect()
    }
    pub fn single_transfer_source(&self) -> Option<(PathBuf, bool)> {
        if !self.ready() {
            return None;
        }
        let sources = self.selected_paths();
        if sources.len() != 1 {
            return None;
        }
        self.entries
            .iter()
            .find(|entry| entry.path == sources[0] && (entry.regular || entry.directory))
            .map(|entry| (entry.path.clone(), entry.directory))
    }

    pub fn select_all(&mut self) {
        self.marked = self
            .visible()
            .into_iter()
            .filter(|i| self.entries[*i].regular || self.entries[*i].directory)
            .collect();
    }
    pub fn toggle_mark(&mut self) {
        if let Some(index) = self.selected
            && !self.marked.remove(&index)
        {
            self.marked.insert(index);
        }
    }

    pub fn refresh(&mut self) {
        self.navigate(self.directory.clone());
    }
    pub fn parent(&mut self) {
        if let Some(parent) = self.directory.parent() {
            self.navigate(parent.to_path_buf());
        }
    }
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    fn visible(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        let mut indices: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                (self.hidden || !entry.name.starts_with('.'))
                    && entry.name.to_lowercase().contains(&filter)
            })
            .map(|(index, _)| index)
            .collect();
        indices.sort_by_cached_key(|index| {
            let entry = &self.entries[*index];
            let name = entry.name.to_lowercase();
            let key = match self.sort {
                Sort::Name => (0, name.clone()),
                Sort::Size => (entry.size, name.clone()),
                Sort::Extension => (
                    0,
                    entry
                        .path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                ),
            };
            // Keep directories first in either sort direction; path breaks display-name ties.
            (!entry.directory, key, name, entry.path.clone())
        });
        if self.descending {
            let split = indices.partition_point(|index| self.entries[*index].directory);
            indices[..split].reverse();
            indices[split..].reverse();
        }
        indices
    }

    fn selected_entry(&self) -> Option<&Entry> {
        let index = self.selected?;
        let entry = self.entries.get(index)?;
        if (!self.hidden && entry.name.starts_with('.'))
            || !entry
                .name
                .to_lowercase()
                .contains(&self.filter.to_lowercase())
        {
            return None;
        }
        Some(entry)
    }

    pub fn selected_file(&self) -> Option<PathBuf> {
        self.selected_entry()
            .filter(|entry| entry.regular)
            .map(|entry| entry.path.clone())
    }

    pub fn select_step(&mut self, down: bool) {
        let visible = self.visible();
        if visible.is_empty() {
            self.selected = None;
            return;
        }
        let position = self
            .selected
            .and_then(|index| visible.iter().position(|item| *item == index));
        let next = match position {
            Some(position) if down => (position + 1).min(visible.len() - 1),
            Some(position) => position.saturating_sub(1),
            None if down => 0,
            None => visible.len() - 1,
        };
        self.selected = Some(visible[next]);
        self.scroll_to_selection = true;
    }

    /// Returns a regular file to preview, never an executable to launch.
    pub fn activate(&mut self) -> Option<PathBuf> {
        let entry = self.selected_entry()?;
        let path = entry.path.clone();
        if entry.directory {
            self.navigate(path);
            None
        } else if entry.regular {
            Some(path)
        } else {
            None
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: usize,
        active: &mut usize,
        typing: &mut bool,
    ) -> Option<PathBuf> {
        let mut navigate = None;
        let mut preview = None;
        ui.heading(format!(
            "{}{}",
            if id == 0 { "Links" } else { "Rechts" },
            if *active == id { " · actief" } else { "" }
        ));
        let mut switch = None;
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            for (index, path) in self.tabs.iter().enumerate() {
                if ui
                    .selectable_label(
                        index == self.tab_index,
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy(),
                    )
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    switch = Some(index);
                }
            }
            if ui.button("+ Tab").clicked() && self.tabs.len() < 32 {
                self.tabs.push(self.directory.clone());
                switch = Some(self.tabs.len() - 1);
            }
            if ui
                .add_enabled(self.tabs.len() > 1, egui::Button::new("× Tab"))
                .clicked()
            {
                close = true;
            }
        });
        if close {
            self.tabs.remove(self.tab_index);
            self.tab_index = self.tab_index.min(self.tabs.len() - 1);
            switch = Some(self.tab_index);
        }
        if let Some(index) = switch {
            self.tab_index = index;
            navigate = Some(self.tabs[index].clone());
            *active = id;
        }
        ui.horizontal(|ui| {
            if ui.button("↑ Bovenliggende map").clicked() {
                navigate = self.directory.parent().map(|p| p.to_path_buf());
                *active = id;
            }
            if ui.button("Vernieuwen").clicked() {
                navigate = Some(self.directory.clone());
                *active = id;
            }
        });
        ui.horizontal(|ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.location)
                    .desired_width((ui.available_width() - 55.0).max(30.0))
                    .hint_text("Absoluut mappad"),
            );
            *typing |= response.has_focus() || response.lost_focus();
            if response.has_focus() {
                *active = id;
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Ga").clicked() || enter {
                navigate = Some(PathBuf::from(&self.location));
                *active = id;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Filter:");
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Deel van bestandsnaam")
                    .desired_width(180.0),
            );
            *typing |= response.has_focus() || response.lost_focus();
            if response.has_focus() {
                *active = id;
            }
            if ui.button("Wis").clicked() {
                self.filter.clear();
            }
        });
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("sort")
                .selected_text(match self.sort {
                    Sort::Name => "Naam",
                    Sort::Extension => "Extensie",
                    Sort::Size => "Grootte",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.sort, Sort::Name, "Naam");
                    ui.selectable_value(&mut self.sort, Sort::Extension, "Extensie");
                    ui.selectable_value(&mut self.sort, Sort::Size, "Grootte");
                });
            ui.checkbox(&mut self.descending, "Aflopend");
            ui.checkbox(&mut self.hidden, "Verborgen");
        });
        if self.loading {
            // No animated spinner: a blocked filesystem must not drive continuous GPU redraws.
            ui.label("Map lezen… Navigeren blijft mogelijk. macOS-toegang moet je zelf toestaan; geblokkeerde OS-aanroepen zijn niet direct annuleerbaar.");
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.error.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
        }
        let visible = self.visible();
        if self.selected.is_some_and(|index| !visible.contains(&index)) {
            self.selected = None;
        }
        ui.label(format!(
            "{} van {} items · {} geselecteerd (⌘klik / ⇧klik)",
            visible.len(),
            self.entries.len(),
            self.selected_paths().len()
        ));
        ui.separator();
        let row_height = ui.text_style_height(&egui::TextStyle::Button).max(20.0);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("files")
            .auto_shrink([false, false]);
        if self.scroll_to_selection {
            if let Some(position) = self
                .selected
                .and_then(|index| visible.iter().position(|i| *i == index))
            {
                scroll = scroll.vertical_scroll_offset(
                    position as f32 * (row_height + ui.spacing().item_spacing.y),
                );
            }
            self.scroll_to_selection = false;
        }
        scroll.show_rows(ui, row_height, visible.len(), |ui, range| {
            for row in range {
                let index = visible[row];
                let entry = &self.entries[index];
                let label = if entry.directory {
                    format!("[Map]  {}", entry.name)
                } else if entry.regular {
                    format!("{}   ·   {} bytes", entry.name, entry.size)
                } else {
                    format!("[Link/speciaal]  {}", entry.name)
                };
                let response = ui
                    .add_sized(
                        [ui.available_width(), row_height],
                        egui::Button::selectable(
                            self.selected == Some(index) || self.marked.contains(&index),
                            (label, egui::Atom::grow()),
                        )
                        .truncate(),
                    )
                    .on_hover_text(entry.path.to_string_lossy());
                if response.clicked() {
                    let modifiers = ui.input(|i| i.modifiers);
                    if modifiers.shift {
                        if let Some(anchor) = self
                            .selected
                            .and_then(|i| visible.iter().position(|v| *v == i))
                        {
                            self.marked
                                .extend(visible[anchor.min(row)..=anchor.max(row)].iter().copied());
                        }
                    } else if modifiers.command {
                        if !self.marked.remove(&index) {
                            self.marked.insert(index);
                        }
                    } else {
                        self.marked.clear();
                    }
                    self.selected = Some(index);
                    *active = id;
                }
                if response.double_clicked() {
                    self.selected = Some(index);
                    *active = id;
                    if entry.directory {
                        navigate = Some(entry.path.clone());
                    } else if entry.regular {
                        preview = Some(entry.path.clone());
                    }
                }
            }
        });
        if let Some(directory) = navigate {
            self.navigate(directory);
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn superseded_scans_never_publish_stale_rows_and_workers_are_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(b.join("latest.txt"), "x").unwrap();
        let mut panel = Panel::new(temp.path().into());
        panel.wait();
        panel.select_all();
        let old = panel.generation.load(Ordering::Relaxed);
        // Simulate two OS calls that have not returned; only the latest navigation may queue.
        panel.in_flight = 2;
        panel.navigate(a.clone());
        panel.navigate(b.clone());
        assert_eq!(panel.in_flight, 2);
        assert_eq!(panel.queued.as_ref().unwrap().1, b);
        assert!(!panel.ready());
        assert!(panel.selected_paths().is_empty());
        panel
            .scan_tx
            .send(Scan {
                generation: old + 1,
                result: Ok((a.clone(), vec![])),
            })
            .unwrap();
        panel
            .scan_tx
            .send(Scan {
                generation: old,
                result: Ok((a, vec![])),
            })
            .unwrap();
        panel.poll();
        assert_eq!(panel.directory, b);
        assert!(!panel.ready());
        assert!(panel.entries.is_empty());
        assert_eq!(panel.in_flight, 1);
        panel.wait();
        assert!(panel.ready());
        assert_eq!(panel.directory, b.canonicalize().unwrap());
        assert_eq!(panel.entries[0].name, "latest.txt");
        assert_eq!(panel.in_flight, 0);
    }

    #[test]
    fn multiselect_filters_and_tabs_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a.txt"), "a").unwrap();
        fs::write(temp.path().join("b.txt"), "b").unwrap();
        let mut panel = Panel::new(temp.path().to_path_buf());
        panel.wait();
        panel.select_all();
        assert_eq!(panel.selected_paths().len(), 2);
        panel.filter = "a.txt".into();
        assert_eq!(panel.selected_paths().len(), 1);
        panel.filter = "nothing".into();
        assert!(panel.selected_paths().is_empty());
        panel.filter.clear();
        panel.tabs.push(temp.path().to_path_buf());
        panel.tab_index = 1;
        panel.descending = true;
        let data = serde_json::to_vec(&panel.state()).unwrap();
        let mut restored = Panel::new(temp.path().to_path_buf());
        restored.restore(serde_json::from_slice(&data).unwrap());
        restored.wait();
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.tab_index, 1);
        assert!(restored.descending);
        assert!(restored.selected_paths().is_empty());
    }

    #[test]
    fn file_and_folder_labels_stay_left_aligned_in_wide_rows() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("alignment-file.txt"), "x").unwrap();
        fs::create_dir(temp.path().join("alignment-folder")).unwrap();
        let mut panel = Panel::new(temp.path().to_path_buf());
        panel.wait();
        let context = egui::Context::default();
        for width in [450.0, 900.0] {
            for selected in [None, Some(0), Some(1)] {
                panel.selected = selected;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    ..Default::default()
                };
                let mut left = 0.0;
                let output = context.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        left = ui.cursor().left();
                        panel.show(ui, 0, &mut 0, &mut false);
                    });
                });
                let labels: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::epaint::Shape::Text(text) = &shape.shape
                            && text.galley.text().contains("alignment-")
                        {
                            Some(text.pos.x)
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(labels.len(), 2, "Both file and folder must be rendered");
                for x in labels {
                    assert!(
                        (left..=left + 12.0).contains(&x),
                        "Row text at {x}, expected near left edge {left}, width {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn navigation_filter_sort_and_keyboard_keep_selection_safe() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a.txt"), "lang bestand").unwrap();
        fs::write(temp.path().join("b.rs"), "x").unwrap();
        fs::write(temp.path().join(".hidden"), "h").unwrap();
        fs::create_dir(temp.path().join("z-map")).unwrap();
        let mut panel = Panel::new(temp.path().to_path_buf());
        panel.wait();
        assert!(panel.error.is_empty());
        assert!(panel.entries[panel.visible()[0]].directory);
        panel.hidden = false;
        assert_eq!(panel.visible().len(), 3);
        panel.select_step(true);
        assert!(panel.selected_file().is_none());
        panel.select_step(true);
        assert_eq!(panel.selected_file().unwrap().file_name().unwrap(), "a.txt");
        panel.filter = "B.RS".into();
        assert!(panel.selected_file().is_none());
        panel.select_step(true);
        assert_eq!(panel.selected_file().unwrap().file_name().unwrap(), "b.rs");
        panel.filter.clear();
        panel.sort = Sort::Size;
        assert_eq!(panel.entries[panel.visible()[1]].name, "b.rs");
        panel.descending = true;
        assert!(panel.entries[panel.visible()[0]].directory);
        assert_eq!(panel.entries[panel.visible()[1]].name, "a.txt");
        panel.sort = Sort::Extension;
        panel.descending = false;
        assert_eq!(panel.entries[panel.visible()[1]].name, "b.rs");
        let previous = panel.directory.clone();
        panel.navigate(previous.join("ontbreekt"));
        assert!(!panel.ready());
        assert!(panel.selected_paths().is_empty());
        panel.wait();
        assert!(!panel.error.is_empty());
        panel.parent();
        panel.wait();
        assert_eq!(panel.directory, previous);
        panel.selected = Some(panel.visible()[0]);
        assert!(panel.activate().is_none());
        panel.wait();
        assert!(panel.error.is_empty());
        assert_eq!(panel.count(), 0);
        panel.parent();
        panel.wait();
        assert_eq!(panel.directory, previous);
    }
}
