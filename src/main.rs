mod archive;
mod archive_edit;
mod archive_move;
mod archive_relay;
mod archive_save;
mod archive_writeback;
mod attributes;
#[cfg(test)]
mod browser_panels_tests;
mod checksums;
mod chrome;
mod codec;
mod commands;
mod comments;
mod config;
mod dispatch;
mod editor;
mod encoding;
mod files;
mod form;
mod jobs;
#[cfg(test)]
mod ftp_test;
mod mask;
mod operations;
mod panel;
mod rar_archive;
mod recovery;
mod remote_browser;
mod remote_relay;
mod remote_tree;
mod remote_upload;
mod resume_copy;
mod resume_tree;
mod sandbox;
mod search;
mod settings;
mod seven_archive;
mod sftp;
mod split;
mod sync;
mod system;
mod tar_archive;
mod toolbox;
mod tools;
mod tree;
mod update;
mod work;

use eframe::egui;
use operations::{Conflict, Control};
use panel::Panel;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc},
    time::Duration,
};
use work::Work;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    View,
    Edit,
    NewFile,
    Copy,
    Move,
    Rename,
    Mkdir,
    Refresh,
    Trash,
    Tools,
}

fn function_action(key: egui::Key, shift: bool) -> Option<Action> {
    match (key, shift) {
        (egui::Key::F3, false) => Some(Action::View),
        (egui::Key::F4, false) => Some(Action::Edit),
        (egui::Key::F4, true) => Some(Action::NewFile),
        (egui::Key::F5, false) => Some(Action::Copy),
        (egui::Key::F6, false) => Some(Action::Move),
        (egui::Key::F6, true) => Some(Action::Rename),
        (egui::Key::F7, false) => Some(Action::Mkdir),
        (egui::Key::F8, false) => Some(Action::Trash),
        _ => None,
    }
}

enum Dialog {
    Transfer {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        moving: bool,
        conflict: Conflict,
    },
    Execute {
        work: Work,
        summary: String,
    },
    Rename {
        source: PathBuf,
        name: String,
    },
    Mkdir {
        directory: PathBuf,
        name: String,
    },
}

enum Job {
    Rename(PathBuf, String),
    Mkdir(PathBuf, String),
    Preview(PathBuf),
    ArchivePreview(archive::Source, archive::Entry),
    RemotePreview(tools::Remote, remote_browser::Entry),
    Edit(PathBuf),
    Restore(PathBuf),
    Save(Box<editor::Document>, Option<PathBuf>),
    Work(Work),
    Sys(jobs::SysJob),
}

impl Job {
    fn label(&self) -> String {
        match self {
            Self::Work(work) => work.summary(),
            Self::Sys(job) => job.summary(),
            Self::RemotePreview(remote, entry) => format!(
                "Extern voorbeeld: {}:{}{}",
                remote.server, remote.path, entry.name
            ),
            Self::ArchivePreview(source, entry) => format!(
                "Archieflid openen: {} / {}",
                source.display_path.display(),
                entry.path.display()
            ),
            Self::Rename(path, name) => format!("Hernoemen: {} → {name}", path.display()),
            Self::Mkdir(path, name) => format!("Map maken: {}", path.join(name).display()),
            Self::Preview(path) | Self::Edit(path) | Self::Restore(path) => {
                format!("Openen: {}", path.display())
            }
            Self::Save(document, target) => format!(
                "Opslaan: {}",
                target.as_ref().unwrap_or(&document.path).display()
            ),
        }
    }
}

fn clipped(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{} [afgekapt]", &text[..end]),
        None => text.to_owned(),
    }
}

struct Queued {
    id: u64,
    job: Job,
}

struct Preview {
    path: PathBuf,
    text: String,
}
enum Outcome {
    Archive(archive::Browser),
    NestedArchive(archive::Browser),
    RemoteBrowser(remote_browser::Browser),
    Message(String),
    Preview(Preview),
    Edit(editor::Document),
    Saved(editor::Document),
    Report(work::Output),
    TransferReport(work::Output),
    Sys(jobs::SysResult),
    Image {
        path: PathBuf,
        size: [usize; 2],
        rgba: Vec<u8>,
    },
}

struct App {
    panels: [Panel; 2],
    active: usize,
    typing: bool,
    dialog: Option<Dialog>,
    preview: Option<Preview>,
    archive: Option<archive::Browser>,
    browser_side: usize,
    remote_browser: Option<remote_browser::Browser>,
    other_archive: Option<archive::Browser>,
    other_remote_browser: Option<remote_browser::Browser>,
    editor: Option<editor::Editor>,
    pending: Option<mpsc::Receiver<Result<Outcome, String>>>,
    status: String,
    protected: Vec<PathBuf>,
    smoke_frames: Option<u32>,
    control: Arc<Control>,
    report: Option<work::Output>,
    image: Option<(PathBuf, egui::TextureHandle)>,
    toolbox: Option<toolbox::Toolbox>,
    favorites: Vec<PathBuf>,
    plugins: Vec<PathBuf>,
    connections: Vec<settings::Connection>,
    settings_path: Option<PathBuf>,
    _settings_lock: Option<std::fs::File>,
    queue: VecDeque<Queued>,
    next_queue_id: u64,
    queue_paused: bool,
    remember_queue: bool,
    queue_review_required: bool,
    queue_reviewed: bool,
    active_transfer: Option<settings::Transfer>,
    interrupted_transfer: Option<settings::Transfer>,
    tasks_open: bool,
    history: VecDeque<(String, String)>,
    active_task: Option<(String, std::time::Instant)>,
    tc: dispatch::State,
}

impl App {
    fn new(start: PathBuf, smoke: bool) -> Self {
        Self {
            panels: [Panel::new(start.clone()), Panel::new(start)],
            active: 0,
            typing: false,
            dialog: None,
            preview: None,
            archive: None,
            browser_side: 0,
            remote_browser: None,
            other_archive: None,
            other_remote_browser: None,
            editor: None,
            pending: None,
            status: ""
                .into(),
            protected: files::protected_roots(),
            smoke_frames: smoke.then_some(0),
            control: Arc::new(Control::default()),
            report: None,
            image: None,
            toolbox: None,
            favorites: vec![],
            plugins: vec![],
            connections: vec![],
            settings_path: None,
            _settings_lock: None,
            queue: VecDeque::new(),
            next_queue_id: 0,
            queue_paused: false,
            remember_queue: false,
            queue_review_required: false,
            queue_reviewed: false,
            active_transfer: None,
            interrupted_transfer: None,
            tasks_open: false,
            history: VecDeque::new(),
            active_task: None,
            tc: dispatch::State::default(),
        }
    }

    fn idle(&self) -> bool {
        self.pending.is_none() && self.browsing()
    }

    fn has_browser(&self) -> bool {
        self.browser_at(0) || self.browser_at(1)
    }

    fn browser_at(&self, side: usize) -> bool {
        if side == self.browser_side {
            self.archive.is_some() || self.remote_browser.is_some()
        } else {
            self.other_archive.is_some() || self.other_remote_browser.is_some()
        }
    }

    fn select_browser_side(&mut self, side: usize) -> bool {
        if side == self.browser_side {
            return true;
        }
        // ponytail: one worker; its result stays pinned to this slot until acknowledged.
        if self.pending.is_some() {
            return false;
        }
        std::mem::swap(&mut self.archive, &mut self.other_archive);
        std::mem::swap(&mut self.remote_browser, &mut self.other_remote_browser);
        self.browser_side = side;
        true
    }

    fn browsing(&self) -> bool {
        !self.has_browser() && self.panels_unblocked()
    }

    /// A text field anywhere (settings, command browser, palette, dialogs) owns the keyboard.
    fn text_focused(context: &egui::Context) -> bool {
        context.memory(|m| m.focused()).is_some_and(|id| egui::text_edit::TextEditState::load(context, id).is_some())
    }

    fn panels_unblocked(&self) -> bool {
        self.dialog.is_none()
            && self.preview.is_none()
            && self.editor.is_none()
            && self.report.is_none()
            && self.image.is_none()
            && self.toolbox.is_none()
            && self.tc.win.is_none()
    }

    fn action_ready(&self, action: Action) -> bool {
        if self.has_browser() {
            if action == Action::Copy
                && self.browser_at(1 - self.active)
                && self.browser_at(self.active)
            {
                return self.panels_unblocked() && self.pending.is_none() && self.queue.is_empty();
            }
            let local = if self.browser_at(self.active) {
                1 - self.active
            } else {
                self.active
            };
            return !self.browser_at(local)
                && (action == Action::Copy
                    || (action == Action::Move
                        && self.browser_at(self.active)
                        && (if self.active == self.browser_side {
                            self.archive.as_ref()
                        } else {
                            self.other_archive.as_ref()
                        })
                        .is_some_and(archive::Browser::can_save))
                    || (matches!(action, Action::View | Action::Tools) && local == self.active))
                && self.panels_unblocked()
                && self.pending.is_none()
                && self.queue.is_empty()
                && self.panels[local].ready();
        }
        if (self.pending.is_some() || !self.queue.is_empty())
            && !matches!(action, Action::Copy | Action::Move | Action::Refresh)
        {
            return false;
        }
        action == Action::Refresh
            || (self.panels[self.active].ready()
                && (!matches!(action, Action::Copy | Action::Move | Action::Tools)
                    || self.panels[1 - self.active].ready()))
    }

    fn request(&mut self, action: Action, context: &egui::Context) {
        let local_read = self.has_browser()
            && !self.browser_at(self.active)
            && matches!(action, Action::View | Action::Tools);
        if self.has_browser() && !local_read {
            if self.pending.is_none() {
                let side = if self.browser_at(self.active) {
                    self.active
                } else {
                    1 - self.active
                };
                self.select_browser_side(side);
            }
            if !self.panels_unblocked() || self.pending.is_some() || !self.queue.is_empty() {
                return;
            }
            if action == Action::Move {
                if self.active != self.browser_side || !self.action_ready(action) {
                    self.status = "F6 vereist een actieve schrijfbare archiefbrowser tegenover een geladen lokaal paneel; andere browserroutes worden nog niet ondersteund".into();
                } else if let Some(browser) = &self.archive {
                    if let Some(archive::Event::Extract(paths, name)) = browser.copy_event() {
                        match files::rename_target(
                            &self.panels[1 - self.browser_side]
                                .directory
                                .join("placeholder"),
                            &name,
                        )
                        .and_then(|destination| {
                            archive_move::Plan::new(browser, paths, destination)
                        }) {
                            Ok(plan) => self.confirm(Work::ArchiveMoveCopy(Box::new(plan))),
                            Err(error) => self.status = format!("F6: {error}"),
                        }
                    } else {
                        self.status = "F6: vink eerst archiefbestanden of mappen aan".into();
                    }
                } else {
                    self.status = "F6: externe bronverwijdering wordt nog niet ondersteund".into();
                }
                return;
            }
            if action != Action::Copy {
                return;
            }
            if !self.action_ready(action) {
                self.status =
                    "Wacht tot de benodigde lokale panelen/browsers geladen zijn voor F5".into();
                return;
            }
            if let Some(browser) = &self.archive {
                if self.active != self.browser_side {
                    self.handle_browser_events(
                        context,
                        None,
                        Some((true, Some(archive::Event::Import))),
                    );
                    return;
                }
                if let Some(event) = browser.copy_event() {
                    self.handle_browser_events(context, None, Some((true, Some(event))));
                } else {
                    self.status = "Vink eerst archiefbestanden of mappen aan voor F5".into();
                }
            } else if let Some(browser) = &self.remote_browser {
                let event = if self.active == self.browser_side {
                    browser.copy_event()
                } else {
                    Some(browser.upload_event())
                };
                if let Some(event) = event {
                    self.handle_browser_events(context, Some((true, Some(event))), None);
                } else {
                    self.status = "Vink eerst externe bestanden of mappen aan voor F5".into();
                }
            }
            return;
        }
        if !self.browsing() && !local_read {
            return;
        }
        if !self.action_ready(action) {
            self.status =
                "Wacht tot de benodigde panelen geladen zijn, of navigeer naar een andere map."
                    .into();
            return;
        }
        if action == Action::Refresh {
            for panel in &mut self.panels {
                panel.refresh();
            }
            return;
        }
        if action == Action::Tools {
            let mut toolbox = toolbox::Toolbox::default();
            toolbox.connections = self.connections.clone();
            self.toolbox = Some(toolbox);
            return;
        }
        if action == Action::Trash {
            let sources = self.panels[self.active].selected_paths();
            if !sources.is_empty() {
                self.confirm(Work::Trash(sources));
            }
            return;
        }
        if action == Action::NewFile {
            self.editor = Some(editor::Editor::new(editor::Document::new(
                self.panels[self.active].directory.join("Naamloos.txt"),
            )));
            return;
        }
        if action == Action::Mkdir {
            self.dialog = Some(Dialog::Mkdir {
                directory: self.panels[self.active].directory.clone(),
                name: String::new(),
            });
            return;
        }
        if matches!(action, Action::View | Action::Edit) {
            if let Some(source) = self.panels[self.active].selected_file() {
                if local_read {
                    self.select_browser_side(self.active);
                }
                self.start(
                    if action == Action::Edit {
                        Job::Edit(source)
                    } else {
                        Job::Preview(source)
                    },
                    context.clone(),
                );
            } else {
                self.status = "Selecteer een gewoon bestand voor de viewer.".into();
            }
            return;
        }
        let sources = self.panels[self.active].selected_paths();
        let Some(source) = sources.first().cloned() else {
            self.status = "Selecteer eerst een bestand of map.".into();
            return;
        };
        match action {
            Action::Copy | Action::Move => {
                self.dialog = Some(Dialog::Transfer {
                    sources,
                    destination: self.panels[1 - self.active].directory.clone(),
                    conflict: Conflict::Stop,
                    moving: action == Action::Move,
                });
            }
            Action::Rename => {
                if sources.len() != 1 {
                    self.status =
                        "Gebruik Gereedschappen → Hernoemen voor meerdere items.".into();
                    return;
                }
                let name = source.file_name().unwrap().to_string_lossy().into_owned();
                self.dialog = Some(Dialog::Rename { source, name });
            }
            _ => {}
        }
    }

