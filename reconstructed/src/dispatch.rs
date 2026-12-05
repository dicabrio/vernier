//! Executes Total Commander commands (see `commands.rs`) against the Vernier app.
//! The `match` over [`Op`] is exhaustive: adding a command without a handler does not compile.
use crate::{
    App, Job,
    commands::{self, Flag, Focus, Names, Op, Page, Param, Same, Side, SideOp, Special, What},
    config::Config,
    jobs::{Purpose, SysJob, SysResult},
    mask::Mask,
    panel::{self, Lock, TypeFilter, View},
    system,
    work::Work,
};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Instant,
};

pub enum Win {
    SelectGroup { side: usize, mark: bool, what: What, text: String },
    Input { title: String, label: String, value: String, action: Input },
    Attributes(Box<AttrForm>),
    Text { title: String, text: String, print: bool },
    Menu { title: String, items: Vec<(String, MenuAction)> },
    CdTree,
    Split { path: PathBuf, size: String },
    Crc { sources: Vec<PathBuf>, algorithm: usize, per_file: bool, name: String },
    Encode { paths: Vec<PathBuf>, format: usize },
    Share { paths: Vec<PathBuf> },
    Encoding,
}

#[derive(Clone)]
pub enum MenuAction {
    Run(String),
    SetCmd(String),
    Navigate(usize, PathBuf),
}

#[derive(Clone)]
pub enum Input {
    RenameTab(usize),
    Comment(PathBuf),
    UserMask(usize),
    SaveSelection { side: usize, utf16: bool, details: bool, header: bool },
    LoadSelection(usize),
    Symlink(PathBuf, PathBuf),
    RenameVolume(PathBuf),
    NetConnect,
    AdminServer,
    Combine(PathBuf),
    SaveTabs,
    OpenTabs,
    SaveSearchName,
    LoadList(usize),
    SaveRenameName,
    SaveSyncName,
}

#[derive(Default, Clone)]
pub struct AttrForm {
    pub paths: Vec<PathBuf>,
    pub mode: String,
    pub hidden: Option<bool>,
    pub locked: Option<bool>,
    pub date: String,
    pub owner: String,
    pub group: String,
    pub recursive: bool,
    pub tc: String,
}

pub enum Quick {
    Text(String),
    Image(egui::TextureHandle),
    Message(String),
}

pub struct State {
    pub config: Config,
    pub config_gen: u64,
    applied_gen: u64,
    pub cmdline: String,
    pub cmd_pos: Option<usize>,
    pub focus_cmdline: bool,
    pub win: Option<Win>,
    pub settings: Option<Page>,
    pub browser: Option<String>,
    pub quick_window: bool,
    pub quick: Option<(PathBuf, Quick)>,
    quick_rx: Option<mpsc::Receiver<(PathBuf, Result<crate::tools::View, String>)>>,
    quick_loading: Option<PathBuf>,
    pub cut: Option<Vec<PathBuf>>,
    pub drives: Vec<(String, PathBuf)>,
    drives_at: Option<Instant>,
    watch_at: Option<Instant>,
    pub trees: [crate::tree::DirTree; 2],
    pub view_list: Vec<PathBuf>,
    pub palette: Option<String>,
    pub hotkeys: Vec<(egui::Modifiers, egui::Key, String)>,
    pub wait_until: Option<Instant>,
    pub script: std::collections::VecDeque<String>,
    pub exit_ok: bool,
    window_applied: bool,
    pub cmd_focused: bool,
    pub browser_key: String,
    pub viewer_find: String,
    pub viewer_encoding: Option<crate::encoding::Encoding>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            config: Config::default(),
            config_gen: 1,
            applied_gen: 0,
            cmdline: String::new(),
            cmd_pos: None,
            focus_cmdline: false,
            win: None,
            settings: None,
            browser: None,
            quick_window: false,
            quick: None,
            quick_rx: None,
            quick_loading: None,
            cut: None,
            drives: vec![],
            drives_at: None,
            watch_at: None,
            trees: Default::default(),
            view_list: vec![],
            palette: None,
            hotkeys: vec![],
            wait_until: None,
            script: Default::default(),
            exit_ok: false,
            window_applied: false,
            cmd_focused: false,
            browser_key: String::new(),
            viewer_find: String::new(),
            viewer_encoding: None,
        }
    }
}

fn sorted_unique(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    paths.dedup();
    paths
}

/// Expand `%P` (full path), `%N` (name), `%D` (directory), `%1`/`%2` (two files) for user commands.
pub fn expand(template: &str, path: Option<&Path>, directory: &Path, second: Option<&Path>) -> String {
    // One pass, so a substituted (quoted) file name is never scanned for placeholders again.
    let q = |p: &Path| system::quote(&p.to_string_lossy());
    let mut text = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        let value = match (c, chars.peek()) {
            ('%', Some('D')) => Some(q(directory)),
            ('%', Some('P' | '1')) => path.map(q),
            ('%', Some('N')) => path.map(|p| system::quote(&p.file_name().unwrap_or_default().to_string_lossy())),
            ('%', Some('2')) => second.map(q),
            _ => None,
        };
        match value {
            Some(value) => {
                chars.next();
                text.push_str(&value);
            }
            None => text.push(c),
        }
    }
    text
}

impl App {
    fn side(&self, side: Side) -> usize {
        side.index(self.active)
    }

    pub fn config_changed(&mut self) {
        self.tc.config_gen += 1;
    }

    pub fn need_local(&mut self) -> bool {
        if self.has_browser() {
            self.status = "Sluit eerst de archief-/externe browser voor deze opdracht".into();
            return false;
        }
        if !self.panels_unblocked() {
            self.status = "Sluit eerst het open venster".into();
            return false;
        }
        true
    }

    fn need_idle(&mut self) -> bool {
        if !self.need_local() {
            return false;
        }
        if self.pending.is_some() {
            self.status = "Wacht tot de lopende taak klaar is".into();
            return false;
        }
        true
    }

    fn selection(&mut self) -> Option<Vec<PathBuf>> {
        let paths = self.panels[self.active].selected_paths();
        if paths.is_empty() {
            self.status = "Selecteer eerst een bestand of map".into();
            None
        } else {
            Some(paths)
        }
    }

    fn one_file(&mut self) -> Option<PathBuf> {
        let file = self.panels[self.active].selected_file();
        if file.is_none() {
            self.status = "Zet de cursor op een gewoon bestand".into();
        }
        file
    }

    pub fn sys(&mut self, job: SysJob, context: &egui::Context) {
        self.start(Job::Sys(job), context.clone());
    }

    fn mutate(&mut self, job: SysJob) {
        self.confirm(Work::System(job));
    }

    fn menu(&mut self, title: &str, items: Vec<(String, MenuAction)>) {
        if items.is_empty() {
            self.status = format!("{title}: geen items");
            return;
        }
        self.tc.win = Some(Win::Menu { title: title.into(), items });
    }

    fn text_window(&mut self, title: &str, text: String) {
        self.tc.win = Some(Win::Text { title: title.into(), text, print: false });
    }

    fn input(&mut self, title: &str, label: &str, value: String, action: Input) {
        self.tc.win = Some(Win::Input { title: title.into(), label: label.into(), value, action });
    }

    fn set_clipboard_text(&mut self, context: &egui::Context, text: String, what: &str) {
        let lines = text.lines().count();
        context.copy_text(text);
        self.status = format!("{what} naar klembord ({lines} regels)");
    }

    fn names(&self, side: usize, kind: Names) -> Vec<String> {
        let panel = &self.panels[side];
        panel
            .selected_paths()
            .iter()
            .map(|p| match kind {
                Names::Name => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                Names::Full => p.display().to_string(),
                Names::Net => system::network_name(p),
                Names::PathOnly => {
                    let mut s = p.parent().unwrap_or(p).display().to_string();
                    if !s.ends_with('/') {
                        s.push('/');
                    }
                    s
                }
            })
            .collect()
    }

    fn details(&self, side: usize, header: bool, kind: Names) -> String {
        let panel = &self.panels[side];
        let columns = panel.column_set();
        let mut text = String::new();
        if header {
            text.push_str(&columns.iter().map(|c| c.label()).collect::<Vec<_>>().join("\t"));
            text.push('\n');
        }
        let selected = panel.selected_paths();
        for entry in panel.entries().iter().filter(|e| selected.contains(&e.path)) {
            let cells: Vec<String> = columns
                .iter()
                .map(|column| match column {
                    crate::config::Column::Name => match kind {
                        Names::Name => entry.name.clone(),
                        Names::Net => system::network_name(&entry.path),
                        _ => entry.path.display().to_string(),
                    },
                    crate::config::Column::Ext => entry.extension(),
                    crate::config::Column::Size => panel.size_of(entry).map(|s| s.to_string()).unwrap_or_else(|| "<MAP>".into()),
                    crate::config::Column::Date => entry.modified.map(panel::format_time).unwrap_or_default(),
                    crate::config::Column::Attributes => panel::mode_string(entry),
                    crate::config::Column::Owner => panel::user_name(entry.uid),
                    crate::config::Column::Comment => panel.comment(entry).cloned().unwrap_or_default(),
                    crate::config::Column::Kind => if entry.directory { "Map".into() } else { "Bestand".into() },
                })
                .collect();
            text.push_str(&cells.join("\t"));
            text.push('\n');
        }
        text
    }

    fn encode_text(text: &str, utf16: bool) -> Vec<u8> {
        if utf16 {
            let mut bytes = vec![0xFF, 0xFE];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        } else {
            text.as_bytes().to_vec()
        }
    }

    fn resolve_path(&self, text: &str) -> PathBuf {
        let text = text.trim();
        let expanded = if let Some(rest) = text.strip_prefix("~/") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)).unwrap_or_else(|| PathBuf::from(text))
        } else if text == "~" {
            std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
        } else {
            PathBuf::from(text)
        };
        if expanded.is_absolute() {
            expanded
        } else {
            self.panels[self.active].directory.join(expanded)
        }
    }

    fn special(&self, special: Special) -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        match special {
            Special::Desktop => Some(home.join("Desktop")),
            Special::Computer => Some(PathBuf::from("/Volumes")),
            Special::Fonts => Some(home.join("Library/Fonts")),
            Special::Network => Some(PathBuf::from("/Network")),
            Special::Trash => Some(home.join(".Trash")),
            Special::Settings | Special::Printers => None,
        }
    }

    pub fn select_with_mask(&mut self, side: usize, mark: bool, what: What, spec: &str) {
        let mask = match Mask::new(spec) {
            Ok(mask) => mask,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        let folders_cfg = self.tc.config.select_folders;
        let count = self.panels[side].mark_where(mark, |e| {
            let kind_ok = match what {
                What::Both => true,
                What::Files => !e.directory,
                What::Folders => e.directory,
                What::Configured => folders_cfg || !e.directory,
            };
            kind_ok && mask.matches(&e.name, e.directory)
        });
        self.status = format!("{count} items {}", if mark { "geselecteerd" } else { "gedeselecteerd" });
    }

    fn drive_letter(&self, letter: char) -> Option<PathBuf> {
        let drives = &self.tc.drives;
        match letter {
            'A' => drives.first().map(|d| d.1.clone()),
            'C' => Some(PathBuf::from("/")),
            'B' => None,
            other => drives.get(2 + (other as usize - 'D' as usize)).map(|d| d.1.clone()),
        }
    }

    /// Run a command-line string: `cm_*`, a parameter command, `cd`, or a shell command.
    pub fn run_line(&mut self, line: &str, context: &egui::Context) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        // Parameter commands first: CM_WAIT looks like a cm_ command but takes an argument.
        if let Some(param) = commands::parse_param(line) {
            if matches!(param, Param::Wait(_)) || self.need_local() {
                self.run_param(param, context);
            }
            return;
        }
        if let Some((name, param)) = line.split_once(char::is_whitespace)
            && name.to_ascii_lowercase().starts_with("cm_")
        {
            self.run_command(name, context);
            if !param.trim().is_empty() {
                self.status.push_str(&format!(" (parameter genegeerd: {param})"));
            }
            return;
        }
        if line.to_ascii_lowercase().starts_with("cm_") || commands::parse(line).is_some() && !line.contains(' ') && line.starts_with("cm") {
            self.run_command(line, context);
            return;
        }
        if (line == "cd" || line.starts_with("cd ")) && !self.need_local() {
            return;
        }
        if let Some(rest) = line.strip_prefix("cd ").or_else(|| (line == "cd").then_some("~")) {
            let path = self.resolve_path(rest);
            self.panels[self.active].navigate(path);
            return;
        }
        if !self.need_idle() {
            return;
        }
        let directory = self.panels[self.active].directory.clone();
        self.sys(SysJob::Shell(line.into(), directory), context);
    }

    /// Run a button/hotkey/menu target: an internal command or a shell command with parameters.
    pub fn run_button(&mut self, button: &crate::config::Button, context: &egui::Context) {
        if button.command.contains('\n') {
            self.tc.script.extend(button.command.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from));
            return;
        }
        if button.command.to_ascii_lowercase().starts_with("cm_") || commands::parse_param(&button.command).is_some() {
            self.run_line(&button.command, context);
            return;
        }
        let cursor = self.panels[self.active].cursor_path();
        let directory = self.panels[self.active].directory.clone();
        let other = self.panels[1 - self.active].cursor_path();
        let params = expand(&button.params, cursor.as_deref(), &directory, other.as_deref());
        let program = button.command.trim();
        let line = if program.ends_with(".app") || Path::new(program).extension().is_some_and(|e| e == "app") {
            format!("open -a {} {}", system::quote(program), params)
        } else {
            format!("{program} {params}")
        };
        self.run_line(&line, context);
    }

    pub fn run_command(&mut self, name: &str, context: &egui::Context) {
        if let Some((_, reason)) = commands::NOT_APPLICABLE.iter().find(|(n, _)| n.eq_ignore_ascii_case(name.trim())) {
            self.status = format!("{name}: {reason}");
            return;
        }
        match commands::parse(name) {
            Some(op) if !Self::always_allowed(op) && (self.has_browser() || !self.panels_unblocked()) => {
                self.status = format!("{name}: sluit eerst de archief-/externe browser of het open venster");
            }
            Some(op) => {
                self.log(&format!("Opdracht {name}"));
                self.execute(op, context);
            }
            None => self.status = format!("Onbekende opdracht: {name}"),
        }
    }

    fn log(&self, line: &str) {
        if !self.tc.config.log || self.tc.config.log_file.as_os_str().is_empty() {
            return;
        }
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.tc.config.log_file) {
            let _ = writeln!(file, "{} {line}", panel::format_time(std::time::SystemTime::now()));
        }
    }

    fn toggle(&mut self, flag: Flag) {
        let c = &mut self.tc.config;
        let slot: &mut bool = match flag {
            Flag::ButtonBar => &mut c.button_bar,
            Flag::ButtonBar2 => &mut c.button_bar2,
            Flag::DriveButtons => &mut c.drive_buttons,
            Flag::TwoDriveButtons => &mut c.two_drive_bars,
            Flag::FlatDriveButtons => &mut c.flat_buttons,
            Flag::FlatInterface => &mut c.flat_interface,
            Flag::DriveCombo => &mut c.drive_combo,
            Flag::CurDir => &mut c.cur_dir,
            Flag::BreadCrumbs => &mut c.breadcrumbs,
            Flag::TabHeader => &mut c.tab_header,
            Flag::StatusBar => &mut c.status_bar,
            Flag::CmdLine => &mut c.command_line,
            Flag::KeyButtons => &mut c.key_buttons,
            Flag::DirTabs => &mut c.dir_tabs,
            Flag::HistHotButtons => &mut c.hist_hot_buttons,
            Flag::OverlayIcons => &mut c.overlay_icons,
            Flag::WatchDirs => &mut c.watch,
            Flag::IgnoreList => &mut c.ignore_on,
            Flag::ColorsByType => &mut c.colors_on,
            Flag::FileTips => &mut c.tooltips,
            Flag::Vertical => &mut c.vertical,
            Flag::AutoViewModes => &mut c.auto_view_modes,
            Flag::SyncChangeDir => &mut c.sync_change_dir,
        };
        *slot = !*slot;
        let state = *slot;
        self.status = format!("{flag:?}: {}", if state { "aan" } else { "uit" });
        self.config_changed();
    }

    fn execute_side(&mut self, side: usize, op: SideOp, context: &egui::Context) {
        let drives = self.tc.drives.clone();
        let panel = &mut self.panels[side];
        match op {
            SideOp::View(view) => {
                panel.view = if panel.view == view && view != View::Full { View::Full } else { view };
                if panel.view == View::Tree {
                    let dir = panel.directory.clone();
                    panel.tree.reveal(&dir);
                }
                if panel.view == View::QuickView {
                    self.active = 1 - side;
                }
            }
            SideOp::Comments => {
                panel.comments_column = !panel.comments_column;
            }
            SideOp::HideQuickView => {
                if panel.view == View::QuickView {
                    panel.view = View::Full;
                }
            }
            SideOp::Execs => panel.type_filter = TypeFilter::Executables,
            SideOp::AllFiles => panel.type_filter = TypeFilter::All,
            SideOp::UserSpec => panel.type_filter = TypeFilter::Mask(panel.user_mask.clone()),
            SideOp::UserDef => {
                let value = panel.user_mask.clone();
                self.input("Bestandstype kiezen", "Masker, bv. *.txt *.md | *.bak", value, Input::UserMask(side));
            }
            SideOp::Sort(sort) => panel.set_sort(sort),
            SideOp::NegOrder => panel.reverse_order(),
            SideOp::OpenDrives => {
                let items = drives.into_iter().map(|(n, p)| (format!("{n}  —  {}", p.display()), MenuAction::Navigate(side, p))).collect();
                self.menu(if side == 0 { "Volume links" } else { "Volume rechts" }, items);
            }
            SideOp::CustomViewMenu => {
                let sets = self.tc.config.column_sets.clone();
                let items = sets
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.name.clone(), MenuAction::Run(format!("cm_{}CustomView{}", if side == 0 { "Left" } else { "Right" }, i + 1))))
                    .collect();
                self.menu("Kolomweergaven", items);
            }
            SideOp::PathFocus => {
                panel.focus_path = true;
                self.active = side;
            }
            SideOp::ViewModeList => {
                let modes = self.tc.config.view_modes.clone();
                let prefix = if side == 0 { "Left" } else { "Right" };
                let mut items = vec![("Standaard (geen kleuren/pictogrammen)".to_string(), MenuAction::Run(format!("cm_{prefix}ViewMode0")))];
                items.extend(modes.iter().enumerate().map(|(i, m)| (m.name.clone(), MenuAction::Run(format!("cm_{prefix}ViewMode{}", i + 1)))));
                self.menu("Weergavemodi", items);
            }
            SideOp::DirBranch(selected) => panel.toggle_branch(selected),
            SideOp::ActivateTab(n) => {
                if n >= 1 && n <= panel.tabs().len() {
                    panel.activate_tab(n - 1);
                }
            }
            SideOp::SortByCol(n) => panel.sort_by_column(n),
            SideOp::CustomView(n) => {
                let count = self.tc.config.column_sets.len();
                if n >= 1 && n <= count {
                    panel.columns = n - 1;
                    panel.view = View::Full;
                } else if n == 0 {
                    self.status = "OPENCUSTOMVIEW verwacht een weergavenaam".into();
                }
            }
            SideOp::NextCustomView(forward) => {
                let count = self.tc.config.column_sets.len().max(1);
                panel.columns = if forward { (panel.columns + 1) % count } else { (panel.columns + count - 1) % count };
                panel.view = View::Full;
            }
            SideOp::ViewMode(n) => {
                panel.view_mode = if n == 0 { None } else { Some(n - 1) };
                self.config_changed();
            }
            SideOp::TabsList => {
                let items: Vec<(String, MenuAction)> = panel
                    .tabs()
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (format!("{}  —  {}", t.title(), t.path.display()), MenuAction::Run(format!("cm_{}ActivateTab{}", if side == 0 { "Left" } else { "Right" }, i + 1))))
                    .collect();
                let mut items = items;
                items.push(("Tabs opslaan…".into(), MenuAction::Run("TABSAVEDIALOG".into())));
                items.push(("Tabs laden…".into(), MenuAction::Run("TABOPENDIALOG".into())));
                self.menu("Tabs", items);
            }
        }
        let _ = context;
    }

    pub fn execute(&mut self, op: Op, context: &egui::Context) {
        let a = self.active;
        match op {
            Op::Side(side, op) => {
                let index = self.side(side);
                self.execute_side(index, op, context);
            }
            // ---------- file operations ----------
            Op::List { multi, plugins: _ } => {
                if multi {
                    let files: Vec<_> = self.panels[a].selected_paths().into_iter().filter(|p| p.is_file()).collect();
                    if let Some(first) = files.first().cloned() {
                        self.tc.view_list = files;
                        self.start(Job::Preview(first), context.clone());
                    } else {
                        self.status = "Selecteer bestanden om te bekijken".into();
                    }
                } else if let Some(line) = self.assoc_line(|x| &x.view) {
                    self.run_line(&line, context);
                } else if self.tc.config.use_ext_viewer && let Some(file) = self.panels[a].selected_file() {
                    let line = expand(&self.tc.config.ext_viewer.clone(), Some(&file), &self.panels[a].directory.clone(), None);
                    self.run_line(&line, context);
                } else {
                    self.request(crate::Action::View, context);
                }
            }
            Op::ListExternal => {
                if let Some(file) = self.one_file() {
                    let line = expand(&self.tc.config.ext_viewer.clone(), Some(&file), &self.panels[a].directory.clone(), None);
                    self.run_line(&line, context);
                }
            }
            Op::Edit => {
                if let Some(line) = self.assoc_line(|x| &x.edit) {
                    self.run_line(&line, context);
                } else if self.tc.config.use_ext_editor && let Some(file) = self.panels[a].selected_file() {
                    let line = expand(&self.tc.config.ext_editor.clone(), Some(&file), &self.panels[a].directory.clone(), None);
                    self.run_line(&line, context);
                } else {
                    self.request(crate::Action::Edit, context);
                }
            }
            Op::EditNewFile => self.request(crate::Action::NewFile, context),
            Op::EditFileMenu => {
                let items = ["Naamloos.txt", "Notities.md", "script.sh", "data.csv", "pagina.html", "config.json"]
                    .iter()
                    .map(|n| (format!("Nieuw: {n}"), MenuAction::Run(format!("NEWFILE {n}"))))
                    .collect();
                self.menu("Nieuw bestand", items);
            }
            Op::Copy => self.request(crate::Action::Copy, context),
            Op::RenMov => self.request(crate::Action::Move, context),
            Op::RenameOnly => self.request(crate::Action::Rename, context),
            Op::Delete => self.request(crate::Action::Trash, context),
            Op::MkDir { other } => {
                if other {
                    if self.need_local() {
                        self.dialog = Some(crate::Dialog::Mkdir { directory: self.panels[1 - a].directory.clone(), name: String::new() });
                    }
                } else {
                    self.request(crate::Action::Mkdir, context);
                }
            }
            Op::CopySamePanel => {
                if self.need_idle() && let Some(sources) = self.selection() {
                    self.dialog = Some(crate::Dialog::Transfer {
                        sources,
                        destination: self.panels[a].directory.clone(),
                        moving: false,
                        conflict: crate::operations::Conflict::KeepBoth,
                    });
                }
            }
            Op::TestArchive => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    self.sys(SysJob::TestArchives(paths), context);
                }
            }
            Op::PackFiles { moving } => {
                if self.need_local() && self.selection().is_some() {
                    let mut toolbox = crate::toolbox::Toolbox::at("pack");
                    let name = self.panels[a]
                        .selected_paths()
                        .first()
                        .and_then(|p| p.file_stem())
                        .map(|s| format!("{}.{}", s.to_string_lossy(), self.tc.config.packer))
                        .unwrap_or_else(|| "archief.zip".into());
                    if moving {
                        // cm_MoveToArchive: pack into the other panel, then sources to the Trash (one confirmation).
                        if self.need_idle() && let Some(sources) = self.selection() {
                            let archive = self.panels[1 - a].directory.join(&name);
                            let work = match self.tc.config.packer.as_str() {
                                "tar" | "tgz" => Work::TarCreate(sources.clone(), archive),
                                "7z" => Work::SevenCreate(sources.clone(), archive),
                                _ => Work::ZipCreate(sources.clone(), archive, None),
                            };
                            self.mutate(SysJob::PackMove(Box::new(work), sources));
                        }
                    } else {
                        toolbox.set_output(&name);
                        toolbox.connections = self.connections.clone();
                        self.toolbox = Some(toolbox);
                    }
                }
            }
            Op::UnpackFiles => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    let archives: Vec<_> = paths.into_iter().filter(|p| crate::archive::supported(p)).collect();
                    if archives.is_empty() {
                        self.status = "Selecteer ondersteunde archieven om uit te pakken".into();
                    } else {
                        self.mutate(SysJob::Unpack(archives, self.panels[1 - a].directory.clone()));
                    }
                }
            }
            Op::Properties => {
                if let Some(path) = self.panels[a].cursor_path() {
                    self.sys(SysJob::Properties(path), context);
                }
            }
            Op::ModernShare => {
                if let Some(paths) = self.selection() {
                    self.tc.win = Some(Win::Share { paths });
                }
            }
            Op::CreateShortcut => {
                if self.need_idle() && let Some(source) = self.panels[a].cursor_path() {
                    let name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let target = self.panels[1 - a].directory.join(&name);
                    self.input("Snelkoppeling maken", "Naam van de symbolische link in het andere paneel (eindig op .alias voor een Finder-alias):", name, Input::Symlink(source, target));
                }
            }
            Op::Return => {
                if let Some(path) = self.panels[a].activate() {
                    self.start(Job::Preview(path), context.clone());
                }
            }
            Op::OpenAsUser => {
                if self.need_idle() && let Some(path) = self.panels[a].cursor_path() {
                    self.mutate(SysJob::Admin(system::quote(&path.to_string_lossy())));
                }
            }
            Op::Split => {
                if self.need_idle() && let Some(path) = self.one_file() {
                    self.tc.win = Some(Win::Split { path, size: "100 MiB".into() });
                }
            }
            Op::Combine => {
                if self.need_idle() && let Some(path) = self.one_file() {
                    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    self.input("Bestanden samenvoegen", "Doelnaam in het andere paneel (leeg = naam uit .CRC):", name, Input::Combine(path));
                }
            }
            Op::Encode => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    self.tc.win = Some(Win::Encode { paths, format: 0 });
                }
            }
            Op::Decode => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    self.mutate(SysJob::Decode(paths, self.panels[1 - a].directory.clone()));
                }
            }
            Op::CrcCreate => {
                if self.need_idle() && let Some(sources) = self.selection() {
                    let name = sources[0].file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    self.tc.win = Some(Win::Crc { sources, algorithm: 3, per_file: false, name });
                }
            }
            Op::CrcCheck => {
                if self.need_idle() && let Some(path) = self.one_file() {
                    self.sys(SysJob::CrcVerify(path), context);
                }
            }
            Op::SetAttrib | Op::Permissions | Op::Owner => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    let mut form = AttrForm { paths: paths.clone(), ..Default::default() };
                    if let Ok(info) = crate::attributes::describe(&paths[0]) {
                        form.mode = format!("{:o}", info.octal);
                        form.owner = info.owner;
                        form.group = info.group;
                        form.date = panel::format_time(info.modified);
                    }
                    self.tc.win = Some(Win::Attributes(Box::new(form)));
                }
            }
            // ---------- configuration ----------
            Op::Config(page) => self.tc.settings = Some(page),
            Op::SaveSettings => {
                self.persist();
            }
            Op::EditIni => {
                if let Some(path) = self.settings_path.clone() {
                    self.persist();
                    self.start(Job::Edit(path), context.clone());
                    self.status = "Instellingen geopend in de editor; wijzigingen gelden na herstart".into();
                }
            }
            Op::SaveDirHistory => {
                // Tabs, paths and the back history (PanelState.history) are saved with the settings.
                self.persist();
            }
            // ---------- network ----------
            Op::NetConnect => self.input("Verbinden met server", "URL (smb://server/share, afp://, nfs://, ftp://):", "smb://".into(), Input::NetConnect),
            Op::NetDisconnect => {
                let items: Vec<_> = system::network_mounts()
                    .into_iter()
                    .map(|(point, source)| (format!("Ontkoppel {} ({source})", point.display()), MenuAction::Run(format!("UNMOUNT {}", point.display()))))
                    .collect();
                self.menu("Netwerkvolumes ontkoppelen", items);
            }
            Op::NetShare(on) => {
                if self.need_idle() {
                    let dir = self.panels[a].cursor_path().filter(|p| p.is_dir()).unwrap_or_else(|| self.panels[a].directory.clone());
                    self.mutate(SysJob::ShareDir(dir, on));
                }
            }
            Op::AdministerServer => self.input("Beheershare openen", "Server (opent smb://server/<share>$):", String::new(), Input::AdminServer),
            Op::ShowFileUser => {
                if let Some(path) = self.panels[a].cursor_path() {
                    self.sys(SysJob::Lsof(path), context);
                }
            }
            // ---------- misc ----------
            Op::GetFileSpace => {
                let paths = self.panels[a].selected_paths();
                let dirs: Vec<_> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
                self.panels[a].count_dir_sizes(Some(if dirs.is_empty() { vec![] } else { dirs }));
                self.status = "Ruimte berekenen… (grootte verschijnt in de kolom en statusregel)".into();
            }
            Op::CountDirContent => {
                self.panels[a].count_dir_sizes(None);
                self.status = "Mapgroottes berekenen…".into();
            }
            Op::LoadOnDemand { selected } => {
                let only = selected.then(|| self.panels[a].selected_paths().into_iter().filter(|p| p.is_dir()).collect());
                self.panels[a].count_dir_sizes(only);
            }
            Op::StopOnDemand => self.panels[a].stop_dir_sizes(),
            Op::VolumeId => {
                let dir = self.panels[a].directory.clone();
                let volume = self.tc.drives.iter().filter(|(_, p)| dir.starts_with(p) && p != Path::new("/") && p.starts_with("/Volumes")).map(|(_, p)| p.clone()).next();
                match volume {
                    Some(volume) => {
                        let name = volume.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        self.input("Volumenaam", "Nieuwe naam voor dit volume:", name, Input::RenameVolume(volume));
                    }
                    None => self.sys(SysJob::VolumeInfo(dir), context),
                }
            }
            Op::VersionInfo => {
                if let Some(path) = self.panels[a].cursor_path() {
                    self.sys(SysJob::VersionInfo(path), context);
                }
            }
            Op::ExecuteDos => {
                let dir = self.panels[a].directory.clone();
                if let Err(e) = system::terminal(&dir) {
                    self.status = e.to_string();
                }
            }
            Op::CompareDirs { subdirs } => self.compare_dirs(subdirs),
            Op::ContextMenu | Op::ContextMenuInternal => {
                let items = self.context_items().into_iter().map(|(l, c)| (l, MenuAction::Run(c))).collect();
                self.menu("Contextmenu", items);
            }
            Op::DriveContextMenu => {
                let dir = self.panels[a].directory.clone();
                let volume = self.tc.drives.iter().filter(|(_, p)| dir.starts_with(p)).max_by_key(|(_, p)| p.as_os_str().len()).map(|(_, p)| p.clone()).unwrap_or(dir);
                let v = volume.display().to_string();
                self.menu(
                    "Volume",
                    vec![
                        ("Informatie".into(), MenuAction::Run(format!("VOLUMEINFO {v}"))),
                        ("Toon in Finder".into(), MenuAction::Run(format!("REVEAL {v}"))),
                        ("Ontkoppelen".into(), MenuAction::Run(format!("UNMOUNT {v}"))),
                        ("Uitwerpen".into(), MenuAction::Run(format!("EJECT {v}"))),
                        ("Naam wijzigen".into(), MenuAction::Run("cm_VolumeId".into())),
                    ],
                );
            }
            Op::EditComment => {
                let cursor = self.panels[a].cursor_entry().cloned();
                if let Some(entry) = cursor {
                    let current = self.panels[a].comment(&entry).cloned().unwrap_or_default();
                    self.input("Bestandscommentaar (descript.ion)", &format!("Commentaar voor {}:", entry.name), current, Input::Comment(entry.path));
                }
            }
            Op::Focus(focus) => match focus {
                Focus::Left => self.active = 0,
                Focus::Right => self.active = 1,
                Focus::Source => {}
                Focus::Target => self.active = 1 - a,
                Focus::CmdLine => {
                    self.tc.config.command_line = true;
                    self.tc.focus_cmdline = true;
                }
                Focus::ButtonBar => {
                    self.tc.config.button_bar = true;
                    self.status = "Knoppenbalk: gebruik Tab om door de knoppen te gaan".into();
                }
                Focus::Tree(side) => {
                    let index = self.side(side);
                    if self.tc.config.separate_tree == 0 {
                        self.tc.config.separate_tree = 2;
                    }
                    self.active = index;
                }
                Focus::MainMenu => self.tc.palette = Some(String::new()),
            },
            Op::UnloadPlugins => {
                self.status = "Plugins draaien per aanroep als apart proces; er zijn geen geladen plugins om te ontladen".into();
            }
            Op::Exchange => {
                let (left, right) = self.panels.split_at_mut(1);
                let (a_tabs, a_index) = left[0].take_tabs();
                let (b_tabs, b_index) = right[0].take_tabs();
                left[0].set_tabs(b_tabs, b_index, false);
                right[0].set_tabs(a_tabs, a_index, false);
            }
            Op::MatchSrc => {
                let dir = self.panels[a].directory.clone();
                self.panels[1 - a].navigate(dir);
            }
            Op::ReloadThumbs { selected } => self.panels[a].reload_thumbs(selected),
            Op::ReloadIcons => {
                for p in &mut self.panels {
                    p.reload_thumbs(false);
                }
                self.tc.drives_at = None;
            }
            // ---------- print ----------
            Op::PrintDir { sub } => {
                let dir = self.panels[a].directory.clone();
                self.sys(SysJob::Listing(dir, sub), context);
            }
            Op::PrintFile => {
                if self.need_idle() && let Some(paths) = self.selection() {
                    let files: Vec<_> = paths.into_iter().filter(|p| p.is_file()).collect();
                    if !files.is_empty() {
                        self.mutate(SysJob::Print(files));
                    }
                }
            }
            // ---------- mark ----------
            Op::SelectGroup { mark, what, preload_ext } => {
                let text = if preload_ext {
                    self.panels[a].cursor_entry().map(|e| format!("*.{}", e.extension())).unwrap_or_else(|| "*.*".into())
                } else {
                    "*.*".into()
                };
                self.tc.win = Some(Win::SelectGroup { side: a, mark, what, text });
            }
            Op::SelectAll { mark, what } => {
                let folders_cfg = self.tc.config.select_folders;
                let panel = &mut self.panels[a];
                if !mark && what == What::Both {
                    panel.clear_marks();
                } else {
                    panel.mark_where(mark, |e| match what {
                        What::Both => true,
                        What::Files => !e.directory,
                        What::Folders => e.directory,
                        What::Configured => folders_cfg || !e.directory,
                    });
                }
            }
            Op::Invert(what) => {
                let folders = match what {
                    What::Both | What::Folders => true,
                    What::Files => false,
                    What::Configured => self.tc.config.select_folders,
                };
                self.panels[a].invert(what != What::Folders, folders);
            }
            Op::SelectSame { mark, same } => {
                let Some(entry) = self.panels[a].cursor_entry().cloned() else {
                    self.status = "Zet de cursor op een bestand".into();
                    return;
                };
                let stem = |name: &str| Path::new(name).file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
                let count = self.panels[a].mark_where(mark, |e| match same {
                    Same::Ext => !e.directory && e.extension().eq_ignore_ascii_case(&entry.extension()),
                    Same::Name => stem(&e.name) == stem(&entry.name),
                    Same::NameExt => {
                        Path::new(&e.name).file_name().map(|n| n.to_string_lossy().to_lowercase())
                            == Path::new(&entry.name).file_name().map(|n| n.to_string_lossy().to_lowercase())
                    }
                    Same::Path => e.path.parent() == entry.path.parent(),
                });
                self.status = format!("{count} items {}", if mark { "geselecteerd" } else { "gedeselecteerd" });
            }
            Op::RestoreSelection => {
                let n = self.panels[a].restore_selection();
                self.status = format!("{n} items opnieuw geselecteerd");
            }
            Op::SaveSelection => {
                self.panels[a].remember_selection();
                self.status = "Selectie tijdelijk bewaard (cm_RestoreSelection zet hem terug)".into();
            }
            Op::SaveSelectionToFile { utf16 } => {
                let file = self.panels[a].directory.join("selectie.txt").display().to_string();
                self.input("Selectie opslaan", "Bestand:", file, Input::SaveSelection { side: a, utf16, details: false, header: false });
            }
            Op::SaveDetailsToFile { header, utf16 } => {
                let file = self.panels[a].directory.join("details.txt").display().to_string();
                self.input("Kolommen opslaan", "Bestand:", file, Input::SaveSelection { side: a, utf16, details: true, header });
            }
            Op::LoadSelectionFromFile => {
                let file = self.panels[a].directory.join("selectie.txt").display().to_string();
                self.input("Selectie laden", "Bestand met één naam/pad per regel:", file, Input::LoadSelection(a));
            }
            Op::LoadSelectionFromClip => self.sys(SysJob::ClipboardText(Purpose::LoadSelection(a)), context),
            Op::MarkCursor(mode) => self.panels[a].mark_cursor(mode),
            // ---------- clipboard ----------
            Op::CutToClipboard | Op::CopyToClipboard => {
                if let Some(paths) = self.selection() {
                    self.tc.cut = (op == Op::CutToClipboard).then(|| paths.clone());
                    self.sys(SysJob::ClipboardSet(paths), context);
                }
            }
            Op::Paste => {
                if self.need_idle() {
                    let destination = self.panels[a].directory.clone();
                    self.sys(SysJob::ClipboardRead(Purpose::Paste { destination, moving: false }), context);
                }
            }
            Op::CopyNames(kind) => {
                let text = self.names(a, kind).join("\n");
                self.set_clipboard_text(context, text, "Namen");
            }
            Op::CopyPathOf(side) => {
                let mut text = self.panels[self.side(side)].directory.display().to_string();
                if !text.ends_with('/') {
                    text.push('/');
                }
                self.set_clipboard_text(context, text, "Pad");
            }
            Op::CopyDetails { header, names } => {
                let text = self.details(a, header, names);
                self.set_clipboard_text(context, text, "Kolommen");
            }
            // ---------- FTP ----------
            Op::FtpConnect | Op::FtpNew => {
                let mut toolbox = crate::toolbox::Toolbox::at("network");
                toolbox.connections = self.connections.clone();
                self.toolbox = Some(toolbox);
            }
            Op::FtpDisconnect => {
                if self.remote_browser.take().is_some() || self.other_remote_browser.take().is_some() {
                    if self.pending.is_some() {
                        self.control.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    self.status = "Externe verbinding gesloten".into();
                }
            }
            Op::FtpHidden => match self.remote_browser.as_mut().or(self.other_remote_browser.as_mut()) {
                Some(b) => {
                    b.toggle_hidden();
                    self.status = format!("Verborgen externe bestanden: {}", if b.show_hidden() { "zichtbaar" } else { "verborgen" });
                }
                None => self.status = "Geen externe browser open".into(),
            },
            Op::FtpAbort => {
                if self.pending.is_some() {
                    self.control.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.status = "Lopende opdracht wordt afgebroken".into();
                } else {
                    self.status = "Er loopt geen opdracht".into();
                }
            }
            Op::FtpResume => {
                let event = self.remote_browser.as_ref().and_then(|b| b.resume_event());
                match event {
                    Some(event) => self.handle_remote_event(context, event),
                    None => self.status = "Vink in de externe browser één bestand aan en vul de naam van het gedeeltelijke lokale bestand in".into(),
                }
            }
            Op::FtpMode => {
                let items = vec![
                    ("Binair".into(), MenuAction::Run("FTPMODE binary".into())),
                    ("ASCII".into(), MenuAction::Run("FTPMODE ascii".into())),
                    ("Automatisch (op extensie)".into(), MenuAction::Run("FTPMODE auto".into())),
                ];
                self.menu("FTP-overdrachtsmodus", items);
            }
            Op::FtpAddToList => match self.remote_browser.as_mut() {
                Some(b) => {
                    let n = b.add_selection_to_list();
                    self.status = format!("{n} bestanden aan de downloadlijst toegevoegd ({} totaal)", b.download_list().len());
                }
                None => self.status = "Geen externe browser open".into(),
            },
            Op::FtpDownloadList => {
                let event = self.remote_browser.as_ref().and_then(|b| b.download_list_event());
                match event {
                    Some(event) => self.handle_remote_event(context, event),
                    None => self.status = "Downloadlijst is leeg".into(),
                }
            }
            // ---------- navigation ----------
            Op::Back => {
                self.panels[a].back();
            }
            Op::Forward => {
                self.panels[a].forward();
            }
            Op::History { thin } => {
                let items = self.panels[a].history(thin).into_iter().map(|p| (p.display().to_string(), MenuAction::Navigate(a, p))).collect();
                self.menu("Mapgeschiedenis", items);
            }
            Op::Hotlist => {
                let mut items: Vec<_> = self.favorites.iter().map(|p| (p.display().to_string(), MenuAction::Navigate(a, p.clone()))).collect();
                items.push(("➕ Huidige map toevoegen".into(), MenuAction::Run("HOTLISTADD".into())));
                self.menu("Favoriete mappen", items);
            }
            Op::Root => self.panels[a].go_root(),
            Op::Parent => self.panels[a].parent(),
            Op::GoToDir => {
                let cursor = self.panels[a].cursor_entry().cloned();
                if let Some(entry) = cursor {
                    if entry.directory {
                        self.panels[a].navigate(entry.path);
                    } else if crate::archive::supported(&entry.path) {
                        self.start(Job::Preview(entry.path), context.clone());
                    }
                }
            }
            Op::Open(special) => match (special, self.special(special)) {
                (_, Some(path)) => self.panels[a].navigate(path),
                (Special::Settings, None) => {
                    let _ = system::open_url("x-apple.systempreferences:");
                }
                (_, None) => {
                    let _ = system::open_url("x-apple.systempreferences:com.apple.Print-Scan-Settings.extension");
                }
            },
            Op::CdTree => {
                let dir = self.panels[a].directory.clone();
                self.tc.trees[a].reveal(&dir);
                self.tc.win = Some(Win::CdTree);
            }
            Op::TransferDir(side) => {
                let target = self.side(side);
                let dir = self.panels[a]
                    .cursor_entry()
                    .filter(|e| e.directory)
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| self.panels[a].directory.clone());
                self.panels[target].navigate(dir);
            }
            Op::EditPath => self.panels[a].focus_path = true,
            Op::GoTo(target) => match target {
                "next" => self.panels[a].select_step(true),
                "prev" => self.panels[a].select_step(false),
                other => self.panels[a].go_to(other),
            },
            Op::NextDrive(forward) => {
                let dir = self.panels[a].directory.clone();
                let drives = &self.tc.drives;
                if !drives.is_empty() {
                    let current = drives
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, p))| dir.starts_with(p))
                        .max_by_key(|(_, (_, p))| p.as_os_str().len())
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    let n = drives.len();
                    let next = if forward { (current + 1) % n } else { (current + n - 1) % n };
                    let path = drives[next].1.clone();
                    self.panels[a].navigate(path);
                }
            }
            Op::Drive(letter) => match self.drive_letter(letter) {
                Some(path) => self.panels[a].navigate(path),
                None => self.status = format!("Geen volume voor letter {letter}: (A = thuismap, C = /, D… = /Volumes)"),
            },
            Op::DriveByIndex => self.execute_side(a, SideOp::OpenDrives, context),
            // ---------- help & window ----------
            Op::HelpIndex => self.text_window("Help", format!("{}\n\n{}", include_str!("../README.md"), include_str!("../FEATURES.md"))),
            Op::Keyboard => self.text_window("Sneltoetsen", self.keyboard_help()),
            Op::Register => self.text_window("Registratie", "Vernier is MIT-gelicentieerd; er is geen registratie nodig. Licenties van gebruikte bibliotheken staan in Contents/Resources/licenses.".into()),
            Op::Homepage => {
                let _ = system::open(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")));
            }
            Op::CheckUpdates => self.text_window("Updates", format!("Vernier {} — er is geen updatekanaal; nieuwe versies bouw je met build-app.sh.", env!("CARGO_PKG_VERSION"))),
            Op::About => self.text_window("Over Vernier", format!("Vernier {}\nZelfstandige tweepaneels-bestandsbeheerder voor macOS, geïnspireerd op Total Commander 11.58.\nGeen Total Commander-code; onafhankelijke Rust-implementatie.", env!("CARGO_PKG_VERSION"))),
            Op::Exit => context.send_viewport_cmd(egui::ViewportCommand::Close),
            Op::Minimize => context.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Op::Maximize => context.send_viewport_cmd(egui::ViewportCommand::Maximized(true)),
            Op::RestoreWindow => {
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                context.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            }
            // ---------- command line ----------
            Op::ClearCmd => self.tc.cmdline.clear(),
            Op::PrevCmd | Op::NextCmd => {
                let history = &self.tc.config.cmd_history;
                if !history.is_empty() {
                    let pos = match (self.tc.cmd_pos, op == Op::PrevCmd) {
                        (None, true) => 0,
                        (None, false) => return,
                        (Some(p), true) => (p + 1).min(history.len() - 1),
                        (Some(0), false) => {
                            self.tc.cmd_pos = None;
                            self.tc.cmdline.clear();
                            return;
                        }
                        (Some(p), false) => p - 1,
                    };
                    self.tc.cmd_pos = Some(pos);
                    self.tc.cmdline = history[pos].clone();
                    self.tc.focus_cmdline = true;
                }
            }
            Op::AddToCmd { path, name } => {
                let directory = self.panels[a].directory.clone();
                let cursor = self.panels[a].cursor_path();
                let text = match (path, name, cursor) {
                    (true, false, _) => format!("{}/", directory.display()),
                    (false, true, Some(c)) => c.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    (true, true, Some(c)) => c.display().to_string(),
                    _ => String::new(),
                };
                if !text.is_empty() {
                    if !self.tc.cmdline.is_empty() && !self.tc.cmdline.ends_with(' ') {
                        self.tc.cmdline.push(' ');
                    }
                    self.tc.cmdline.push_str(&if text.contains(' ') { system::quote(&text) } else { text });
                    self.tc.config.command_line = true;
                    self.tc.focus_cmdline = true;
                }
            }
            Op::CmdHistory => {
                let items = self.tc.config.cmd_history.iter().map(|c| (c.clone(), MenuAction::SetCmd(c.clone()))).collect();
                self.menu("Opdrachtgeschiedenis", items);
            }
            // ---------- tools ----------
            Op::MultiRename => self.open_toolbox("rename"),
            Op::SysInfo => self.sys(SysJob::SysInfo, context),
            Op::TransferManager => self.tasks_open = true,
            Op::Search { cursor_dir } => {
                if cursor_dir && let Some(dir) = self.panels[a].cursor_entry().filter(|e| e.directory).map(|e| e.path.clone()) {
                    self.panels[a].navigate(dir);
                }
                self.open_toolbox("search");
            }
            Op::SearchStandalone => {
                self.open_toolbox("search");
                self.status = "Zoekvenster geopend; het is niet-modaal en blijft naast de panelen bruikbaar".into();
            }
            Op::FileSync => self.open_toolbox("sync"),
            Op::Associate => {
                if let Some(path) = self.panels[a].cursor_path()
                    && let Err(e) = system::finder_info(&path)
                {
                    self.status = e.to_string();
                } else {
                    self.status = "Wijzig ‘Open met’ in het Finder-infovenster en kies ‘Wijzig alles…’".into();
                }
            }
            Op::InternalAssociate => self.tc.settings = Some(Page::Associations),
            Op::CompareFiles { internal } => self.compare_files(internal, context),
            Op::CommandBrowser => self.tc.browser = Some(String::new()),
            Op::SeparateQuickView => self.tc.quick_window = !self.tc.quick_window,
            Op::UpdateQuickView => self.tc.quick = None,
            // ---------- view ----------
            Op::Toggle(flag) => self.toggle(flag),
            Op::ShowHint => {
                if let Some(entry) = self.panels[a].cursor_entry().cloned() {
                    self.status = format!(
                        "{} · {} · {} · {}",
                        entry.path.display(),
                        self.panels[a].size_of(&entry).map(panel::human_size).unwrap_or_else(|| "<MAP>".into()),
                        entry.modified.map(panel::format_time).unwrap_or_default(),
                        panel::mode_string(&entry)
                    );
                }
            }
            Op::QuickSearch(filter) => {
                let panel = &mut self.panels[a];
                panel.quick = Some(String::new());
                panel.quick_filter = filter.unwrap_or(self.tc.config.quick_filter);
            }
            Op::RereadSource => {
                self.panels[a].reload_keep();
                for tree in &mut self.tc.trees {
                    tree.refresh();
                }
            }
            Op::ShowOnlySelected => {
                let panel = &mut self.panels[a];
                panel.only_selected = !panel.only_selected;
            }
            Op::SwitchHidden { dot, system } => {
                let (h, s) = self.panels[a].hidden();
                let value = !(if dot { h } else { s });
                for p in &mut self.panels {
                    p.set_hidden(dot.then_some(value), system.then_some(value));
                }
                self.status = format!("Verborgen bestanden {}", if value { "zichtbaar" } else { "verborgen" });
            }
            Op::SwitchDirSort => {
                for p in &mut self.panels {
                    p.dir_sort_by_name = !p.dir_sort_by_name;
                }
            }
            Op::Separator(percent) => {
                self.tc.config.split = if percent == 100 {
                    if a == 0 { 1.0 } else { 0.0 }
                } else {
                    0.5
                };
                self.config_changed();
            }
            Op::SeparateTree(value) => {
                let c = &mut self.tc.config;
                c.separate_tree = value.unwrap_or((c.separate_tree + 1) % 3);
                self.config_changed();
            }
            Op::ToggleSeparateTree(n) => {
                let c = &mut self.tc.config;
                c.separate_tree = if c.separate_tree == n { 0 } else { n };
                self.config_changed();
            }
            Op::ArchiveEncoding => self.tc.win = Some(Win::Encoding),
            Op::DarkMode(value) => {
                self.tc.config.dark = value.unwrap_or(!self.tc.config.dark);
                self.config_changed();
            }
            Op::Zoom(bigger) => {
                let c = &mut self.tc.config;
                c.zoom = (c.zoom + if bigger { 0.1 } else { -0.1 }).clamp(0.5, 3.0);
                c.thumb_size = (c.thumb_size * if bigger { 1.2 } else { 1.0 / 1.2 }).clamp(24.0, 256.0);
                self.config_changed();
            }
            Op::UserMenu(n) => match self.tc.config.user_menu.get(n.saturating_sub(1)).cloned() {
                Some(button) => self.run_button(&button, context),
                None => self.status = format!("Startmenu-item {n} bestaat niet (Configuratie → Startmenu)"),
            },
            // ---------- tabs ----------
            Op::NewTab { background, other } => {
                let side = if other { 1 - a } else { a };
                let dir = self.panels[a].directory.clone();
                self.panels[side].new_tab(dir, background);
            }
            Op::OpenDirInTab { other } => {
                let side = if other { 1 - a } else { a };
                if let Some(dir) = self.panels[a].cursor_entry().filter(|e| e.directory).map(|e| e.path.clone()) {
                    self.panels[side].new_tab(dir, false);
                }
            }
            Op::CycleTab(forward) => self.panels[a].cycle_tab(forward),
            Op::MoveTab(right) => self.panels[a].move_tab(right),
            Op::CloseTab => self.panels[a].close_tab(),
            Op::CloseAllTabs => self.panels[a].close_all_tabs(),
            Op::CloseDuplicateTabs => {
                let n = self.panels[a].close_duplicate_tabs();
                self.status = format!("{n} dubbele tabs gesloten");
            }
            Op::TabMenu => self.execute_side(a, SideOp::TabsList, context),
            Op::RenameTab => {
                let current = self.panels[a].tabs()[self.panels[a].tab_index()].name.clone().unwrap_or_default();
                self.input("Tab hernoemen", "Naam (leeg = mapnaam):", current, Input::RenameTab(a));
            }
            Op::ToggleLock(lock) => self.panels[a].toggle_lock(lock),
            Op::SetLock { lock, all } => self.panels[a].set_lock(lock, all),
            Op::ExchangeTabs => self.execute(Op::Exchange, context),
            Op::GoToLockedDir => self.panels[a].go_locked_dir(),
        }
    }

    /// The expanded view/edit command of the first association matching the cursor file.
    fn assoc_line(&self, field: impl Fn(&crate::config::Association) -> &String) -> Option<String> {
        let panel = &self.panels[self.active];
        let file = panel.selected_file()?;
        let name = file.file_name()?.to_string_lossy().into_owned();
        let assoc = self.tc.config.associations.iter().find(|x| !field(x).trim().is_empty() && Mask::new(&x.mask).is_ok_and(|m| m.matches(&name, false)))?;
        Some(expand(field(assoc), Some(&file), &panel.directory, None))
    }

    /// Commands that never touch the local panels and stay usable with a browser or dialog open.
    fn always_allowed(op: Op) -> bool {
        matches!(
            op,
            Op::Config(_)
                | Op::SaveSettings
                | Op::HelpIndex
                | Op::Keyboard
                | Op::Register
                | Op::Homepage
                | Op::CheckUpdates
                | Op::About
                | Op::Exit
                | Op::Minimize
                | Op::Maximize
                | Op::RestoreWindow
                | Op::CommandBrowser
                | Op::Toggle(_)
                | Op::DarkMode(_)
                | Op::Zoom(_)
                | Op::Separator(_)
                | Op::TransferManager
                | Op::InternalAssociate
                | Op::SeparateQuickView
                | Op::ClearCmd
                | Op::PrevCmd
                | Op::NextCmd
                | Op::CmdHistory
                | Op::FtpHidden
                | Op::FtpAbort
                | Op::FtpDisconnect
                | Op::FtpResume
                | Op::FtpMode
                | Op::FtpAddToList
                | Op::FtpDownloadList
                | Op::ArchiveEncoding
        )
    }

    fn open_toolbox(&mut self, page: &str) {
        if !self.need_local() {
            return;
        }
        let mut toolbox = crate::toolbox::Toolbox::at(page);
        toolbox.connections = self.connections.clone();
        self.toolbox = Some(toolbox);
    }

    fn compare_files(&mut self, internal: bool, context: &egui::Context) {
        let a = self.active;
        let mut files: Vec<PathBuf> = self.panels[a].selected_paths().into_iter().filter(|p| p.is_file()).collect();
        if files.len() < 2 {
            files.truncate(1);
            if let Some(other) = self.panels[1 - a].selected_file() {
                files.push(other);
            }
        }
        if files.len() != 2 {
            self.status = "Selecteer twee bestanden (of één per paneel) om te vergelijken".into();
            return;
        }
        if !internal && self.tc.config.use_ext_diff {
            let line = expand(&self.tc.config.ext_diff.clone(), Some(&files[0]), &self.panels[a].directory.clone(), Some(&files[1]));
            self.run_line(&line, context);
            return;
        }
        let text_ext: Vec<String> = self.tc.config.text_ext.split_whitespace().map(str::to_lowercase).collect();
        let is_text = files.iter().all(|f| f.extension().is_some_and(|e| text_ext.contains(&e.to_string_lossy().to_lowercase())));
        if is_text {
            self.start(Job::Work(Work::TextCompare(files[0].clone(), files[1].clone())), context.clone());
        } else {
            self.sys(SysJob::CompareBinary(files[0].clone(), files[1].clone()), context);
        }
    }

    /// cm_CompareDirs: mark files that are missing or newer in the other panel (both panels).
    pub fn compare_dirs(&mut self, subdirs: bool) {
        use std::collections::HashMap;
        let index = |panel: &crate::panel::Panel| -> HashMap<String, (bool, Option<std::time::SystemTime>, u64)> {
            panel.entries().iter().map(|e| (e.name.to_lowercase(), (e.directory, e.modified, e.size))).collect()
        };
        let left = index(&self.panels[0]);
        let right = index(&self.panels[1]);
        for (side, other) in [(0usize, &right), (1usize, &left)] {
            self.panels[side].clear_marks();
            self.panels[side].mark_where(true, |e| match other.get(&e.name.to_lowercase()) {
                None => !e.directory || subdirs,
                Some((dir, modified, size)) => {
                    !e.directory && !dir && (e.modified > *modified || (e.modified == *modified && e.size != *size))
                }
            });
        }
        self.status = format!(
            "Mappen vergeleken: links {} en rechts {} items gemarkeerd (nieuwer of ontbrekend aan de andere kant)",
            self.panels[0].marked_count(),
            self.panels[1].marked_count()
        );
    }

    pub fn context_items(&self) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = [
            ("Bekijken (F3)", "cm_List"),
            ("Bewerken (F4)", "cm_Edit"),
            ("Openen met standaardapp", "OPENDEFAULT"),
            ("Toon in Finder", "REVEALCURSOR"),
            ("Kopiëren (F5)", "cm_Copy"),
            ("Verplaatsen (F6)", "cm_RenMov"),
            ("Hernoemen (⇧F6)", "cm_RenameOnly"),
            ("Naar prullenmand (F8)", "cm_Delete"),
            ("Knippen", "cm_CutToClipboard"),
            ("Kopiëren naar klembord", "cm_CopyToClipboard"),
            ("Plakken", "cm_PasteFromClipboard"),
            ("Inpakken…", "cm_PackFiles"),
            ("Uitpakken…", "cm_UnpackFiles"),
            ("Attributen…", "cm_SetAttrib"),
            ("Commentaar…", "cm_EditComment"),
            ("Snelkoppeling maken", "cm_CreateShortcut"),
            ("Delen…", "cm_ModernShare"),
            ("Eigenschappen", "cm_Properties"),
            ("Finder-info", "cm_Associate"),
        ]
        .iter()
        .map(|(l, c)| (l.to_string(), c.to_string()))
        .collect();
        if let Some(path) = self.panels[self.active].cursor_path() {
            for assoc in &self.tc.config.associations {
                if let Ok(mask) = Mask::new(&assoc.mask)
                    && mask.matches(&path.file_name().unwrap_or_default().to_string_lossy(), path.is_dir())
                    && !assoc.open.is_empty()
                {
                    items.insert(2, (format!("Openen: {}", assoc.open), format!("ASSOC {}", assoc.open)));
                }
            }
        }
        items
    }

    fn keyboard_help(&self) -> String {
        let mut text = String::from("Ingebouwde toetsen (F-toetsen kunnen Fn vereisen):\nF3 bekijken · F4 bewerken · ⇧F4 nieuw · F5 kopiëren · F6 verplaatsen · ⇧F6 hernoemen · F7 map · F8 prullenmand · Tab paneel · Spatie markeren · ⌘A alles · ⌘R vernieuwen\nLetters typen = snel zoeken · + selecteer groep · - deselecteer · * omkeren · / selectie herstellen\n\nTotal Commander-toetsen:\n");
        for (key, command) in commands::DEFAULT_KEYS {
            let help = commands::catalog().into_iter().find(|(n, _, _)| n.eq_ignore_ascii_case(command)).map(|(_, _, h)| h).unwrap_or("");
            text.push_str(&format!("{key:<20} {command:<32} {help}\n"));
        }
        if !self.tc.config.hotkeys.is_empty() {
            text.push_str("\nEigen toetsen:\n");
            for hk in &self.tc.config.hotkeys {
                text.push_str(&format!("{:<20} {}\n", hk.key, hk.command));
            }
        }
        text
    }

    pub fn handle_remote_event(&mut self, context: &egui::Context, event: crate::remote_browser::Event) {
        self.handle_browser_events(context, Some((true, Some(event))), None);
    }

    /// Internal parameter commands used by menus and the command line.
    fn run_internal(&mut self, word: &str, arg: &str, context: &egui::Context) -> bool {
        let a = self.active;
        match word {
            "NEWFILE" if self.editor.is_some() || !self.need_local() => {
                if self.editor.is_some() {
                    self.status = "Sluit eerst de open editor".into();
                }
            }
            "EXITNOW" => {
                self.tc.exit_ok = true;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            "NEWFILE" => {
                let path = self.panels[a].directory.join(arg);
                self.editor = Some(crate::editor::Editor::new(crate::editor::Document::new(path)));
            }
            "UNMOUNT" => self.mutate(SysJob::Unmount(PathBuf::from(arg))),
            "EJECT" => self.mutate(SysJob::Eject(PathBuf::from(arg))),
            "VOLUMEINFO" => self.sys(SysJob::VolumeInfo(PathBuf::from(arg)), context),
            "REVEAL" => {
                let _ = system::reveal(Path::new(arg));
            }
            "REVEALCURSOR" => {
                if let Some(path) = self.panels[a].cursor_path() {
                    let _ = system::reveal(&path);
                }
            }
            "OPENDEFAULT" => {
                if let Some(path) = self.panels[a].cursor_path() {
                    let _ = system::open(&path);
                }
            }
            "ASSOC" => {
                let cursor = self.panels[a].cursor_path();
                let line = expand(arg, cursor.as_deref(), &self.panels[a].directory.clone(), None);
                self.run_line(&line, context);
            }
            "TABSAVEDIALOG" => {
                let file = self.panels[a].directory.join("tabs.tab").display().to_string();
                self.input("Tabs opslaan", "Bestand (.tab, Total Commander-formaat):", file, Input::SaveTabs);
            }
            "TABOPENDIALOG" => {
                let file = self.panels[a].directory.join("tabs.tab").display().to_string();
                self.input("Tabs laden", "Bestand (.tab):", file, Input::OpenTabs);
            }
            "LISTDIALOG" => {
                let file = self.panels[a].directory.join("lijst.txt").display().to_string();
                self.input("Lijst als paneel laden", "Bestand met één absoluut pad per regel:", file, Input::LoadList(a));
            }
            "SAVESEARCH" | "SAVERENAME" if self.toolbox.is_none() => self.status = "Open eerst de zoek-/hernoemfunctie (Alt+F7 / Ctrl+M)".into(),
            "SAVESEARCH" => self.input("Zoekopdracht opslaan", "Naam (LOADSEARCH naam):", String::new(), Input::SaveSearchName),
            "SAVERENAME" => self.input("Hernoeming opslaan", "Naam (MULTIRENAME naam):", String::new(), Input::SaveRenameName),
            "SAVESYNC" => self.input("Synchronisatie opslaan", "Naam voor huidige linker/rechter map (SYNCOPEN naam):", String::new(), Input::SaveSyncName),
            "HOTLISTADD" => {
                let dir = self.panels[a].directory.clone();
                if !self.favorites.contains(&dir) {
                    self.favorites.push(dir);
                }
            }
            "FTPMODE" => {
                let mode = match arg {
                    "ascii" => crate::tools::TransferMode::Ascii,
                    "auto" => crate::tools::TransferMode::Auto,
                    _ => crate::tools::TransferMode::Binary,
                };
                match self.remote_browser.as_mut() {
                    Some(b) => {
                        b.set_transfer_mode(mode, &self.tc.config.ftp_ascii_ext);
                        self.status = format!("FTP-modus: {arg}");
                    }
                    None => self.status = "Geen externe browser open".into(),
                }
            }
            _ => return false,
        }
        true
    }

    pub fn run_param(&mut self, param: Param, context: &egui::Context) {
        match param {
            Param::Cd(path) => {
                let (flags, path) = if let Some(rest) = path.strip_prefix("/L ") {
                    (Some(0), rest.to_string())
                } else if let Some(rest) = path.strip_prefix("/R ") {
                    (Some(1), rest.to_string())
                } else {
                    (None, path)
                };
                let side = flags.unwrap_or(self.active);
                let path = self.resolve_path(&path);
                self.panels[side].navigate(path);
            }
            Param::OpenTabs { file, append, side } => {
                let side = side.map(|s| self.side(s)).unwrap_or(self.active);
                let path = self.resolve_path(&file);
                self.sys(SysJob::ReadText(path, Purpose::OpenTabs { side, append }), context);
            }
            Param::FtpOpen(name) => {
                let mut toolbox = crate::toolbox::Toolbox::at("network");
                toolbox.connections = self.connections.clone();
                if toolbox.select_profile(&name) {
                    match toolbox.browse_work(&self.panels[1 - self.active].directory.clone()) {
                        Ok(work) => self.request_tool(work, false, context),
                        Err(e) => self.status = e.to_string(),
                    }
                } else {
                    self.status = format!("Geen verbindingsprofiel ‘{name}’");
                }
            }
            Param::SyncOpen(name) => match self.tc.config.syncs.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).cloned() {
                Some(sync) => {
                    self.panels[0].navigate(sync.left);
                    self.panels[1].navigate(sync.right);
                    self.open_toolbox("sync");
                }
                None => self.status = format!("Geen opgeslagen synchronisatie ‘{name}’"),
            },
            Param::LoadSearch(name) => match self.tc.config.searches.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).cloned() {
                Some(search) => {
                    if !search.root.as_os_str().is_empty() {
                        self.panels[self.active].navigate(search.root.clone());
                    }
                    self.open_toolbox("search");
                    if let Some(t) = &mut self.toolbox {
                        t.preset_search(&search);
                    }
                }
                None => self.status = format!("Geen opgeslagen zoekopdracht ‘{name}’"),
            },
            Param::OpenBar { file, which, menu } => {
                let path = self.resolve_path(&file);
                self.sys(SysJob::ReadText(path, Purpose::OpenBar { which, menu }), context);
            }
            Param::MultiRename(name) => match self.tc.config.renames.iter().find(|r| r.name.eq_ignore_ascii_case(&name)).cloned() {
                Some(rename) => {
                    self.open_toolbox("rename");
                    if let Some(t) = &mut self.toolbox {
                        t.preset_rename(&rename);
                    }
                }
                None => self.status = format!("Geen opgeslagen hernoemactie ‘{name}’"),
            },
            Param::OpenCustomView { name, side } => {
                let index = self.side(side);
                match self.tc.config.column_sets.iter().position(|s| s.name.eq_ignore_ascii_case(&name)) {
                    Some(i) => {
                        self.panels[index].columns = i;
                        self.panels[index].view = View::Full;
                    }
                    None => self.status = format!("Geen kolomweergave ‘{name}’"),
                }
            }
            Param::SelectFiles { masks, side, unselect } => {
                let index = self.side(side);
                self.select_with_mask(index, !unselect, What::Both, &masks);
            }
            Param::Wait(ms) => {
                self.tc.wait_until = Some(Instant::now() + std::time::Duration::from_millis(ms.min(60_000)));
            }
            Param::SaveTabs { file, which } => {
                let path = self.resolve_path(&file);
                let text = self.tabs_file(which);
                self.mutate(SysJob::WriteFile(path, text.into_bytes()));
            }
            Param::Language(file) => {
                self.tc.config.language_en = !file.to_lowercase().contains("ned") && !file.to_lowercase().contains("nl");
                self.config_changed();
                self.status = format!("Menutaal: {}", if self.tc.config.language_en { "Engels (TC-omschrijvingen)" } else { "Nederlands" });
            }
            Param::SaveSelection { file, utf16, details, header } => {
                let path = self.resolve_path(&file);
                let text = if details { self.details(self.active, header, Names::Full) } else { self.names(self.active, Names::Full).join("\n") + "\n" };
                self.mutate(SysJob::WriteFile(path, Self::encode_text(&text, utf16)));
            }
            Param::LoadSelection(file) => {
                let path = self.resolve_path(&file);
                self.sys(SysJob::ReadText(path, Purpose::LoadSelection(self.active)), context);
            }
            Param::LoadList(file) => {
                let path = self.resolve_path(&file);
                let title = path.display().to_string();
                self.sys(SysJob::ReadText(path, Purpose::LoadList(self.active, title)), context);
            }
            Param::ZipFromList { archive, list, moving } => {
                let archive = self.resolve_path(&archive);
                let list = self.resolve_path(&list);
                match std::fs::read_to_string(&list) {
                    Ok(text) => {
                        let sources: Vec<PathBuf> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| self.resolve_path(l)).collect();
                        let work = Work::ZipCreate(sources.clone(), archive, None);
                        if moving {
                            self.mutate(SysJob::PackMove(Box::new(work), sources));
                        } else {
                            self.confirm(work);
                        }
                    }
                    Err(e) => self.status = format!("Lijst niet leesbaar: {e}"),
                }
            }
            Param::Attributes(params) => match crate::attributes::parse_tc(&params) {
                Ok(change) => {
                    let paths = self.panels[self.active].selected_paths();
                    if paths.is_empty() {
                        self.status = "Selecteer eerst items".into();
                    } else {
                        self.mutate(SysJob::Attributes(paths, change));
                    }
                }
                Err(e) => self.status = e.to_string(),
            },
        }
    }

    fn tabs_file(&self, which: &str) -> String {
        let section = |panel: &crate::panel::Panel, name: &str| {
            let mut text = format!("[{name}]\n");
            for (i, tab) in panel.tabs().iter().enumerate() {
                text.push_str(&format!("{i}_path={}\n", tab.path.display()));
                if let Some(caption) = &tab.name {
                    text.push_str(&format!("{i}_caption={caption}\n"));
                }
                text.push_str(&format!("{i}_options={}\n", match tab.lock { Lock::None => 0, Lock::Locked => 1, Lock::Resets => 2 }));
            }
            text.push_str(&format!("activetab={}\n", panel.tab_index()));
            text
        };
        let (first, second) = match which {
            "left" => (0, None),
            "right" => (1, None),
            "both-left" => (0, Some(1)),
            "both-right" => (1, Some(0)),
            "both-active" => (self.active, Some(1 - self.active)),
            _ => (self.active, None),
        };
        let mut text = section(&self.panels[first], "activetabs");
        if let Some(second) = second {
            text.push_str(&section(&self.panels[second], "inactivetabs"));
        }
        text
    }

    /// Parse a TC `.tab` file into tabs (`activetabs` section first).
    pub fn parse_tabs(text: &str) -> Vec<(Vec<panel::Tab>, usize)> {
        let mut sections: Vec<(Vec<panel::Tab>, usize)> = vec![];
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                sections.push((vec![], 0));
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            if sections.is_empty() {
                sections.push((vec![], 0));
            }
            let section = sections.last_mut().unwrap();
            if key.eq_ignore_ascii_case("activetab") {
                section.1 = value.parse().unwrap_or(0);
                continue;
            }
            let Some((index, field)) = key.split_once('_') else { continue };
            let Ok(index) = index.parse::<usize>() else { continue };
            if index >= 32 {
                continue;
            }
            while section.0.len() <= index {
                section.0.push(panel::Tab { path: PathBuf::from("/"), name: None, lock: Lock::None, base: PathBuf::from("/") });
            }
            let tab = &mut section.0[index];
            match field {
                "path" => {
                    tab.path = PathBuf::from(value.replace('\\', "/"));
                    tab.base = tab.path.clone();
                }
                "caption" => tab.name = Some(value.into()),
                "options" => tab.lock = match value.chars().next() { Some('1') => Lock::Locked, Some('2') => Lock::Resets, _ => Lock::None },
                _ => {}
            }
        }
        sections.retain(|(tabs, _)| !tabs.is_empty());
        sections
    }

    pub fn handle_sys(&mut self, result: SysResult, _context: &egui::Context) {
        match result {
            SysResult::Message(text) => {
                self.status = text;
                for p in &mut self.panels {
                    p.reload_keep();
                }
            }
            SysResult::Report(text) => {
                self.report = Some(crate::work::Output { text, paths: vec![], follow_up: None, editor: None });
                for p in &mut self.panels {
                    p.reload_keep();
                }
            }
            SysResult::Paths(Purpose::Paste { destination, .. }, paths) => {
                if paths.is_empty() {
                    self.status = "Geen bestanden op het klembord".into();
                    return;
                }
                let moving = self.tc.cut.as_ref().is_some_and(|cut| sorted_unique(cut.clone()) == sorted_unique(paths.clone()));
                self.tc.cut = None;
                self.dialog = Some(crate::Dialog::Transfer { sources: paths, destination, moving, conflict: crate::operations::Conflict::Stop });
            }
            SysResult::Paths(_, paths) => self.status = format!("{} paden", paths.len()),
            SysResult::Text(purpose, text) => match purpose {
                Purpose::LoadSelection(side) => {
                    let names: Vec<String> = text.lines().map(String::from).collect();
                    let n = self.panels[side].mark_names(&names);
                    self.status = format!("{n} items geselecteerd uit lijst");
                }
                Purpose::LoadList(side, title) => {
                    let paths: Vec<PathBuf> = text.lines().map(str::trim).filter(|l| l.starts_with('/')).map(PathBuf::from).collect();
                    self.panels[side].show_list(title, paths);
                }
                Purpose::OpenTabs { side, append } => {
                    let sections = Self::parse_tabs(&text);
                    match sections.into_iter().next() {
                        Some((tabs, index)) => self.panels[side].set_tabs(tabs, index, append),
                        None => self.status = "Geen tabs in bestand".into(),
                    }
                }
                Purpose::OpenBar { which, menu } => {
                    let buttons = crate::config::parse_bar(&text);
                    if menu {
                        let items = buttons.iter().map(|b| (b.label.clone(), MenuAction::Run(b.command.clone()))).collect();
                        self.menu("Knoppenbalk", items);
                    } else if which == 2 {
                        self.tc.config.buttons2 = buttons;
                        self.tc.config.button_bar2 = true;
                    } else {
                        self.tc.config.buttons = buttons;
                        self.tc.config.button_bar = true;
                    }
                    self.config_changed();
                }
                Purpose::PrintPreview(title) => self.tc.win = Some(Win::Text { title, text, print: true }),
                Purpose::Info(title) => self.tc.win = Some(Win::Text { title, text, print: false }),
                Purpose::Paste { .. } => {}
            },
        }
    }

    pub fn menu_action(&mut self, action: MenuAction, context: &egui::Context) {
        match action {
            MenuAction::Run(line) => {
                let (word, arg) = line.split_once(' ').unwrap_or((&line, ""));
                // cm_* and parameter commands are gated in run_line/run_command; internal words here.
                let internal = !word.to_ascii_lowercase().starts_with("cm_") && commands::parse_param(&line).is_none();
                if internal && !matches!(word, "FTPMODE" | "EXITNOW") && !self.need_local() {
                    return;
                }
                if !self.run_internal(word, arg.trim(), context) {
                    self.run_line(&line, context);
                }
            }
            MenuAction::SetCmd(text) => {
                self.tc.cmdline = text;
                self.tc.focus_cmdline = true;
            }
            MenuAction::Navigate(side, path) => {
                if self.need_local() {
                    self.panels[side].navigate(path);
                }
            }
        }
    }

    /// Execute the action of a confirmed input window.
    pub fn finish_input(&mut self, action: Input, value: String, context: &egui::Context) {
        match action {
            Input::RenameTab(side) => self.panels[side].rename_tab(value),
            Input::Comment(path) => self.mutate(SysJob::Comment(path, value)),
            Input::UserMask(side) => {
                if let Err(e) = Mask::new(&value) {
                    self.status = e.to_string();
                } else {
                    self.panels[side].user_mask = value.clone();
                    self.panels[side].type_filter = TypeFilter::Mask(value);
                }
            }
            Input::SaveSelection { side, utf16, details, header } => {
                let text = if details { self.details(side, header, Names::Full) } else { self.names(side, Names::Full).join("\n") + "\n" };
                self.mutate(SysJob::WriteFile(self.resolve_path(&value), Self::encode_text(&text, utf16)));
            }
            Input::LoadSelection(side) => {
                let path = self.resolve_path(&value);
                self.sys(SysJob::ReadText(path, Purpose::LoadSelection(side)), context);
            }
            Input::Symlink(source, target) => {
                let dir = target.parent().map(Path::to_path_buf).unwrap_or_default();
                if let Some(stem) = value.strip_suffix(".alias") {
                    let _ = stem;
                    self.mutate(SysJob::Alias(source, dir));
                } else {
                    match crate::files::rename_target(&dir.join("placeholder"), &value) {
                        Ok(link) => self.mutate(SysJob::Symlink(source, link)),
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            Input::RenameVolume(path) => self.mutate(SysJob::RenameVolume(path, value)),
            Input::NetConnect => match system::open_url(value.trim()) {
                Ok(()) => self.status = "Finder koppelt het volume; het verschijnt daarna in de volumelijst".into(),
                Err(e) => self.status = e.to_string(),
            },
            Input::AdminServer => {
                let server = value.trim().trim_start_matches("smb://");
                let _ = system::open_url(&format!("smb://{server}/"));
            }
            Input::Combine(first) => {
                let dir = self.panels[1 - self.active].directory.clone();
                let destination = if value.trim().is_empty() { dir } else { dir.join(value.trim()) };
                self.mutate(SysJob::Combine(first, destination));
            }
            Input::SaveTabs => {
                let path = self.resolve_path(&value);
                let text = self.tabs_file("both-active");
                self.mutate(SysJob::WriteFile(path, text.into_bytes()));
            }
            Input::OpenTabs => {
                let path = self.resolve_path(&value);
                self.sys(SysJob::ReadText(path, Purpose::OpenTabs { side: self.active, append: false }), context);
            }
            Input::SaveSearchName => {
                if let Some(t) = &self.toolbox {
                    let search = t.stored_search(&value, &self.panels[self.active].directory);
                    self.tc.config.searches.retain(|s| s.name != value);
                    self.tc.config.searches.push(search);
                }
            }
            Input::LoadList(side) => {
                let path = self.resolve_path(&value);
                let title = path.display().to_string();
                self.sys(SysJob::ReadText(path, Purpose::LoadList(side, title)), context);
            }
            Input::SaveRenameName => {
                if let Some(t) = &self.toolbox {
                    let rename = t.stored_rename(&value);
                    self.tc.config.renames.retain(|r| r.name != value);
                    self.tc.config.renames.push(rename);
                    self.config_changed();
                }
            }
            Input::SaveSyncName => {
                let sync = crate::config::StoredSync { name: value.clone(), left: self.panels[0].directory.clone(), right: self.panels[1].directory.clone() };
                self.tc.config.syncs.retain(|s| s.name != value);
                self.tc.config.syncs.push(sync);
                self.config_changed();
            }
        }
    }

    /// Per-frame housekeeping: drives list, watcher, view-mode auto switch, look rebuild, sync dirs.
    pub fn tick(&mut self, context: &egui::Context) {
        let now = Instant::now();
        if self.tc.drives_at.is_none_or(|t| now.duration_since(t).as_secs() >= 5) {
            self.tc.drives = system::volumes();
            self.tc.drives_at = Some(now);
            self.config_changed();
        }
        if self.tc.config.watch && self.tc.watch_at.is_none_or(|t| now.duration_since(t).as_millis() >= 1500) {
            self.tc.watch_at = Some(now);
            for panel in &mut self.panels {
                if panel.changed_on_disk() {
                    panel.reload_keep();
                }
            }
        }
        if self.tc.config.watch {
            context.request_repaint_after(std::time::Duration::from_millis(1500));
        }
        // Synchronous directory changing.
        for side in 0..2 {
            if let Some(nav) = self.panels[side].nav.take()
                && self.tc.config.sync_change_dir
                && side == self.active
            {
                let other = &mut self.panels[1 - side];
                match nav {
                    panel::Nav::Child(name) => {
                        let target = other.directory.join(name);
                        if target.is_dir() {
                            other.navigate(target);
                        }
                    }
                    panel::Nav::Parent => other.parent(),
                }
            }
        }
        // Automatic view modes by path mask.
        if self.tc.config.auto_view_modes {
            for panel in &mut self.panels {
                let dir = panel.directory.to_string_lossy().into_owned();
                let hit = self.tc.config.view_modes.iter().position(|m| !m.auto_path.is_empty() && Mask::new(&m.auto_path).is_ok_and(|mask| mask.matches(&dir, true)));
                if hit.is_some() && panel.view_mode != hit {
                    panel.view_mode = hit;
                    self.tc.config_gen += 1;
                }
            }
        }
        if self.tc.applied_gen != self.tc.config_gen {
            self.tc.applied_gen = self.tc.config_gen;
            self.tc.config.sanitize();
            self.apply_look(context);
        }
        if self.tc.wait_until.is_some_and(|t| t <= now) {
            self.tc.wait_until = None;
        }
        // Multi-line buttons run one command per frame; CM_WAIT and running jobs pause the sequence.
        if self.tc.wait_until.is_none() && self.pending.is_none() && self.tc.win.is_none() && self.dialog.is_none()
            && let Some(line) = self.tc.script.pop_front()
        {
            self.run_line(&line, context);
        }
        if !self.tc.script.is_empty() {
            context.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let c = &mut self.tc.config;
        if c.save_window {
            if !self.tc.window_applied {
                self.tc.window_applied = true;
                if let Some([x, y, w, h]) = c.window {
                    context.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                    context.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                }
            } else if let Some((outer, inner)) = context.input(|i| i.viewport().outer_rect.zip(i.viewport().inner_rect)) {
                c.window = Some([outer.min.x, outer.min.y, inner.width(), inner.height()]);
            }
        }
        self.poll_quick(context);
    }

    fn apply_look(&mut self, context: &egui::Context) {
        let c = &self.tc.config;
        let mut visuals = if c.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        if c.flat_interface {
            visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
            visuals.widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
        }
        context.set_visuals(visuals);
        context.set_zoom_factor(c.zoom);
        crate::encoding::set_zip_names(c.zip_names);
        let colors: Vec<_> = c
            .colors
            .iter()
            .filter_map(|r| Mask::new(&r.mask).ok().map(|m| (m, egui::Color32::from_rgb(r.color[0], r.color[1], r.color[2]))))
            .collect();
        let ignore = if c.ignore_on { Mask::new(&c.ignore.join(";")).ok() } else { None };
        let mut hotkeys = Vec::new();
        for (key, command) in c.hotkeys.iter().map(|h| (h.key.as_str(), h.command.as_str())).chain(commands::DEFAULT_KEYS.iter().copied()) {
            if let Some((m, k)) = commands::parse_key(key)
                && !hotkeys.iter().any(|(hm, hk, _): &(egui::Modifiers, egui::Key, String)| *hm == m && *hk == k)
            {
                hotkeys.push((m, k, command.to_string()));
            }
        }
        // egui ignores unrequested Shift/Alt when matching, so try the most specific chords first.
        hotkeys.sort_by_key(|(m, _, _)| std::cmp::Reverse(m.shift as u8 + m.alt as u8 + m.ctrl as u8 + m.command as u8));
        self.tc.hotkeys = hotkeys;
        let context_items = self.context_items();
        for (side, panel) in self.panels.iter_mut().enumerate() {
            let mode = panel.view_mode.and_then(|i| c.view_modes.get(i));
            if let Some(mode) = mode
                && mode.columns != usize::MAX
            {
                panel.columns = mode.columns.min(c.column_sets.len().saturating_sub(1));
            }
            panel.configure(panel::Look {
                column_sets: c.column_sets.clone(),
                colors: colors.clone(),
                colors_on: mode.map_or(c.colors_on, |m| m.colors && c.colors_on),
                ignore: ignore.clone(),
                icons: mode.map_or(c.icons, |m| m.icons && c.icons),
                overlay: c.overlay_icons,
                tooltips: c.tooltips,
                dir_tabs: c.dir_tabs,
                cur_dir: c.cur_dir,
                breadcrumbs: c.breadcrumbs,
                tab_header: c.tab_header,
                drive_combo: c.drive_combo,
                drive_buttons: c.drive_buttons && (c.two_drive_bars || side == 0),
                hist_hot_buttons: c.hist_hot_buttons,
                status_bar: c.status_bar,
                thumb_size: c.thumb_size,
                quick_contains: c.quick_search_contains,
                history_limit: c.history_limit,
                drives: self.tc.drives.clone(),
                favorites: self.favorites.clone(),
                context: context_items.clone(),
                flat: c.flat_buttons,
            });
        }
    }

    /// Load the quick-view content for the source panel's cursor file in the background.
    fn poll_quick(&mut self, context: &egui::Context) {
        let wanted = (0..2).find(|&i| self.panels[i].view == View::QuickView).map(|i| 1 - i).or(self.tc.quick_window.then_some(self.active));
        let Some(source) = wanted else { return };
        if let Some(rx) = &self.tc.quick_rx
            && let Ok((path, result)) = rx.try_recv()
        {
            self.tc.quick_loading = None;
            self.tc.quick = Some((
                path.clone(),
                match result {
                    Ok(crate::tools::View::Text(text)) => Quick::Text(text),
                    Ok(crate::tools::View::Image { size, rgba }) => Quick::Image(context.load_texture(
                        "quickview",
                        egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                        egui::TextureOptions::LINEAR,
                    )),
                    Err(e) => Quick::Message(e),
                },
            ));
        }
        let cursor = self.panels[source].cursor_path();
        let Some(path) = cursor else {
            return;
        };
        let current = self.tc.quick.as_ref().map(|(p, _)| p);
        if current == Some(&path) || self.tc.quick_loading.as_ref() == Some(&path) {
            return;
        }
        if path.is_dir() {
            let listing: Vec<String> = crate::tree::subdirectories(&path, true)
                .iter()
                .map(|p| format!("📁 {}", p.file_name().unwrap_or_default().to_string_lossy()))
                .take(500)
                .collect();
            self.tc.quick = Some((path, Quick::Text(listing.join("\n"))));
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.tc.quick_rx = Some(rx);
        self.tc.quick_loading = Some(path.clone());
        let ctx = context.clone();
        std::thread::spawn(move || {
            let result = crate::tools::view(&path).map_err(|e| e.to_string());
            let _ = tx.send((path, result));
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_files_roundtrip_and_templates_quote_paths() {
        let text = "[activetabs]\n0_path=/tmp/\n0_caption=Tijdelijk\n0_options=1\n1_path=/usr\nactivetab=1\n[inactivetabs]\n0_path=/\nactivetab=0\n";
        let sections = App::parse_tabs(text);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0.len(), 2);
        assert_eq!(sections[0].0[0].name.as_deref(), Some("Tijdelijk"));
        assert_eq!(sections[0].0[0].lock, Lock::Locked);
        assert_eq!(sections[0].1, 1);
        assert_eq!(
            expand("cat %P > %D/x; echo %N %2", Some(Path::new("/a b/c'd.txt")), Path::new("/a b"), Some(Path::new("/z"))),
            "cat '/a b/c'\\''d.txt' > '/a b'/x; echo 'c'\\''d.txt' '/z'"
        );
        assert_eq!(expand("x %P", Some(Path::new("/m%N/f")), Path::new("/"), None), "x '/m%N/f'");
    }
}