    fn confirm(&mut self, work: Work) {
        let summary = work.summary();
        self.dialog = Some(Dialog::Execute { work, summary });
    }

    fn persist(&mut self) -> bool {
        if let Some(path) = &self.settings_path {
            let settings = settings::Settings {
                panels: self.panels.iter().map(Panel::state).collect(),
                favorites: self.favorites.clone(),
                plugins: self.plugins.clone(),
                connections: self.connections.clone(),
                remember_queue: self.remember_queue,
                queue: if self.remember_queue {
                    self.queue
                        .iter()
                        .filter_map(|q| {
                            if let Job::Work(work) = &q.job {
                                settings::Transfer::from_work(work)
                            } else {
                                None
                            }
                        })
                        .collect()
                } else {
                    vec![]
                },
                config: self.tc.config.clone(),
                in_flight: if self.remember_queue {
                    self.active_transfer
                        .clone()
                        .or_else(|| self.interrupted_transfer.clone())
                } else {
                    None
                },
            };
            match settings::save(path, &settings) {
                Ok(()) => {
                    self.status = "Instellingen en ingeschakelde wachtrij opgeslagen".into();
                    return true;
                }
                Err(e) => {
                    self.status = format!("Niet opgeslagen; vorige schijfversie blijft staan: {e}");
                }
            }
        } else {
            self.status = "Opslag niet beschikbaar; herstel eerst het instellingenbestand".into();
        }
        false
    }

    fn save_queue(&mut self) -> bool {
        if self.remember_queue && !self.persist() {
            self.queue_paused = true;
            self.tasks_open = true;
            return false;
        }
        if self.queue.is_empty()
            && self.interrupted_transfer.is_none()
            && self.active_transfer.is_none()
        {
            self.queue_review_required = false;
            self.queue_reviewed = false;
        }
        true
    }

    fn resume_reviewed_queue(&mut self) -> bool {
        if !self.queue_reviewed
            || self.interrupted_transfer.is_some()
            || self.pending.is_some()
            || !self.save_queue()
        {
            return false;
        }
        self.queue_review_required = false;
        self.queue_paused = false;
        self.queue_reviewed = false;
        true
    }

    fn restore_queue(&mut self, settings: &mut settings::Settings) {
        self.remember_queue = settings.remember_queue;
        for transfer in std::mem::take(&mut settings.queue) {
            self.next_queue_id += 1;
            self.queue.push_back(Queued {
                id: self.next_queue_id,
                job: Job::Work(transfer.work()),
            });
        }
        self.interrupted_transfer = settings.in_flight.take();
        self.queue_review_required = !self.queue.is_empty() || self.interrupted_transfer.is_some();
        if self.queue_review_required {
            self.queue_paused = true;
            self.tasks_open = true;
            self.status = "Wachtrij hersteld en geblokkeerd: controleer bron/doel en eventuele onderbroken overdracht".into();
        }
    }

    fn start(&mut self, job: Job, context: egui::Context) {
        if self.pending.is_some()
            || !self.queue.is_empty()
            || (self.queue_review_required && matches!(job, Job::Work(Work::Transfer { .. })))
        {
            if matches!(job, Job::Work(Work::Transfer { .. })) && self.queue.len() < 32 {
                self.next_queue_id += 1;
                self.queue.push_back(Queued {
                    id: self.next_queue_id,
                    job,
                });
                self.tasks_open = true;
                self.status = "Opdracht bevestigd en aan wachtrij toegevoegd.".into();
                self.queue_reviewed = false;
                self.save_queue();
            } else {
                self.status = "Opdracht niet gestart: wachtrij bezet/vol. Alleen kopiëren/verplaatsen kan worden ingepland.".into();
            }
            return;
        }
        self.launch(job, context);
    }

    fn pump_queue(&mut self, context: &egui::Context) {
        if self.idle()
            && !self.queue_paused
            && !self.queue_review_required
            && self.interrupted_transfer.is_none()
            && let Some(job) = self.queue.pop_front()
        {
            self.launch(job.job, context.clone());
        }
    }

    fn launch(&mut self, job: Job, context: egui::Context) {
        if let Job::Work(work @ Work::Transfer { .. }) = &job {
            self.active_transfer = settings::Transfer::from_work(work);
            if !self.save_queue() {
                self.active_transfer = None;
                self.next_queue_id += 1;
                self.queue.push_front(Queued {
                    id: self.next_queue_id,
                    job,
                });
                return;
            }
        }
        if !self.has_browser() {
            self.browser_side = self.active;
        }
        self.active_task = Some((job.label(), std::time::Instant::now()));
        self.control = Arc::new(Control::default());
        let control = self.control.clone();
        let protected = self.protected.clone();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = "Bezig…".into();
        std::thread::spawn(move || {
            let result = match job {
                Job::Sys(job) => jobs::run(job, &protected, &control).map(Outcome::Sys),
                Job::Rename(source, name) => files::rename_file(&source, &name, &protected)
                    .map(|path| Outcome::Message(format!("Hernoemd: {}", path.display()))),
                Job::Mkdir(directory, name) => {
                    files::create_directory(&directory, &name, &protected)
                        .map(|path| Outcome::Message(format!("Map aangemaakt: {}", path.display())))
                }
                Job::Preview(path) if archive::supported(&path) => {
                    // Too large or not matching its extension: fall back to the plain text/hex viewer.
                    archive::Browser::load(&path, &control).map(Outcome::Archive).or_else(|error| {
                        if control.cancelled.load(Ordering::Relaxed) {
                            return Err(error);
                        }
                        tools::view(&path).map(|view| match view {
                            tools::View::Text(text) => Outcome::Preview(Preview { path, text: format!("[Niet als archief geopend: {error}]\n\n{text}") }),
                            tools::View::Image { size, rgba } => Outcome::Image { path, size, rgba },
                        })
                    })
                }
                Job::Preview(path) => tools::view(&path).map(|view| match view {
                    tools::View::Text(text) => Outcome::Preview(Preview { path, text }),
                    tools::View::Image { size, rgba } => Outcome::Image { path, size, rgba },
                }),
                Job::Work(Work::Remote(remote)) if remote.action == tools::RemoteAction::Browse => {
                    remote_browser::Browser::load(remote, &control).map(Outcome::RemoteBrowser)
                }
                Job::Work(Work::ZipList(path) | Work::TarList(path)) => {
                    archive::Browser::load(&path, &control).map(Outcome::Archive)
                }
                Job::RemotePreview(remote, entry) => {
                    remote_browser::preview(&remote, &entry, &control).map(|view| {
                        let path = PathBuf::from(format!(
                            "{}:{}{}",
                            remote.server, remote.path, entry.name
                        ));
                        match view {
                            tools::View::Text(text) => Outcome::Preview(Preview { path, text }),
                            tools::View::Image { size, rgba } => {
                                Outcome::Image { path, size, rgba }
                            }
                        }
                    })
                }
                Job::ArchivePreview(source, entry) if archive::supported(&entry.path) => {
                    archive::nested(&source, &entry, &control).map(Outcome::NestedArchive)
                }
                Job::ArchivePreview(source, entry) => archive::preview(&source, &entry, &control)
                    .map(|view| {
                        let path = source.display_path.join(&entry.path);
                        match view {
                            tools::View::Text(text) => Outcome::Preview(Preview { path, text }),
                            tools::View::Image { size, rgba } => {
                                Outcome::Image { path, size, rgba }
                            }
                        }
                    }),
                Job::Edit(path) => editor::Document::load(&path, &protected).map(Outcome::Edit),
                Job::Restore(path) => recovery::restore(&path).map(Outcome::Edit),
                Job::Save(document, target) => match target {
                    Some(path) => document.save_as(&path, &protected, &control),
                    None => document.save(&protected, &control),
                }
                .map(Outcome::Saved),
                Job::Work(work) => {
                    let transfer = matches!(work, Work::Transfer { .. });
                    work::run(work, &protected, &control).map(|result| {
                        if transfer {
                            Outcome::TransferReport(result)
                        } else {
                            Outcome::Report(result)
                        }
                    })
                }
            }
            .map_err(|error| error.to_string());
            let _ = tx.send(result);
            context.request_repaint();
        });
    }

    fn poll(&mut self, context: &egui::Context) {
        let Some(receiver) = &self.pending else {
            return;
        };
        let mut outcome = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("Bestandsbewerking onverwacht beëindigd".into())
            }
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.pending = None;
        let queue_save_error = if self.active_transfer.take().is_some() && !self.save_queue() {
            Some(self.status.clone())
        } else {
            None
        };
        if self.control.cancelled.load(Ordering::Relaxed)
            && (matches!(
                &outcome,
                Ok(Outcome::Archive(_)
                    | Outcome::NestedArchive(_)
                    | Outcome::RemoteBrowser(_)
                    | Outcome::Preview(_)
                    | Outcome::Image { .. })
            ) || matches!(&outcome, Ok(Outcome::Report(report)) if matches!(report.follow_up.as_deref(), Some(Work::RemoteRelayUpload(_) | Work::ArchiveImport(_)))))
        {
            outcome = Err("Leesopdracht geannuleerd; resultaat niet geopend".into());
        }
        if let Some((label, start)) = self.active_task.take() {
            let result = match &outcome {
                Err(error) => format!("FOUT: {}", clipped(error, 4096)),
                Ok(Outcome::TransferReport(output)) => output.text.clone(),
                Ok(Outcome::Message(message)) => message.clone(),
                _ => "Voltooid".into(),
            };
            let events = self
                .control
                .events
                .lock()
                .unwrap()
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            let heading = format!(
                "{} · {} · {} s",
                if outcome.is_ok() { "OK" } else { "FOUT" },
                clipped(&label, 180),
                start.elapsed().as_secs()
            );
            let details = format!(
                "{}\n{result}\nVoortgangsteller: {} items, {} bytes.\nLaatste maximaal 100 deelstappen; staging-stappen zijn pas definitief na publicatie. Geen rollback.\n{events}",
                clipped(&label, 4096),
                self.control.items.load(Ordering::Relaxed),
                self.control.bytes.load(Ordering::Relaxed)
            );
            if self.history.len() == 50 {
                self.history.pop_back();
            }
            self.history.push_front((heading, details));
        }
        match outcome {
            Ok(Outcome::RemoteBrowser(mut browser)) => {
                if let Some(old) = &self.remote_browser {
                    browser.inherit(old);
                }
                self.archive = None;
                self.remote_browser = Some(browser);
                self.status = "Externe bestandsbrowser · lijst geladen".into();
            }
            Ok(Outcome::Archive(browser)) => {
                self.remote_browser = None;
                self.archive = Some(browser);
                self.status = "Archiefbrowser · alleen-lezen".into();
            }
            Ok(Outcome::NestedArchive(mut browser)) => {
                if let Some(parent) = self.archive.take() {
                    browser.parent = Some(Box::new(parent));
                    self.archive = Some(browser);
                    self.status = "Genest archief · private momentopname · alleen-lezen".into();
                } else {
                    self.status =
                        "Bovenliggend archief gesloten; genest resultaat niet geopend".into();
                }
            }
            Ok(Outcome::Edit(document)) => {
                self.editor = Some(editor::Editor::new(document));
                self.status = "Teksteditor · UTF-8 · maximaal 1 MiB".into();
            }
            Ok(Outcome::Saved(document)) => {
                if let Some(editor) = &mut self.editor {
                    editor.document = document;
                }
                self.status = "Tekst atomisch opgeslagen".into();
                for panel in &mut self.panels {
                    panel.refresh();
                }
            }
            Ok(Outcome::Preview(preview)) => {
                self.preview = Some(preview);
                self.status = "Tekstviewer · alleen-lezen".into();
                if self.tc.viewer_encoding.is_some() {
                    self.reencode_preview();
                }
            }
            Ok(Outcome::Sys(result)) => self.handle_sys(result, context),
            Ok(Outcome::Message(message)) => {
                self.status = message;
                for panel in &mut self.panels {
                    panel.refresh();
                }
            }
            Ok(Outcome::TransferReport(report)) => {
                self.status = report.text;
                for panel in &mut self.panels {
                    panel.refresh();
                }
            }
            Ok(Outcome::Report(mut report)) => {
                if let Some(document) = report.editor.take() {
                    self.editor = Some(editor::Editor::new(document));
                    self.status = report.text;
                } else {
                    self.report = Some(report);
                    self.status = "Taak voltooid".into();
                }
                for panel in &mut self.panels {
                    panel.refresh();
                }
            }
            Ok(Outcome::Image { path, size, rgba }) => {
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                self.image = Some((
                    path,
                    context.load_texture("preview", image, egui::TextureOptions::LINEAR),
                ));
                self.status = "Afbeeldingsviewer — alleen-lezen".into();
            }
            Err(error) => {
                self.queue_paused = true;
                if !self.queue.is_empty() {
                    self.tasks_open = true;
                }
                self.status = format!(
                    "Fout: {} Reeds voltooide items blijven behouden; wachtrij gepauzeerd. Zie Taken voor details.",
                    clipped(&error, 800)
                );
                for panel in &mut self.panels {
                    panel.refresh();
                }
            }
        }
        if let Some(error) = queue_save_error {
            self.status.push_str(&format!(" · {error}"));
        }
    }

    fn close_archive(&mut self, all: bool) {
        if self.pending.is_some() {
            self.control.cancelled.store(true, Ordering::Relaxed);
        }
        self.archive = self.archive.take().and_then(|mut browser| {
            if all {
                None
            } else {
                browser.parent.take().map(|parent| *parent)
            }
        });
    }

    fn shortcuts(&mut self, context: &egui::Context) {
        if self.panels[self.active].quick.is_some()
            && context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.panels[self.active].quick = None;
            return;
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.dialog.take().is_some() || self.report.take().is_some() {
                return;
            }
            if self.preview.take().is_some() || self.image.take().is_some() {
                return;
            }
            if self.tasks_open {
                self.tasks_open = false;
                return;
            }
            if self.has_browser() {
                let side = if self.browser_at(self.active) {
                    self.active
                } else {
                    1 - self.active
                };
                if !self.select_browser_side(side) {
                    return;
                }
            }
            if self.archive.is_some() {
                self.close_archive(false);
                return;
            }
            if self.remote_browser.take().is_some() && self.pending.is_some() {
                self.control.cancelled.store(true, Ordering::Relaxed);
            }
            self.dialog = None;
            self.preview = None;
            self.report = None;
            self.toolbox = None;
            self.image = None;
            self.tasks_open = false;
            if self.pending.is_none()
                && let Some(editor) = &mut self.editor
            {
                editor.request_close(false);
            }
        }
        // Never treat typing in path/filter/name/viewer widgets as file commands.
        if !self.panels_unblocked()
            || self.tasks_open
            || self.typing
            || self.tc.cmd_focused
            || Self::text_focused(context)
            || context.input(|i| i.pointer.any_pressed())
        {
            return;
        }
        let modifiers = context.input(|i| i.modifiers);
        if self.has_browser() {
            if modifiers == egui::Modifiers::CTRL
                && context.input_mut(|i| i.consume_key(modifiers, egui::Key::Tab))
            {
                self.active = 1 - self.active;
                context.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
                return;
            }
            if modifiers != egui::Modifiers::NONE {
                return;
            }
            if context.input_mut(|i| i.consume_key(modifiers, egui::Key::F3)) {
                self.request(Action::View, context);
            } else if context.input_mut(|i| i.consume_key(modifiers, egui::Key::F5)) {
                self.request(Action::Copy, context);
            } else if context.input_mut(|i| i.consume_key(modifiers, egui::Key::F6)) {
                self.request(Action::Move, context);
            } else if !self.browser_at(self.active)
                && self.action_ready(Action::View)
                && context.input_mut(|i| i.consume_key(modifiers, egui::Key::Enter))
                && let Some(path) = self.panels[self.active].activate()
            {
                self.select_browser_side(self.active);
                self.start(Job::Preview(path), context.clone());
            }
            return;
        }
        if self.tc_keys(context) {
            return;
        }
        if modifiers.command && context.input_mut(|i| i.consume_key(modifiers, egui::Key::A)) {
            self.panels[self.active].select_all();
            return;
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            self.panels[self.active].toggle_mark();
            return;
        }
        if modifiers.command && context.input_mut(|i| i.consume_key(modifiers, egui::Key::R)) {
            self.request(Action::Refresh, context);
            return;
        }
        if modifiers.command || modifiers.ctrl || modifiers.alt {
            return;
        }
        for key in [
            egui::Key::F3,
            egui::Key::F4,
            egui::Key::F5,
            egui::Key::F6,
            egui::Key::F7,
            egui::Key::F8,
        ] {
            if context.input_mut(|i| i.consume_key(modifiers, key)) {
                if let Some(action) = function_action(key, modifiers.shift) {
                    self.request(action, context);
                }
                return;
            }
        }
        if context.input_mut(|i| i.consume_key(modifiers, egui::Key::Tab)) {
            self.active = 1 - self.active;
            return;
        }
        if modifiers.shift {
            return;
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
            self.panels[self.active].select_step(true);
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
            self.panels[self.active].select_step(false);
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
            self.panels[self.active].parent();
        }
        if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
            && let Some(path) = self.panels[self.active].activate()
        {
            self.start(Job::Preview(path), context.clone());
        }
    }

    fn draw(&mut self, context: &egui::Context) {
        for panel in &mut self.panels {
            panel.poll();
        }
        if context.input(|i| i.viewport().close_requested()) && self.tc.config.confirm_exit && !self.tc.exit_ok {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.tc.win = Some(dispatch::Win::Menu {
                title: "Vernier afsluiten?".into(),
                items: vec![("Afsluiten".into(), dispatch::MenuAction::Run("EXITNOW".into()))],
            });
        } else if context.input(|i| i.viewport().close_requested()) {
            self.queue_paused = true;
            if self.pending.is_some() || (!self.queue.is_empty() && !self.remember_queue) {
                context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.tasks_open = true;
                self.status =
                    "Laat de lopende taak afronden/annuleer hem. Bewaar de wachtende wachtrij of wis die voor afsluiten."
                        .into();
            } else if let Some(editor) = &mut self.editor
                && editor.document.dirty()
            {
                context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                editor.request_close(true);
            } else if self.remember_queue {
                self.queue_paused = true;
                if !self.persist() {
                    context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    self.tasks_open = true;
                }
            }
        }
        self.poll(context);
        self.tick(context);
        self.update_tick(context);
        self.external_drops(context);
        self.pump_queue(context);
        self.shortcuts(context);
        self.tc_top(context);
        self.update_bar(context);
        let directory = &self.panels[self.active].directory;
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let parent = directory.parent().map(|p| match p.strip_prefix(&home) {
            Ok(rest) if !home.as_os_str().is_empty() => PathBuf::from("~").join(rest).display().to_string(),
            _ => p.display().to_string(),
        });
        let name = directory.file_name().map_or("/".into(), |n| n.to_string_lossy());
        let title = parent.map_or(format!("{name} — Vernier"), |p| format!("{name} — {}", p.trim_end_matches('/')));
        if self.tc.title != title {
            context.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.tc.title = title;
        }
        if self.tc.config.key_buttons {
            egui::TopBottomPanel::bottom("fkeys").show_separator_line(false).frame(egui::Frame::new().fill(context.style().visuals.panel_fill).inner_margin(egui::Margin::symmetric(6, 5))).show(context, |ui| {
                ui.add_enabled_ui(self.panels_unblocked(), |ui| {
                    let selected = !self.panels[self.active].selected_paths().is_empty();
                    let keys = [
                        ("F3", "Bekijken", Action::View),
                        ("F4", "Bewerken", Action::Edit),
                        ("F5", "Kopiëren", Action::Copy),
                        ("F6", "Verplaatsen", Action::Move),
                        ("⇧F6", "Hernoemen", Action::Rename),
                        ("F7", "Nieuwe map", Action::Mkdir),
                        ("⇧F4", "Nieuw bestand", Action::NewFile),
                        ("F8", "Prullenmand", Action::Trash),
                        ("", "Gereedschappen…", Action::Tools),
                    ];
                    let gap = ui.spacing().item_spacing.x;
                    let width = (ui.available_width() - gap * (keys.len() - 1) as f32) / keys.len() as f32;
                    ui.horizontal(|ui| {
                        for (key, label, action) in keys {
                            let enabled = self.action_ready(action)
                                && ((action == Action::Copy && self.has_browser())
                                    || selected
                                    || matches!(action, Action::Mkdir | Action::NewFile | Action::Tools));
                            let mut text = egui::text::LayoutJob::default();
                            let weak = ui.visuals().weak_text_color();
                            let font = egui::TextStyle::Small.resolve(ui.style());
                            if !key.is_empty() {
                                text.append(key, 0.0, egui::TextFormat::simple(font, weak));
                            }
                            text.append(label, 6.0, egui::TextFormat::simple(egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color()));
                            let button = egui::Button::new(text).wrap_mode(egui::TextWrapMode::Truncate);
                            if ui.add_enabled_ui(enabled, |ui| ui.add_sized([width, 26.0], button)).inner.on_hover_text(format!("{key} {label}")).clicked() {
                                self.request(action, context);
                            }
                        }
                    });
                });
            });
        }
        self.tc_bottom(context);
        if self.pending.is_some() || !self.status.is_empty() || self.has_browser() { egui::TopBottomPanel::bottom("status").show_separator_line(false).frame(egui::Frame::new().fill(context.style().visuals.panel_fill).inner_margin(egui::Margin::symmetric(10, 3))).show(context, |ui| {
            ui.horizontal(|ui| {
                use egui_phosphor::regular as ph;
                if self.pending.is_some() {
                    ui.spinner();
                    ui.label(self.control.status.lock().unwrap().as_str());
                    ui.weak(format!("{} items · {}", self.control.items.load(Ordering::Relaxed), panel::short_size(self.control.bytes.load(Ordering::Relaxed))));
                    if ui.button("Annuleren").on_hover_text("Taakannulering draait voltooide wijzigingen niet terug.").clicked() { self.control.cancelled.store(true, Ordering::Relaxed); }
                    context.request_repaint_after(Duration::from_millis(100));
                } else {
                    ui.label(egui::RichText::new(&self.status).small());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.has_browser() {
                        ui.weak(ph::INFO).on_hover_text("Twee onafhankelijke browsers · Ctrl+Tab wisselt paneel · Escape gaat terug/sluit de actieve browser.\nF5 gebruikt het actieve paneel: lokaal → extern uploaden, archief/extern → lokaal uitpakken/downloaden.\nArchief/extern → extern via F5: nieuwe doelmap, private (mogelijk ontsleutelde) momentopname en aparte uploadbevestiging. Naar archief: nieuwe kopie naast het buitenste doelarchief, instellingen uit de DOELbrowser. F6 niet ondersteund.");
                    }
                });
            });
        }); }
        let mut view = None;
        let mut remote_event = None;
        let mut archive_event = None;
        let browser_open = self.has_browser();
        let rendered_side = self.browser_side;
        let mut other_archive_event = None;
        let mut other_remote_event = None;
        let unblocked = self.panels_unblocked();
        let browser_enabled = unblocked && self.pending.is_none() && self.queue.is_empty();
        let mut panel_events = vec![];
        egui::CentralPanel::default().show(context, |ui| {
            let mut typing = false;
            let mut columns = self.pane_uis(ui);
            {
                for (index, column) in columns.iter_mut().enumerate() {
                    if column.max_rect().width() < 40.0 || column.max_rect().height() < 40.0 { continue; }
                    let visuals = ui.visuals();
                    let stroke = if index == self.active { egui::Stroke::new(1.5_f32, visuals.selection.stroke.color) } else { visuals.widgets.noninteractive.bg_stroke };
                    let card = egui::Frame::new().fill(visuals.window_fill).stroke(stroke).corner_radius(8).inner_margin(egui::Margin::same(6));
                    let pane = column.push_id(index, |ui| card.show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if index == self.browser_side {
                            if let Some(browser) = &mut self.archive {
                                let mut input = false; archive_event = Some(browser.show(ui, browser_enabled, &mut input)); typing |= input; return;
                            }
                            if let Some(browser) = &mut self.remote_browser {
                                let mut input = false; remote_event = Some(browser.show(ui, browser_enabled, &mut input)); typing |= input; return;
                            }
                        } else {
                            if let Some(browser) = &mut self.other_archive {
                                let mut input = false; other_archive_event = Some(browser.show(ui, browser_enabled, &mut input)); typing |= input; return;
                            }
                            if let Some(browser) = &mut self.other_remote_browser {
                                let mut input = false; other_remote_event = Some(browser.show(ui, browser_enabled, &mut input)); typing |= input; return;
                            }
                        }
                        ui.add_enabled_ui(unblocked, |ui| {
                            if self.panels[index].view == panel::View::QuickView { self.show_quick_panel(ui, index); return; }
                            let result = self.panels[index].show(ui, index, &mut self.active, &mut typing);
                            if browser_enabled { view = view.take().or(result.preview.map(|path| (index, path))); }
                            panel_events.push((index, result.command, result.other, result.drop));
                        });
                    }));
                    if browser_open && unblocked && context.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pos| pane.response.rect.contains(pos))) {
                        self.active = index;
                        if let Some(response) = context.memory(|m| m.focused()).and_then(|id| context.read_response(id)) && (response.layer_id != pane.response.layer_id || !pane.response.rect.contains(response.rect.center())) { context.memory_mut(|m| m.surrender_focus(response.id)); }
                    }
                    if browser_open && unblocked && !context.input(|i| i.pointer.any_pressed()) && let Some(response) = context.memory(|m| m.focused()).and_then(|id| context.read_response(id)) && response.layer_id == pane.response.layer_id && pane.response.rect.contains(response.rect.center()) { self.active = index; }
                }
            }
            self.typing = typing;
        });
        for (index, command, other, drop) in panel_events {
            self.panel_events(index, command, other, drop, context);
        }
        if let Some((side, path)) = view {
            self.select_browser_side(side);
            self.start(Job::Preview(path), context.clone());
        }
        self.show_dialog(context);
        self.route_browser_events(context, rendered_side, remote_event, archive_event);
        self.route_browser_events(
            context,
            1 - rendered_side,
            other_remote_event,
            other_archive_event,
        );
        self.show_tools(context, None, None);
        self.show_tasks(context);
        self.tc_windows(context);
        // Pointing hand over buttons, menus, checkboxes and column headers (click-only widgets);
        // file rows (click + drag), text fields and scrollbars keep their own cursor.
        if context.output(|o| o.cursor_icon) == egui::CursorIcon::Default {
            let hovered: Vec<egui::Id> = context.interaction_snapshot(|s| s.hovered.iter().copied().collect());
            if hovered.into_iter().filter_map(|id| context.read_response(id)).any(|r| r.enabled() && r.sense.senses_click() && !r.sense.senses_drag()) {
                context.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        let event = self
            .editor
            .as_mut()
            .and_then(|editor| editor.show(context, self.pending.is_some()));
        match event {
            Some(editor::Event::Save(document, target)) => {
                self.start(Job::Save(document, target), context.clone())
            }
            Some(editor::Event::Close { quit }) => {
                self.editor = None;
                if quit {
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            None => {}
        }
        let mut reencode = false;
        let mut step = None;
        if let Some(preview) = &mut self.preview {
            let mut open = true;
            egui::Window::new("Tekstviewer — alleen-lezen")
                .id(egui::Id::new("preview"))
                .open(&mut open)
                .default_size([800.0, 500.0])
                .show(context, |ui| {
                    ui.label(preview.path.to_string_lossy());
                    ui.small(
                        "Alleen-lezen · tekst/hex · geen uitvoering, geen wijzigingen · Esc sluit",
                    );
                    let mut find = false;
                    let list = &self.tc.view_list;
                    if let Some(position) = list.iter().position(|p| *p == preview.path).filter(|_| list.len() > 1) {
                        ui.horizontal(|ui| {
                            if ui.add_enabled(position > 0, egui::Button::new("◀ Vorige")).clicked() { step = Some(list[position - 1].clone()); }
                            ui.label(format!("{} / {}", position + 1, list.len()));
                            if ui.add_enabled(position + 1 < list.len(), egui::Button::new("Volgende ▶")).clicked() { step = Some(list[position + 1].clone()); }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Zoeken:");
                        let r = ui.text_edit_singleline(&mut self.tc.viewer_find);
                        find = ui.button("Volgende").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                        egui::ComboBox::from_id_salt("viewer-encoding")
                            .selected_text(self.tc.viewer_encoding.map_or("Automatisch", encoding::label))
                            .show_ui(ui, |ui| {
                                reencode |= ui.selectable_value(&mut self.tc.viewer_encoding, None, "Automatisch").clicked();
                                for e in encoding::ALL {
                                    reencode |= ui.selectable_value(&mut self.tc.viewer_encoding, Some(*e), encoding::label(*e)).clicked();
                                }
                            });
                    });
                    egui::ScrollArea::both().show(ui, |ui| {
                        let id = egui::Id::new("viewer-text");
                        let output = egui::TextEdit::multiline(&mut preview.text.as_str())
                            .id(id)
                            .code_editor()
                            .desired_width(f32::INFINITY)
                            .show(ui);
                        if find {
                            let from = output.cursor_range.map_or(0, |r| r.primary.index.max(r.secondary.index));
                            match App::viewer_find(&preview.text, &self.tc.viewer_find, from) {
                                Some((start, end)) => {
                                    let mut state = output.state;
                                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(start), egui::text::CCursor::new(end))));
                                    state.store(ui.ctx(), id);
                                    output.response.request_focus();
                                    let row = preview.text.chars().take(start).filter(|c| *c == '\n').count() as f32;
                                    let y = output.galley_pos.y + row * ui.text_style_height(&egui::TextStyle::Monospace);
                                    ui.scroll_to_rect(egui::Rect::from_min_size(egui::pos2(output.galley_pos.x, y), egui::vec2(10.0, 20.0)), Some(egui::Align::Center));
                                }
                                None => self.status = "Niet gevonden".into(),
                            }
                        }
                    });
                });
            if !open {
                self.preview = None;
            }
        }
        if reencode {
            self.reencode_preview();
        }
        if let Some(path) = step {
            self.preview = None;
            self.start(Job::Preview(path), context.clone());
        }
    }

    fn transfer_details(
        ui: &mut egui::Ui,
        sources: &[PathBuf],
        destination: &std::path::Path,
        conflict: Conflict,
    ) {
        ui.label(format!(
            "Doel: {} · {}",
            destination.display(),
            conflict.label()
        ));
        egui::ScrollArea::vertical()
            .id_salt("queue-sources")
            .max_height(160.0)
            .show_rows(ui, 20.0, sources.len(), |ui, rows| {
                for row in rows {
                    ui.add(egui::Label::new(sources[row].to_string_lossy()).truncate())
                        .on_hover_text(sources[row].display().to_string());
                }
            });
    }

    fn show_tasks(&mut self, context: &egui::Context) {
        if !self.tasks_open {
            return;
        }
        let mut open = self.tasks_open;
        form::window(context, "Taken en geschiedenis").id(egui::Id::new("tasks")).open(&mut open).default_size([760.0, 500.0]).vscroll(true).show(context, |ui| {
            form::note(ui, "Maximaal 32 kopieer/verplaatstaken. Bron en doel worden bij uitvoering opnieuw gelezen; de bevestigde conflictkeuze geldt dan. Na een fout pauzeert de wachtrij.");
            if let Some(transfer) = &self.interrupted_transfer {
                ui.add_space(4.0);
                form::callout(ui, &format!("Vorige sessie onderbroken: {} · {} bronnen. Uitkomst onzeker; controleer bron en doel.", if transfer.moving { "verplaatsen" } else { "kopiëren" }, transfer.sources.len()));
                ui.push_id("interrupted", |ui| Self::transfer_details(ui, &transfer.sources, &transfer.destination, transfer.conflict));
                if form::secondary(ui, "Oude overdracht gecontroleerd; melding afhandelen (geen bestanden wijzigen)").clicked() {
                    let old = self.interrupted_transfer.take();
                    if !self.save_queue() { self.interrupted_transfer = old; }
                    self.queue_reviewed = false;
                }
            }
            form::section(ui, "Wachtrij", |ui| {
                if let Some((label, start)) = &self.active_task {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Lopend ({} s): {}", start.elapsed().as_secs(), clipped(label, 500)));
                    });
                }
                if self.queue.is_empty() && self.active_task.is_none() {
                    form::note(ui, "Geen taken in de wachtrij.");
                }
                let mut remove = None;
                for (index, queued) in self.queue.iter().enumerate() {
                    ui.push_id(queued.id, |ui| {
                        ui.horizontal(|ui| {
                            if chrome::icon_button(ui, egui_phosphor::regular::TRASH, "Verwijderen").clicked() { remove = Some(index); }
                            ui.label(format!("{}. {}", index + 1, clipped(&queued.job.label(), 500)));
                        });
                        if let Job::Work(Work::Transfer { sources, destination, conflict, .. }) = &queued.job {
                            ui.collapsing("Bronnen, doel en conflictkeuze", |ui| Self::transfer_details(ui, sources, destination, *conflict));
                        }
                    });
                }
                if let Some(index) = remove { let old = self.queue.remove(index).unwrap(); if !self.save_queue() { self.queue.insert(index, old); } self.queue_reviewed = false; }
                if self.queue_review_required {
                    ui.checkbox(&mut self.queue_reviewed, "Ik heb alle bronnen, doelen en conflictkeuzes hierboven gecontroleerd; uitvoering gebruikt de huidige inhoud");
                    if form::primary(ui, "Gecontroleerde wachtrij hervatten", self.queue_reviewed && self.interrupted_transfer.is_none() && self.pending.is_none(), false).clicked() { self.resume_reviewed_queue(); }
                }
                ui.add_enabled(!self.queue_review_required, egui::Checkbox::new(&mut self.queue_paused, "Wachtrij pauzeren (lopende taak gaat door)"));
                ui.horizontal(|ui| {
                    if form::secondary(ui, "Niet-gestarte taken annuleren").on_hover_text("Alle nog niet gestarte taken annuleren").clicked() {
                        let old = std::mem::take(&mut self.queue);
                        if !self.save_queue() { self.queue = old; }
                        self.queue_reviewed = false;
                    }
                    if form::secondary(ui, "Opslag opnieuw proberen").clicked() { self.persist(); }
                });
            });
            form::section(ui, "Bewaren", |ui| {
                let old = self.remember_queue;
                if ui.add_enabled(self.pending.is_none() && self.settings_path.is_some(), egui::Checkbox::new(&mut self.remember_queue, "Wachtrij op schijf bewaren (opt-in)")).changed() && !self.persist() {
                    self.remember_queue = old; self.queue_paused = true;
                }
                form::note(ui, "Bewaren bevat lokale paden/conflictkeuzes, geen inhoud of netwerk-/ZIP-wachtwoorden. Max. 1 MiB instellingen. Herstelde taken starten nooit automatisch; onderbroken werk wordt niet herhaald.");
            });
            form::section(ui, "Geschiedenis", |ui| {
                form::note(ui, "Laatste 50 taken van deze sessie; alleen wachtrij/onderbroken overdracht kunnen worden bewaard, geen volledige audittrail.");
                if self.history.is_empty() {
                    form::note(ui, "Nog niets uitgevoerd.");
                }
                egui::ScrollArea::vertical().id_salt("task-history").max_height(300.0).show(ui, |ui| {
                    for (index, (heading, details)) in self.history.iter().enumerate() {
                        ui.push_id(index, |ui| { ui.collapsing(heading, |ui| { ui.label(details); }); });
                    }
                });
            });
        });
        self.tasks_open = open;
    }

    fn route_browser_events(
        &mut self,
        context: &egui::Context,
        side: usize,
        remote_event: Option<(bool, Option<remote_browser::Event>)>,
        archive_event: Option<(bool, Option<archive::Event>)>,
    ) {
        let action = remote_event
            .as_ref()
            .is_some_and(|(open, event)| !open || event.is_some())
            || archive_event
                .as_ref()
                .is_some_and(|(open, event)| !open || event.is_some());
        if action && self.select_browser_side(side) {
            self.handle_browser_events(context, remote_event, archive_event);
        }
    }

    fn handle_browser_events(
        &mut self,
        context: &egui::Context,
        remote_event: Option<(bool, Option<remote_browser::Event>)>,
        archive_event: Option<(bool, Option<archive::Event>)>,
    ) {
        let closing = matches!(&remote_event, Some((false, _)))
            || matches!(
                &archive_event,
                Some((false, _) | (_, Some(archive::Event::CloseAll)))
            );
        if !closing
            && (self.pending.is_some() || !self.queue.is_empty() || !self.panels_unblocked())
        {
            return;
        }
        let transfer = matches!(
            &remote_event,
            Some((
                _,
                Some(
                    remote_browser::Event::Download(..)
                        | remote_browser::Event::DownloadTree(..)
                        | remote_browser::Event::DownloadSelection(..)
                        | remote_browser::Event::DownloadList(..)
                        | remote_browser::Event::Resume(..)
                        | remote_browser::Event::Upload(..)
                )
            ))
        ) || matches!(
            &archive_event,
            Some((
                _,
                Some(
                    archive::Event::Extract(..)
                        | archive::Event::Edit(..)
                        | archive::Event::Import
                        | archive::Event::ImportSave
                )
            ))
        );
        if let (Some(source), Some(target), Some((true, Some(event)))) = (
            &self.remote_browser,
            &self.other_remote_browser,
            &remote_event,
        ) {
            let selection = source.selection_for(event);
            if let Some((entries, name)) = selection {
                let destination = match remote_relay::destination(&target.remote, &name) {
                    Ok(destination) => destination,
                    Err(error) => {
                        self.status = format!("Ongeldige externe doelmapnaam: {error}");
                        return;
                    }
                };
                self.confirm(Work::RemoteRelayPrepare(
                    source.remote.clone(),
                    entries,
                    Box::new(destination),
                ));
                return;
            }
        }
        if let (
            Some(source),
            Some(target),
            Some((true, Some(archive::Event::Extract(paths, name)))),
        ) = (&self.archive, &self.other_remote_browser, &archive_event)
        {
            match remote_relay::destination(&target.remote, name) {
                Ok(destination) => self.confirm(Work::ArchiveRelayPrepare(
                    source.source.clone(),
                    paths.clone(),
                    Box::new(destination),
                )),
                Err(error) => self.status = format!("Ongeldige externe doelmapnaam: {error}"),
            }
            return;
        }
        if self.other_archive.is_some() {
            let incoming = match (
                &self.archive,
                &archive_event,
                &self.remote_browser,
                &remote_event,
            ) {
                (Some(source), Some((true, Some(archive::Event::Extract(paths, _)))), _, _) => {
                    Some(archive_relay::Incoming::Archive(
                        source.source.clone(),
                        paths.clone(),
                    ))
                }
                (_, _, Some(source), Some((true, Some(event)))) => {
                    source.selection_for(event).map(|(entries, _)| {
                        archive_relay::Incoming::Remote(source.remote.clone(), entries)
                    })
                }
                _ => None,
            };
            if let Some(incoming) = incoming {
                match self
                    .other_archive
                    .as_mut()
                    .unwrap()
                    .import_target()
                    .and_then(|target| archive_relay::Request::new(incoming, target))
                {
                    Ok(request) => self.confirm(Work::ArchiveImportPrepare(Box::new(request))),
                    Err(error) => self.status = format!("Archiefdoel: {error}"),
                }
                return;
            }
        }
        if transfer && self.browser_at(1 - self.browser_side) {
            self.status = "Deze actie vereist een zichtbaar lokaal paneel; gebruik F5 vanuit de browserbron voor een browser-naar-browserkopie".into();
            return;
        }
        if let Some(browser) = &mut self.remote_browser {
            let (open, event) = remote_event.unwrap_or((true, None));
            let mut remote = browser.remote.clone();
            if !open {
                if self.pending.is_some() {
                    self.control.cancelled.store(true, Ordering::Relaxed);
                }
                self.remote_browser = None;
            }
            match event {
                Some(remote_browser::Event::Preview(entry)) => {
                    self.start(Job::RemotePreview(remote, entry), context.clone());
                }
                Some(remote_browser::Event::Navigate(path)) => {
                    remote.path = path;
                    remote.action = tools::RemoteAction::Browse;
                    self.start(Job::Work(Work::Remote(remote)), context.clone());
                }
                Some(remote_browser::Event::Upload(name)) => {
                    let panel = &self.panels[1 - self.browser_side];
                    let sources = panel.selected_paths();
                    if panel.ready() && !sources.is_empty() {
                        let multiple = sources.len() > 1;
                        let directory = multiple
                            || panel
                                .single_transfer_source()
                                .is_some_and(|(_, directory)| directory);
                        let source = &sources[0];
                        let name = if name.is_empty() && multiple {
                            "selectie".into()
                        } else if name.is_empty() {
                            source
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("")
                                .to_owned()
                        } else {
                            name
                        };
                        match files::rename_target(std::path::Path::new("/placeholder"), &name) {
                            Ok(_)
                                if !name.contains(['\\', ':'])
                                    && !name.chars().any(char::is_control) =>
                            {
                                remote.path.push_str(&name);
                                remote.local = source.clone();
                                if directory {
                                    remote.path.push('/');
                                    remote.action = tools::RemoteAction::Browse;
                                    self.start(
                                        Job::Work(if multiple {
                                            Work::RemoteUploadSelectionPlan(remote, sources)
                                        } else {
                                            Work::RemoteUploadPlan(remote)
                                        }),
                                        context.clone(),
                                    );
                                } else {
                                    remote.action = tools::RemoteAction::Upload;
                                    self.confirm(Work::Remote(remote));
                                }
                            }
                            _ => self.status = "Ongeldige externe naam".into(),
                        }
                    } else {
                        self.status = "Selecteer geladen lokale bestanden of mappen in het tegenoverliggende paneel".into();
                    }
                }
                Some(remote_browser::Event::DownloadSelection(entries, local_name)) => {
                    let panel = &self.panels[1 - self.browser_side];
                    if !panel.ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(
                            &panel.directory.join("placeholder"),
                            &local_name,
                        ) {
                            Ok(path) => {
                                remote.local = path;
                                remote.action = tools::RemoteAction::Browse;
                                self.start(
                                    Job::Work(Work::RemoteSelectionPlan(remote, entries)),
                                    context.clone(),
                                );
                            }
                            Err(error) => self.status = format!("Ongeldige doelnaam: {error}"),
                        }
                    }
                }
                Some(remote_browser::Event::DownloadTree(name, local_name)) => {
                    if !self.panels[1 - self.browser_side].ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(
                            &self.panels[1 - self.browser_side]
                                .directory
                                .join("placeholder"),
                            &local_name,
                        ) {
                            Ok(path) => {
                                remote.path.push_str(&name);
                                remote.path.push('/');
                                remote.local = path;
                                remote.action = tools::RemoteAction::Browse;
                                self.start(
                                    Job::Work(Work::RemoteTreePlan(remote)),
                                    context.clone(),
                                );
                            }
                            Err(error) => self.status = format!("Ongeldige doelnaam: {error}"),
                        }
                    }
                }
                Some(remote_browser::Event::Download(name, local_name)) => {
                    if !self.panels[1 - self.browser_side].ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(
                            &self.panels[1 - self.browser_side]
                                .directory
                                .join("placeholder"),
                            &local_name,
                        ) {
                            Ok(path) => {
                                remote.path.push_str(&name);
                                remote.local = path;
                                remote.action = tools::RemoteAction::Download;
                                self.confirm(Work::Remote(remote));
                            }
                            Err(error) => self.status = format!("Ongeldige lokale naam: {error}"),
                        }
                    }
                }
                Some(remote_browser::Event::DownloadList(items, local_name)) => {
                    let panel = &self.panels[1 - self.browser_side];
                    if !panel.ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(&panel.directory.join("placeholder"), &local_name) {
                            Ok(path) => {
                                remote.local = path;
                                remote.action = tools::RemoteAction::Browse;
                                self.start(Job::Work(Work::RemoteListPlan(remote, items)), context.clone());
                            }
                            Err(error) => self.status = format!("Ongeldige doelnaam: {error}"),
                        }
                    }
                }
                Some(remote_browser::Event::Resume(name, local_name)) => {
                    let panel = &self.panels[1 - self.browser_side];
                    if !panel.ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(&panel.directory.join("placeholder"), &local_name) {
                            Ok(path) => {
                                remote.path.push_str(&name);
                                remote.local = path;
                                remote.action = tools::RemoteAction::Resume;
                                self.confirm(Work::Remote(remote));
                            }
                            Err(error) => self.status = format!("Ongeldige lokale naam: {error}"),
                        }
                    }
                }
                None => {}
            }
        }
        if let Some(browser) = &mut self.archive {
            let (open, mut selected) = archive_event.unwrap_or((true, None));
            if matches!(
                selected,
                Some(archive::Event::Import | archive::Event::ImportSave)
            ) {
                let saving = matches!(selected, Some(archive::Event::ImportSave));
                let panel = &self.panels[1 - self.browser_side];
                let locals = panel.selected_paths();
                selected = match (panel.ready(), locals.is_empty()) {
                    (true, false) => {
                        let event = browser.import_events_at(locals, saving);
                        if event.is_none() {
                            self.status =
                                "Controleer uitvoerformaat en sleutel bij Archief bewerken".into();
                        }
                        event
                    }
                    _ => {
                        self.status =
                            "Kies geladen lokale bestanden/mappen om naar een archiefkopie te kopiëren"
                                .into();
                        None
                    }
                };
            }
            let source = browser.source.clone();
            if !open {
                self.close_archive(false);
            }
            match selected {
                Some(archive::Event::Writeback(request)) => {
                    self.confirm(Work::ArchiveWriteback(request))
                }
                Some(archive::Event::Save(edit, password)) => {
                    self.confirm(Work::ArchiveSave(source, edit, password));
                }
                Some(archive::Event::Edit(edit, name, password)) => {
                    if !self.panels[1 - self.browser_side].ready() {
                        self.status = "Wacht tot het lokale doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(
                            &self.panels[1 - self.browser_side]
                                .directory
                                .join("placeholder"),
                            &name,
                        ) {
                            Ok(destination) => {
                                self.confirm(Work::ArchiveEdit(source, edit, destination, password))
                            }
                            Err(error) => {
                                self.status = format!("Ongeldige nieuwe archiefnaam: {error}")
                            }
                        }
                    }
                }
                Some(archive::Event::Import | archive::Event::ImportSave) => unreachable!(),
                Some(archive::Event::CloseAll) => self.close_archive(true),
                Some(archive::Event::Preview(entry)) => {
                    self.start(Job::ArchivePreview(source, entry), context.clone())
                }
                Some(archive::Event::Extract(paths, name)) => {
                    if !self.panels[1 - self.browser_side].ready() {
                        self.status = "Wacht tot het doelpaneel geladen is".into();
                    } else {
                        match files::rename_target(
                            &self.panels[1 - self.browser_side]
                                .directory
                                .join("placeholder"),
                            &name,
                        ) {
                            Ok(destination) => {
                                self.confirm(Work::ArchiveSelected(source, paths, destination))
                            }
                            Err(error) => self.status = format!("Ongeldige doelnaam: {error}"),
                        }
                    }
                }
                None => {}
            }
        }
    }

    fn request_tool(&mut self, work: Work, confirm: bool, context: &egui::Context) {
        self.toolbox = None;
        if self.has_browser() {
            let opening = matches!(&work, Work::ZipList(_) | Work::TarList(_))
                || matches!(&work, Work::Remote(remote) if remote.action == tools::RemoteAction::Browse);
            if !opening
                || self.browser_at(self.active)
                || self.pending.is_some()
                || !self.queue.is_empty()
            {
                self.status = "Met een browser geopend kan Gereedschappen alleen een tweede archief/externe browser in het lokale paneel openen".into();
                return;
            }
            self.select_browser_side(self.active);
        }
        if confirm {
            self.confirm(work);
        } else {
            self.start(Job::Work(work), context.clone());
        }
    }

    fn show_tools(
        &mut self,
        context: &egui::Context,
        remote_event: Option<(bool, Option<remote_browser::Event>)>,
        archive_event: Option<(bool, Option<archive::Event>)>,
    ) {
        self.handle_browser_events(context, remote_event, archive_event);
        let mut next = None;
        if let Some(toolbox) = &mut self.toolbox {
            next = toolbox.show(
                context,
                &self.panels[self.active].directory,
                &self.panels[1 - self.active].directory,
                &self.panels[self.active].selected_paths(),
                self.panels[1 - self.active].selected_file(),
                &mut self.plugins,
            );
            self.connections = toolbox.connections.clone();
            if !toolbox.open {
                self.toolbox = None;
            }
        }
        if let Some((work, confirm)) = next {
            self.request_tool(work, confirm, context);
        }
        let mut follow_up = None;
        let mut navigate = None;
        if let Some(report) = &mut self.report {
            let mut open = true;
            form::window(context, "Resultaat").id(egui::Id::new("report")).open(&mut open).default_size([850.0, 550.0]).show(context, |ui| {
                let is_sync = matches!(report.follow_up.as_deref(), Some(Work::Sync(_)));
                let can_apply = if let Some(Work::Sync(plan)) = report.follow_up.as_deref_mut() { toolbox::show_sync_plan(ui, plan) } else { true };
                if !is_sync {
                    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(350.0).show(ui, |ui| {
                            ui.add(egui::TextEdit::multiline(&mut report.text.as_str()).code_editor().frame(false).desired_width(f32::INFINITY));
                        });
                    });
                }
                if !report.paths.is_empty() {
                    form::section(ui, "Gevonden", |ui| {
                        form::note(ui, "Klik op een resultaat om de locatie te openen (geen bestand uitvoeren).");
                        egui::ScrollArea::vertical().id_salt("results").max_height(250.0).show_rows(ui, 22.0, report.paths.len(), |ui, range| {
                            for index in range { let path = &report.paths[index]; if ui.link(form::short_path(path)).on_hover_text(path.display().to_string()).clicked() { navigate = Some(path.clone()); } }
                        });
                    });
                }
                if report.follow_up.is_some() {
                    ui.add_space(8.0);
                    if form::actions(ui, |ui| form::primary(ui, "Dit plan toepassen…", can_apply, false)).clicked() { follow_up = report.follow_up.take(); }
                }
            });
            if !open {
                self.report = None;
            }
        }
        if let Some(work) = follow_up {
            self.report = None;
            self.confirm(*work);
        }
        if let Some(path) = navigate {
            self.report = None;
            let directory = if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or(&path).to_path_buf()
            };
            self.panels[self.active].navigate(directory);
        }
        if let Some((path, texture)) = &self.image {
            let mut open = true;
            egui::Window::new("Afbeelding — alleen-lezen")
                .open(&mut open)
                .default_size([800.0, 600.0])
                .show(context, |ui| {
                    ui.label(path.display().to_string());
                    let size = texture.size_vec2();
                    let scale = (ui.available_width() / size.x)
                        .min(ui.available_height() / size.y)
                        .clamp(0.01, 1.0);
                    ui.image((texture.id(), size * scale));
                });
            if !open {
                self.image = None;
            }
        }
    }

    fn show_dialog(&mut self, context: &egui::Context) {
        use egui_phosphor::regular as ph;
        let mut confirm = false;
        let mut dismiss = false;
        let short = form::short_path;
        if let Some(dialog) = &mut self.dialog {
            let (icon, title) = match dialog {
                Dialog::Transfer { moving: true, .. } => (ph::ARROW_RIGHT, "Verplaatsen"),
                Dialog::Transfer { .. } => (ph::COPY, "Kopiëren"),
                Dialog::Execute { .. } => (ph::CHECK_CIRCLE, "Opdracht bevestigen"),
                Dialog::Rename { .. } => (ph::PENCIL_SIMPLE, "Hernoemen"),
                Dialog::Mkdir { .. } => (ph::FOLDER_PLUS, "Nieuwe map"),
            };
            let style = context.style();
            let v = style.visuals.clone();
            let weak = v.weak_text_color();
            egui::Window::new(title)
                .id(egui::Id::new("confirm-dialog"))
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .frame(egui::Frame::window(&style).inner_margin(egui::Margin::same(18)).corner_radius(12))
                .show(context, |ui| {
                    ui.set_width(440.0);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(icon).size(22.0).color(v.hyperlink_color));
                        ui.label(egui::RichText::new(title).size(16.0).strong());
                    });
                    ui.add_space(8.0);
                    let mut ready = true;
                    let mut danger = false;
                    let mut submit = false;
                    // A text field gets focus on open; Enter in it confirms.
                    let mut field = |ui: &mut egui::Ui, label: &str, text: &mut String| {
                        ui.label(label);
                        let response = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 5)));
                        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        // Refocus only while nothing has focus; never right after Enter gave it up.
                        if !enter && ui.memory(|m| m.focused().is_none()) {
                            response.request_focus();
                        }
                        submit |= enter;
                    };
                    let primary = match dialog {
                        Dialog::Transfer { sources, destination, moving, conflict } => {
                            let count = if sources.len() == 1 { sources[0].file_name().map_or_else(|| "1 item".into(), |n| format!("“{}”", n.to_string_lossy())) } else { format!("{} items", sources.len()) };
                            ui.label(format!("{count} naar"));
                            ui.label(egui::RichText::new(short(destination)).monospace().color(weak));
                            if sources.len() > 1 {
                                egui::CollapsingHeader::new(egui::RichText::new("Items tonen").small()).show(ui, |ui| {
                                    egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                                        for source in sources.iter() {
                                            ui.label(egui::RichText::new(short(source)).small().color(weak));
                                        }
                                    });
                                });
                            }
                            ui.add_space(6.0);
                            ui.label("Als een naam al bestaat:");
                            for policy in [Conflict::Stop, Conflict::Skip, Conflict::Replace, Conflict::KeepBoth] {
                                if !*moving || policy != Conflict::Replace {
                                    ui.radio_value(conflict, policy, policy.label());
                                }
                            }
                            ui.label(egui::RichText::new("Mappen worden recursief verwerkt; bij kopiëren worden bestaande doelmappen samengevoegd, behalve bij Beide behouden.").small().color(weak));
                            if *moving {
                                ui.label(egui::RichText::new("Tussen volumes: kopie + SHA-256-verificatie, daarna bron naar prullenmand. Binnen volume: atomisch verplaatsen. Nooit overschrijven.").small().color(weak));
                            }
                            if *conflict == Conflict::Replace {
                                danger = true;
                                ui.label(egui::RichText::new("Bestaande doelbestanden worden vervangen. Dit kan niet automatisch ongedaan worden gemaakt.").small().color(v.error_fg_color));
                            }
                            if *moving { "Verplaatsen" } else { "Kopiëren" }
                        }
                        Dialog::Execute { summary, .. } => {
                            egui::Frame::new().fill(v.extreme_bg_color).corner_radius(6).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                                egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(egui::RichText::new(summary.as_str()).small());
                                });
                            });
                            ui.label(egui::RichText::new("Voltooide items worden bij annuleren niet teruggedraaid.").small().color(v.warn_fg_color));
                            "Uitvoeren"
                        }
                        Dialog::Rename { source, name } => {
                            ui.label(egui::RichText::new(source.parent().map(&short).unwrap_or_default()).monospace().color(weak));
                            field(ui, "Nieuwe naam", name);
                            ui.label(egui::RichText::new("Een bestaande naam wordt nooit overschreven.").small().color(weak));
                            ready = !name.trim().is_empty() && source.file_name().is_none_or(|n| n.to_string_lossy() != name.as_str());
                            "Hernoemen"
                        }
                        Dialog::Mkdir { directory, name } => {
                            ui.label(egui::RichText::new(format!("in {}", short(directory))).color(weak));
                            field(ui, "Naam", name);
                            ui.label(egui::RichText::new("Eén mapnaam, geen pad. Een bestaande map blijft ongemoeid.").small().color(weak));
                            ready = !name.trim().is_empty();
                            "Aanmaken"
                        }
                    };
                    ui.add_space(12.0);
                    form::actions(ui, |ui| {
                        confirm = form::primary(ui, primary, ready, danger).clicked() || (submit && ready);
                        dismiss = form::secondary(ui, "Annuleren").clicked();
                    });
                    dismiss |= ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
        }
        let job = match (&self.dialog, confirm) {
            (Some(Dialog::Transfer { sources, destination, moving, conflict }), true) => Some(Job::Work(Work::Transfer { sources: sources.clone(), destination: destination.clone(), moving: *moving, conflict: *conflict })),
            (Some(Dialog::Execute { work, .. }), true) => Some(Job::Work(work.clone())),
            (Some(Dialog::Rename { source, name }), true) => Some(Job::Rename(source.clone(), name.clone())),
            (Some(Dialog::Mkdir { directory, name }), true) => Some(Job::Mkdir(directory.clone(), name.clone())),
            _ => None,
        };
        if let Some(job) = job {
            self.dialog = None;
            self.start(job, context.clone());
        } else if dismiss {
            self.dialog = None;
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist();
    }

    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw(context);
        if let Some(mut frames) = self.smoke_frames.take() {
            frames += 1;
            if frames >= 5 && self.panels.iter().all(Panel::ready) {
                println!(
                    "VERNIER_GUI_SMOKE_OK: {frames} frames, twee bestandspanelen, {} + {} items",
                    self.panels[0].count(),
                    self.panels[1].count()
                );
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                assert!(
                    frames < 100,
                    "GUI smoke test: mapscans na 100 renderframes niet gereed"
                );
                self.smoke_frames = Some(frames);
                context.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
}

fn main() -> eframe::Result {
    if let Some(api) = std::env::var_os("VERNIER_PLUGIN_API") {
        if api != "1" {
            eprintln!("Niet-ondersteunde Vernier-plugin API");
            std::process::exit(2);
        }
        let result = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| operations::error("Geen geselecteerd pad"))
            .and_then(|path| tools::file_info(&path));
        match result {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    let smoke = std::env::args().any(|arg| arg == "--smoke-test");
    let start = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 750.0])
            .with_min_inner_size([850.0, 500.0])
            .with_icon(app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Vernier",
        options,
        Box::new(move |cc| {
            chrome::install_fonts(&cc.egui_ctx);
            chrome::apply_theme(&cc.egui_ctx, true, false);
            let mut app = App::new(start, smoke);
            if !smoke && let Some(path) = settings::path() {
                match settings::lock(&path)
                    .and_then(|lock| settings::load(&path).map(|settings| (lock, settings)))
                {
                    Ok((lock, mut settings)) => {
                        app._settings_lock = Some(lock);
                        app.restore_queue(&mut settings);
                        for (panel, state) in app.panels.iter_mut().zip(settings.panels) {
                            panel.restore(state);
                        }
                        app.favorites = settings.favorites;
                        app.plugins = settings.plugins;
                        app.connections = settings.connections;
                        app.tc.config = settings.config;
                        app.settings_path = Some(path);
                        app.tc.update.automatic = true;
                    }
                    Err(error) => app.status = error.to_string(),
                }
            }
            Ok(Box::new(app))
        }),
    )
}

/// Window/Dock icon; eframe would otherwise replace the bundle icon with its own default.
fn app_icon() -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/icon-256.png")).expect("embedded icon").to_rgba8();
    egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn new_folder_dialog_types_confirms_with_enter_and_cancels_with_escape() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = ready_app(temp.path().into());
        let ctx = egui::Context::default();
        let frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 750.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| app.draw(ctx));
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        // Escape closes without creating anything.
        app.dialog = Some(Dialog::Mkdir { directory: temp.path().into(), name: String::new() });
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("weg".into()), key(egui::Key::Escape)]);
        assert!(app.dialog.is_none() && app.pending.is_none());
        // Typing goes into the focused field; Enter confirms.
        app.dialog = Some(Dialog::Mkdir { directory: temp.path().into(), name: String::new() });
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("nieuw".into())]);
        frame(&mut app, vec![key(egui::Key::Enter)]);
        assert!(app.dialog.is_none());
        wait(&mut app).unwrap();
        assert!(temp.path().join("nieuw").is_dir());
        assert!(!temp.path().join("weg").exists());
    }

    #[test]
    fn buttons_show_a_pointing_hand_and_file_rows_keep_the_arrow() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("rij.txt"), "x").unwrap();
        let mut app = ready_app(temp.path().into());
        let ctx = egui::Context::default();
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 750.0)));
        let first = ctx.run(egui::RawInput { screen_rect: screen, ..Default::default() }, |ctx| app.draw(ctx));
        // Topmost match: the tab sits above the breadcrumb and the command-line prefix.
        let at = |label: &str| first.shapes.iter().filter_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == label || (label.len() > 8 && t.galley.text().starts_with(label)) => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        }).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or_else(|| panic!("{label} not drawn"));
        let tab = temp.path().file_name().unwrap().to_string_lossy().into_owned();
        for (label, cursor) in [("Gereedschappen", egui::CursorIcon::PointingHand), (tab.as_str(), egui::CursorIcon::PointingHand), ("rij.txt", egui::CursorIcon::Default)] {
            let pos = at(label);
            let mut last = None;
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: screen, events: vec![egui::Event::PointerMoved(pos)], ..Default::default() };
                last = Some(ctx.run(input, |ctx| app.draw(ctx)).platform_output.cursor_icon);
            }
            assert_eq!(last, Some(cursor), "{label}");
        }
    }

    fn ready_app(path: PathBuf) -> App {
        let mut app = App::new(path, false);
        for panel in &mut app.panels {
            panel.wait();
        }
        app
    }

    fn wait(app: &mut App) -> Result<Outcome, String> {
        app.pending
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
    }

    #[test]
    fn text_fields_in_tc_windows_keep_keys_and_browsers_gate_local_commands() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.as_path().join("sub")).unwrap();
        fs::write(root.as_path().join("a.txt"), "a").unwrap();
        let mut app = ready_app(root.as_path().join("sub"));
        let context = egui::Context::default();
        let field = egui::Id::new("test-field");
        let run = |app: &mut App, events: Vec<egui::Event>, focus: bool| {
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 750.0))), ..Default::default() };
            let _ = context.run(input, |ctx| {
                app.draw(ctx);
                egui::Window::new("t").show(ctx, |ui| {
                    let mut text = String::new();
                    let r = ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    if focus {
                        r.request_focus();
                    }
                });
            });
        };
        app.tc.settings = Some(commands::Page::Colors);
        run(&mut app, vec![], true);
        run(&mut app, vec![], false);
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        // One shortcut per frame, so send each key separately.
        for event in [egui::Event::Text("*".into()), egui::Event::Text("a".into()), key(egui::Key::Backspace), key(egui::Key::Space)] {
            run(&mut app, vec![event], false);
            app.panels[0].wait();
        }
        run(&mut app, vec![], false);
        assert_eq!(app.panels[0].directory, root.as_path().join("sub"), "Backspace in een tekstveld navigeert niet");
        assert!(app.panels[0].selected_paths().len() <= 1 && app.tc.win.is_none() && app.panels[0].quick.is_none());
        // With an archive browser open, menu/button commands may not act on hidden local panels.
        let zip = root.as_path().join("t.zip");
        tools::zip_create(&[root.as_path().join("a.txt")], &zip, &[], &Control::default(), None).unwrap();
        let mut app = ready_app(root.as_path().into());
        app.start(Job::Preview(zip), context.clone());
        let Outcome::Archive(browser) = wait(&mut app).unwrap() else { panic!("archief verwacht") };
        app.archive = Some(browser);
        let other = app.panels[1].directory.clone();
        app.panels[0].navigate(root.as_path().join("sub"));
        app.panels[0].wait();
        for command in ["cm_Exchange", "cm_MkDir", "cm_GoToRoot", "cm_SelectAllFiles", "cm_OpenNewTab"] {
            app.run_command(command, &context);
        }
        app.run_line("cd /", &context);
        app.run_line("LOADLIST /tmp/x", &context);
        app.menu_action(dispatch::MenuAction::Navigate(1, PathBuf::from("/")), &context);
        app.menu_action(dispatch::MenuAction::Run("LISTDIALOG".into()), &context);
        app.panels[0].wait();
        app.panels[1].wait();
        assert!(app.dialog.is_none() && app.tc.win.is_none() && app.pending.is_none(), "{} {} {} {}", app.dialog.is_some(), app.tc.win.is_some(), app.pending.is_some(), app.status);
        assert_eq!(app.panels[1].directory, other);
        assert_eq!(app.panels[0].tabs().len(), 1);
        assert_eq!(app.panels[0].directory, root.as_path().join("sub"));
        let dark = app.tc.config.dark;
        app.run_command("cm_SwitchDarkMode", &context);
        assert_ne!(app.tc.config.dark, dark, "configuratie blijft bruikbaar");
    }

    #[test]
    fn parameter_commands_scripts_wait_and_exit_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.join("sub")).unwrap();
        let mut app = ready_app(root.clone());
        let context = egui::Context::default();
        for word in commands::PARAM_COMMANDS {
            app.run_line(&format!("{word} {}", if *word == "CM_WAIT" { "100" } else { "x" }), &context);
            assert!(!app.status.starts_with("Onbekende opdracht"), "{word}: {}", app.status);
            app.tc.win = None;
            app.dialog = None;
            app.toolbox = None;
            if let Some(rx) = app.pending.take() {
                let _ = rx.recv_timeout(Duration::from_secs(5));
            }
        }
        let mut app = ready_app(root.clone());
        let button = config::Button { label: "r".into(), command: format!("CM_WAIT 150\ncd {}\ncm_SwitchDarkMode", root.join("sub").display()), params: String::new() };
        let dark = app.tc.config.dark;
        app.run_button(&button, &context);
        let frame = |app: &mut App| {
            let _ = context.run(egui::RawInput::default(), |ctx| app.draw(ctx));
        };
        frame(&mut app);
        frame(&mut app);
        assert_eq!(app.tc.script.len(), 2, "CM_WAIT houdt de reeks vast");
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..4 {
            frame(&mut app);
        }
        app.panels[0].wait();
        assert!(app.tc.script.is_empty());
        assert_eq!(app.panels[0].directory, root.join("sub"));
        assert_ne!(app.tc.config.dark, dark);
        // Exit confirmation.
        app.tc.config.confirm_exit = true;
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
        let output = context.run(input, |ctx| app.draw(ctx));
        assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.iter().any(|c| matches!(c, egui::ViewportCommand::CancelClose)));
        assert!(matches!(app.tc.win, Some(dispatch::Win::Menu { .. })));
        app.tc.win = None;
        app.menu_action(dispatch::MenuAction::Run("EXITNOW".into()), &context);
        assert!(app.tc.exit_ok);
    }

    #[test]
    fn every_total_commander_command_runs_and_renders_without_touching_files() {
        use commands::{Op, Special};
        let temp = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.md"] {
            fs::write(temp.path().join(name), name).unwrap();
        }
        fs::create_dir(temp.path().join("sub")).unwrap();
        let before: Vec<_> = fs::read_dir(temp.path()).unwrap().map(|e| e.unwrap().path()).collect();
        let context = egui::Context::default();
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 750.0))), ..Default::default() };
            let _ = context.run(input, |ctx| app.draw(ctx));
        };
        let mut ran = 0;
        for (name, _, _) in commands::catalog() {
            let Some(op) = commands::parse(name) else { continue };
            // Skip commands that open other apps, use the internet or write the system clipboard.
            if matches!(op, Op::ExecuteDos | Op::Associate | Op::Homepage | Op::CheckUpdates | Op::Open(Special::Settings | Special::Printers) | Op::CutToClipboard | Op::CopyToClipboard | Op::Exit | Op::Minimize | Op::Maximize | Op::Paste | Op::LoadSelectionFromClip) {
                continue;
            }
            let mut app = ready_app(temp.path().into());
            app.panels[1].navigate(temp.path().join("sub"));
            app.panels[1].wait();
            app.panels[0].select_step(true);
            app.panels[0].toggle_mark();
            frame(&mut app);
            app.run_command(name, &context);
            frame(&mut app);
            frame(&mut app);
            if let Some(rx) = app.pending.take() {
                let _ = rx.recv_timeout(Duration::from_secs(20));
            }
            ran += 1;
        }
        assert!(ran > 500, "{ran}");
        let after: Vec<_> = fs::read_dir(temp.path()).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(before.len(), after.len(), "geen opdracht mag zonder bevestiging bestanden maken of verwijderen");
    }

    #[test]
    fn nested_worker_back_confirmation_and_cancelled_result_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let c = Control::default();
        let payload = temp.path().join("text.txt");
        fs::write(&payload, "fixture").unwrap();
        let inner = temp.path().join("inner.tgz");
        tar_archive::create(&[payload], &inner, &[], &c).unwrap();
        let outer = temp.path().join("outer.zip");
        tools::zip_create(std::slice::from_ref(&inner), &outer, &[], &c, None).unwrap();
        let original = fs::read(&outer).unwrap();
        let mut app = ready_app(temp.path().into());
        let ctx = egui::Context::default();
        let entry = archive::Entry {
            path: "inner.tgz".into(),
            directory: false,
            index: 0,
            size: fs::metadata(&inner).unwrap().len(),
            encrypted: false,
        };
        let enter = |app: &mut App| {
            let source = app.archive.as_ref().unwrap().source.clone();
            app.start(Job::ArchivePreview(source, entry.clone()), ctx.clone());
            for _ in 0..1000 {
                app.poll(&ctx);
                if app.pending.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.pending.is_none());
            assert!(app.archive.as_ref().unwrap().parent.is_some());
        };
        app.archive = Some(archive::Browser::load(&outer, &c).unwrap());
        app.browser_side = 1;
        app.active = 0;
        enter(&mut app);
        assert_eq!(app.browser_side, 1);
        let snapshot = app.archive.as_ref().unwrap().source.path.clone();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 750.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        );
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(labels.contains(&"Terug naar bovenliggend archief"));
        assert!(labels.contains(&"Deze archiefketen sluiten"));
        assert!(labels.iter().any(|label| label.contains(" !/ inner.tgz")));
        assert!(
            !labels
                .iter()
                .any(|label| label.contains(&snapshot.display().to_string()))
        );
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        assert_eq!(app.archive.as_ref().unwrap().source.path, outer);
        assert!(!snapshot.exists());
        enter(&mut app);
        let snapshot = app.archive.as_ref().unwrap().source.path.clone();
        app.show_tools(
            &ctx,
            None,
            Some((
                true,
                Some(archive::Event::Extract(
                    vec!["text.txt".into()],
                    "chosen".into(),
                )),
            )),
        );
        assert!(!temp.path().join("chosen").exists());
        app.show_tools(&ctx, None, Some((true, Some(archive::Event::CloseAll))));
        assert!(app.archive.is_none());
        assert!(snapshot.exists(), "confirmation retains the source");
        let Some(Dialog::Execute { work, .. }) = app.dialog.take() else {
            panic!("confirmation");
        };
        work::run(work, &[], &c).unwrap();
        assert!(!snapshot.exists());
        assert_eq!(
            fs::read_to_string(temp.path().join("chosen/text.txt")).unwrap(),
            "fixture"
        );
        app.archive = Some(archive::Browser::load(&outer, &c).unwrap());
        app.start(
            Job::ArchivePreview(app.archive.as_ref().unwrap().source.clone(), entry),
            ctx.clone(),
        );
        let outcome = wait(&mut app).unwrap();
        let Outcome::NestedArchive(ref child) = outcome else {
            panic!("nested archive");
        };
        let discarded = child.source.path.clone();
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(outcome)).unwrap();
        app.pending = Some(rx);
        app.close_archive(true);
        app.poll(&ctx);
        assert!(app.archive.is_none());
        assert!(!discarded.exists());
        assert!(app.status.contains("geannuleerd"));
        assert_eq!(fs::read(&outer).unwrap(), original);
    }

    #[test]
    fn archive_view_and_tool_open_a_readonly_browser() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("file.txt");
        std::fs::write(&source, "archive content").unwrap();
        let path = temp.path().join("test.ZIP");
        tools::zip_create(&[source], &path, &[], &Control::default(), None).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let tar_path = temp.path().join("test.TAR.GZ");
        tar_archive::create(
            &[temp.path().join("file.txt")],
            &tar_path,
            &[],
            &Control::default(),
        )
        .unwrap();
        let mut app = App::new(temp.path().into(), false);
        for job in [
            Job::Preview(path.clone()),
            Job::Work(Work::ZipList(path.clone())),
            Job::Preview(tar_path.clone()),
            Job::Work(Work::TarList(tar_path.clone())),
        ] {
            app.start(job, egui::Context::default());
            let Outcome::Archive(browser) = wait(&mut app).unwrap() else {
                panic!("expected archive browser")
            };
            app.archive = Some(browser);
            assert!(!app.browsing());
            app.archive = None;
        }
        let browser = archive::Browser::load(&path, &Control::default()).unwrap();
        let destination = temp.path().join("not-confirmed");
        app.confirm(Work::ArchiveSelected(
            browser.source.clone(),
            vec![PathBuf::from("file.txt")],
            destination.clone(),
        ));
        app.archive = Some(browser);
        assert!(!destination.exists());
        assert!(app.pending.is_none());
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = egui::Context::default().run(input, |ctx| app.shortcuts(ctx));
        assert!(app.dialog.is_none());
        assert!(app.archive.is_some());
        assert!(!destination.exists());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn embedded_archives_keep_their_side_and_confirmation_target() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("file.txt");
        fs::write(&source, "fixture").unwrap();
        let path = temp.path().join("test.zip");
        tools::zip_create(&[source], &path, &[], &Control::default(), None).unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        fs::create_dir(&left).unwrap();
        fs::create_dir(&right).unwrap();
        fs::create_dir(left.join("subdir")).unwrap();
        fs::create_dir(right.join("subdir")).unwrap();
        let tar_path = temp.path().join("test.tgz");
        tar_archive::create(
            &[temp.path().join("file.txt")],
            &tar_path,
            &[],
            &Control::default(),
        )
        .unwrap();
        for (path, heading) in [
            (&path, "ZIP — archiefbrowser"),
            (&tar_path, "TAR — archiefbrowser"),
        ] {
            for side in [0, 1] {
                let mut app = ready_app(left.clone());
                app.panels[1].navigate(right.clone());
                app.panels[1].wait();
                app.active = side;
                let context = egui::Context::default();
                app.start(Job::Preview(path.clone()), context.clone());
                app.active = 1 - side; // Focus can change while the background listing finishes.
                let Outcome::Archive(browser) = wait(&mut app).unwrap() else {
                    panic!("archive expected");
                };
                app.archive = Some(browser);
                assert_eq!(app.browser_side, side);
                assert!(app.panels_unblocked());
                assert!(!app.browsing());
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 750.0),
                    )),
                    ..Default::default()
                };
                let output = context.run(input, |ctx| app.draw(ctx));
                let label = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Text(text) if text.galley.text() == heading => {
                            Some(text.pos.x)
                        }
                        _ => None,
                    })
                    .expect("archive is rendered in the central panel");
                assert_eq!(label >= 600.0, side == 1);
                let folder = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Text(text)
                            if text.galley.text().ends_with("subdir") =>
                        {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .expect("local destination rows remain visible");
                for click in 1..=2 {
                    let input = egui::RawInput {
                        time: Some(click as f64 * 0.1),
                        events: vec![
                            egui::Event::PointerMoved(folder),
                            egui::Event::PointerButton {
                                pos: folder,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                modifiers: Default::default(),
                            },
                            egui::Event::PointerButton {
                                pos: folder,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: Default::default(),
                            },
                        ],
                        ..Default::default()
                    };
                    let _ = context.run(input, |ctx| app.draw(ctx));
                }
                app.panels[1 - side].wait();
                assert_eq!(
                    app.panels[1 - side].directory.file_name().unwrap(),
                    "subdir"
                );
                assert_eq!(app.browser_side, side);
                let remembered = [
                    app.panels[0].directory.clone(),
                    app.panels[1].directory.clone(),
                ];
                app.request(Action::Trash, &context);
                assert!(
                    app.dialog.is_none(),
                    "hidden local selection is not actionable"
                );
                app.show_tools(
                    &context,
                    None,
                    Some((
                        true,
                        Some(archive::Event::Extract(
                            vec![PathBuf::from("file.txt")],
                            "selected".into(),
                        )),
                    )),
                );
                let Some(Dialog::Execute {
                    work: Work::ArchiveSelected(_, _, destination),
                    ..
                }) = app.dialog.take()
                else {
                    panic!("confirmation expected");
                };
                assert_eq!(destination, app.panels[1 - side].directory.join("selected"));
                assert!(!destination.exists());
                app.show_tools(&context, None, Some((false, None)));
                assert!(app.archive.is_none());
                assert!(app.browsing());
                assert_eq!(app.panels[0].directory, remembered[0]);
                assert_eq!(app.panels[1].directory, remembered[1]);
            }
        }
        // A completed read queued just before closing must not reopen the browser.
        let mut app = ready_app(left);
        let (sender, receiver) = mpsc::channel();
        app.pending = Some(receiver);
        sender
            .send(Ok(Outcome::Archive(
                archive::Browser::load(&path, &Control::default()).unwrap(),
            )))
            .unwrap();
        app.control.cancelled.store(true, Ordering::Relaxed);
        app.poll(&egui::Context::default());
        assert!(app.archive.is_none());
        assert!(app.status.contains("geannuleerd"));
    }

    #[test]
    fn background_jobs_copy_move_rename_mkdir_and_preview() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("bron.txt");
        fs::create_dir(temp.path().join("copies")).unwrap();
        let destination = temp.path().join("copies/bron.txt");
        fs::write(&source, "voorbeeld").unwrap();
        let mut app = ready_app(temp.path().to_path_buf());
        let context = egui::Context::default();
        app.start(
            Job::Work(Work::Transfer {
                sources: vec![source.clone()],
                destination: temp.path().join("copies"),
                moving: false,
                conflict: Conflict::Stop,
            }),
            context.clone(),
        );
        assert!(wait(&mut app).is_ok());
        app.start(
            Job::Rename(destination.clone(), "hernoemd.txt".into()),
            context.clone(),
        );
        assert!(wait(&mut app).is_ok());
        app.start(
            Job::Mkdir(temp.path().to_path_buf(), "map".into()),
            context.clone(),
        );
        assert!(wait(&mut app).is_ok());
        let moved = temp.path().join("map/hernoemd.txt");
        app.start(
            Job::Work(Work::Transfer {
                sources: vec![temp.path().join("copies/hernoemd.txt")],
                destination: temp.path().join("map"),
                moving: true,
                conflict: Conflict::Stop,
            }),
            context.clone(),
        );
        assert!(wait(&mut app).is_ok());
        app.start(Job::Preview(moved.clone()), context);
        let Outcome::Preview(preview) = wait(&mut app).unwrap() else {
            panic!("Geen voorbeeld")
        };
        assert!(preview.text.contains("voorbeeld"));
        assert_eq!(preview.path, moved);
        assert!(!destination.exists());
        assert_eq!(fs::read_to_string(source).unwrap(), "voorbeeld");
    }

    #[test]
    fn persistent_queue_requires_review_and_journals_before_execution() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fs::write(&source, "fixture").unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let settings_path = temp.path().join("settings.json");
        let transfer = |destination: PathBuf| {
            Job::Work(Work::Transfer {
                sources: vec![source.clone()],
                destination,
                moving: false,
                conflict: Conflict::Stop,
            })
        };
        let ctx = egui::Context::default();
        let mut app = ready_app(temp.path().into());
        app.settings_path = Some(settings_path.clone());
        app.remember_queue = true;
        app.start(transfer(first.clone()), ctx.clone());
        assert!(settings::load(&settings_path).unwrap().in_flight.is_some());
        app.start(transfer(second.clone()), ctx.clone());
        let saved = settings::load(&settings_path).unwrap();
        assert_eq!(saved.queue.len(), 1);
        assert!(saved.in_flight.is_some());
        assert!(wait(&mut app).is_ok()); // Simulate termination before the completion is acknowledged.
        drop(app);
        let mut restored = ready_app(temp.path().into());
        restored.settings_path = Some(settings_path.clone());
        restored.restore_queue(&mut settings::load(&settings_path).unwrap());
        assert!(restored.queue_paused && restored.queue_review_required);
        restored.queue_paused = false;
        restored.pump_queue(&ctx);
        assert!(restored.pending.is_none());
        assert!(!second.join("source").exists());
        restored.queue_reviewed = true;
        assert!(
            !restored.resume_reviewed_queue(),
            "unknown in-flight result blocks resumption"
        );
        restored.interrupted_transfer = None;
        assert!(restored.save_queue());
        restored.queue_reviewed = false;
        assert!(!restored.resume_reviewed_queue());
        restored.queue_reviewed = true;
        assert!(restored.resume_reviewed_queue());
        restored.pump_queue(&ctx);
        let saved = settings::load(&settings_path).unwrap();
        assert!(saved.queue.is_empty());
        assert!(saved.in_flight.is_some());
        for _ in 0..1000 {
            restored.poll(&ctx);
            if restored.pending.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(restored.pending.is_none());
        assert_eq!(
            fs::read_to_string(second.join("source")).unwrap(),
            "fixture"
        );
        let saved = settings::load(&settings_path).unwrap();
        assert!(saved.queue.is_empty() && saved.in_flight.is_none());
        assert_eq!(fs::read_to_string(&source).unwrap(), "fixture");
        // Failed checkpoint must not start a mutation or lose the in-memory job.
        let bad = temp.path().join("bad-settings");
        fs::create_dir(&bad).unwrap();
        restored.settings_path = Some(bad);
        restored.start(transfer(temp.path().join("never")), ctx);
        assert!(restored.pending.is_none());
        assert_eq!(restored.queue.len(), 1);
        assert!(restored.queue_paused);
        assert!(!temp.path().join("never").exists());
    }

    #[test]
    fn close_saves_waiting_queue_without_starting_it_and_refuses_failed_save() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fs::write(&source, "keep").unwrap();
        let mut app = ready_app(temp.path().into());
        app.settings_path = Some(temp.path().join("settings.json"));
        app.remember_queue = true;
        app.queue_review_required = true;
        let ctx = egui::Context::default();
        app.start(
            Job::Work(Work::Transfer {
                sources: vec![source.clone()],
                destination: temp.path().join("target"),
                moving: true,
                conflict: Conflict::Replace,
            }),
            ctx.clone(),
        );
        app.queue_review_required = false;
        app.queue_paused = false;
        let close = |app: &mut App| {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
            ctx.run(input, |ctx| app.draw(ctx)).viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose))
        };
        assert!(!close(&mut app));
        assert!(app.pending.is_none() && app.queue_paused);
        assert_eq!(
            settings::load(app.settings_path.as_ref().unwrap())
                .unwrap()
                .queue
                .len(),
            1
        );
        fs::write(app.settings_path.as_ref().unwrap(), "invalid external edit").unwrap();
        assert!(close(&mut app));
        assert!(app.pending.is_none());
        assert_eq!(app.queue.len(), 1);
        assert_eq!(
            fs::read_to_string(app.settings_path.as_ref().unwrap()).unwrap(),
            "invalid external edit"
        );
        assert_eq!(fs::read_to_string(source).unwrap(), "keep");
        assert!(!temp.path().join("target").exists());
    }

    #[test]
    fn queue_checkpoint_survives_exit_without_destructors() {
        const KEY: &str = "VERNIER_QUEUE_EXIT_FIXTURE";
        if let Some(root) = std::env::var_os(KEY) {
            let root = PathBuf::from(root);
            let mut app = App::new(root.clone(), false);
            app.settings_path = Some(root.join("settings.json"));
            app.remember_queue = true;
            app.queue_review_required = true;
            app.start(
                Job::Work(Work::Transfer {
                    sources: vec![root.join("source")],
                    destination: root.join("target"),
                    moving: true,
                    conflict: Conflict::Stop,
                }),
                egui::Context::default(),
            );
            assert!(app.pending.is_none());
            assert_eq!(app.queue.len(), 1);
            assert!(app.persist());
            std::process::exit(0);
        }
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("source"), "fixture").unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::queue_checkpoint_survives_exit_without_destructors",
                "--nocapture",
            ])
            .env(KEY, temp.path())
            .status()
            .unwrap();
        assert!(status.success());
        let mut saved = settings::load(&temp.path().join("settings.json")).unwrap();
        assert_eq!(saved.queue.len(), 1);
        assert!(saved.queue[0].moving);
        let mut app = ready_app(temp.path().into());
        app.restore_queue(&mut saved);
        app.queue_paused = false;
        app.pump_queue(&egui::Context::default());
        assert!(app.pending.is_none());
        assert_eq!(
            fs::read_to_string(temp.path().join("source")).unwrap(),
            "fixture"
        );
        assert!(!temp.path().join("target").exists());
    }

    #[test]
    fn transfer_queue_pauses_on_failure_and_resumes_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        let source = root.join("file.txt");
        fs::write(&source, "queued").unwrap();
        let mut app = ready_app(root.clone());
        let context = egui::Context::default();
        let transfer = |path| {
            Job::Work(Work::Transfer {
                sources: vec![path],
                destination: target.clone(),
                moving: false,
                conflict: Conflict::Stop,
            })
        };
        app.start(transfer(root.join("missing")), context.clone());
        app.start(transfer(source.clone()), context.clone());
        assert_eq!(app.queue.len(), 1);
        let finish = |app: &mut App| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while app.pending.is_some() {
                app.poll(&context);
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        finish(&mut app);
        assert!(app.queue_paused);
        assert_eq!(app.history.len(), 1);
        app.pump_queue(&context);
        assert!(app.pending.is_none());
        assert!(!target.join("file.txt").exists());
        app.queue_paused = false;
        app.pump_queue(&context);
        assert!(app.pending.is_some());
        assert!(app.queue.is_empty());
        finish(&mut app);
        assert_eq!(
            fs::read_to_string(target.join("file.txt")).unwrap(),
            "queued"
        );
        assert_eq!(app.history.len(), 2);
        assert!(app.history[0].0.starts_with("OK"));
        assert!(app.history[1].0.starts_with("FOUT"));
        assert!(app.history[0].1.contains("Bestandskopie gepubliceerd"));
        let (_tx, rx) = mpsc::channel();
        app.pending = Some(rx);
        for _ in 0..33 {
            app.start(transfer(source.clone()), context.clone());
        }
        assert_eq!(app.queue.len(), 32);
        assert!(app.status.contains("bezet/vol"));
        assert_ne!(app.queue[0].id, app.queue[1].id);
        let _ = context.run(egui::RawInput::default(), |ctx| app.show_tasks(ctx));
        assert_eq!(fs::read_to_string(source).unwrap(), "queued");
    }

    #[test]
    fn loading_panels_render_but_cannot_start_file_operations() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(temp.path().into(), false);
        let context = egui::Context::default();
        assert!(app.idle());
        assert!(!app.action_ready(Action::Mkdir));
        app.request(Action::Mkdir, &context);
        assert!(app.dialog.is_none());
        assert!(app.pending.is_none());
        assert!(app.action_ready(Action::Refresh));
        for panel in &mut app.panels {
            panel.wait();
        }
        assert!(app.action_ready(Action::Mkdir));
        app.request(Action::Mkdir, &context);
        assert!(matches!(app.dialog, Some(Dialog::Mkdir { .. })));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn editor_worker_and_app_close_keep_unsaved_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("text.txt");
        fs::write(&path, "original").unwrap();
        let mut app = ready_app(temp.path().to_path_buf());
        app.panels[0].select_step(true);
        let context = egui::Context::default();
        assert_eq!(function_action(egui::Key::F4, false), Some(Action::Edit));
        app.request(Action::Edit, &context);
        let Outcome::Edit(mut doc) = wait(&mut app).unwrap() else {
            panic!("Expected editor document")
        };
        doc.text = "unsaved".into();
        app.editor = Some(editor::Editor::new(doc));
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = context.run(input, |ctx| app.draw(ctx));
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose))
        );
        assert!(app.editor.as_ref().unwrap().document.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        let doc = app.editor.as_ref().unwrap().document.clone();
        app.start(Job::Save(Box::new(doc), None), context);
        let Outcome::Saved(saved) = wait(&mut app).unwrap() else {
            panic!("Expected saved document")
        };
        assert!(!saved.dirty());
        assert_eq!(fs::read_to_string(path).unwrap(), "unsaved");
    }

    #[test]
    fn typing_suppresses_file_commands_but_button_focus_does_not() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = ready_app(temp.path().to_path_buf());
        let context = egui::Context::default();
        let input = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F7,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        app.typing = true;
        let _ = context.run(input(), |ctx| app.shortcuts(ctx));
        assert!(app.dialog.is_none());
        app.typing = false;
        context.memory_mut(|memory| memory.request_focus(egui::Id::new("file-row-button")));
        let _ = context.run(input(), |ctx| app.shortcuts(ctx));
        assert!(matches!(app.dialog, Some(Dialog::Mkdir { .. })));
        assert!(app.pending.is_none());
    }

    #[test]
    fn keyboard_dialogs_require_confirmation_and_escape_cancels() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("bron.txt"), "voorbeeld").unwrap();
        let mut app = ready_app(temp.path().to_path_buf());
        app.panels[0].select_step(true);
        let context = egui::Context::default();
        for (key, action, shift) in [
            (egui::Key::F5, Action::Copy, false),
            (egui::Key::F6, Action::Move, false),
            (egui::Key::F6, Action::Rename, true),
            (egui::Key::F7, Action::Mkdir, false),
        ] {
            assert_eq!(function_action(key, shift), Some(action));
            let modifiers = egui::Modifiers {
                shift,
                ..Default::default()
            };
            let input = egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let _ = context.run(input, |ctx| app.draw(ctx));
            assert!(app.dialog.is_some(), "{action:?}");
            assert!(app.pending.is_none(), "Geen bewerking vóór bevestiging");
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = context.run(input, |ctx| app.draw(ctx));
            assert!(app.dialog.is_none());
        }
        assert_eq!(
            fs::read_to_string(temp.path().join("bron.txt")).unwrap(),
            "voorbeeld"
        );
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
        assert_eq!(function_action(egui::Key::F8, false), Some(Action::Trash));
        assert_eq!(function_action(egui::Key::F3, false), Some(Action::View));
    }
}
