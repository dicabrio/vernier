use crate::{
    config::{Column, ColumnSet},
    mask::Mask,
    tree::DirTree,
};
use eframe::egui;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::SystemTime,
};

/// macOS `UF_HIDDEN` (Finder-hidden) flag; shown as the TC "system" attribute.
pub const UF_HIDDEN: u32 = 0x8000;
pub const UF_IMMUTABLE: u32 = 0x2;

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
    pub regular: bool,
    pub link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: u32,
    pub flags: u32,
    pub uid: u32,
}

impl Entry {
    fn from(path: PathBuf, name: String, metadata: &fs::Metadata) -> Self {
        use std::os::macos::fs::MetadataExt as _;
        Entry {
            path,
            name,
            directory: metadata.is_dir(),
            regular: metadata.is_file(),
            link: metadata.file_type().is_symlink(),
            size: metadata.len(),
            modified: metadata.modified().ok(),
            mode: metadata.mode(),
            flags: metadata.st_flags(),
            uid: metadata.uid(),
        }
    }
    pub fn executable(&self) -> bool {
        (self.regular && self.mode & 0o111 != 0)
            || (self.directory && self.name.to_lowercase().ends_with(".app"))
    }
    pub fn extension(&self) -> String {
        if self.directory {
            return String::new();
        }
        Path::new(&self.name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    Name,
    Extension,
    Size,
    Date,
    Unsorted,
    Attributes,
    Owner,
    Comment,
    Kind,
}

impl Sort {
    pub fn of(column: Column) -> Sort {
        match column {
            Column::Name => Sort::Name,
            Column::Ext => Sort::Extension,
            Column::Size => Sort::Size,
            Column::Date => Sort::Date,
            Column::Attributes => Sort::Attributes,
            Column::Owner => Sort::Owner,
            Column::Comment => Sort::Comment,
            Column::Kind => Sort::Kind,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum View {
    Brief,
    #[default]
    Full,
    Thumbs,
    Tree,
    QuickView,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Lock {
    #[default]
    None,
    /// Directory changes open a new tab.
    Locked,
    /// Directory changes allowed; re-activating the tab returns to its base folder.
    Resets,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Tab {
    pub path: PathBuf,
    pub name: Option<String>,
    pub lock: Lock,
    pub base: PathBuf,
}

impl Tab {
    fn new(path: PathBuf) -> Self {
        Tab {
            base: path.clone(),
            path,
            name: None,
            lock: Lock::None,
        }
    }
    pub fn title(&self) -> String {
        let base = self.name.clone().unwrap_or_else(|| {
            self.path
                .file_name()
                .unwrap_or(self.path.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        match self.lock {
            Lock::None => base,
            Lock::Locked => format!("🔒{base}"),
            Lock::Resets => format!("🔁{base}"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum TypeFilter {
    #[default]
    All,
    Executables,
    Mask(String),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PanelState {
    tabs: Vec<PathBuf>,
    tab_index: usize,
    hidden: bool,
    sort: Sort,
    descending: bool,
    tab_names: Vec<Option<String>>,
    tab_locks: Vec<Lock>,
    tab_bases: Vec<PathBuf>,
    view: View,
    columns: usize,
    system: bool,
    dir_sort_by_name: bool,
    comments: bool,
    type_filter: TypeFilter,
    user_mask: String,
    history: Vec<PathBuf>,
    view_mode: Option<usize>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            tabs: vec![],
            tab_index: 0,
            hidden: true,
            sort: Sort::Name,
            descending: false,
            tab_names: vec![],
            tab_locks: vec![],
            tab_bases: vec![],
            view: View::Full,
            columns: 0,
            system: true,
            dir_sort_by_name: false,
            comments: false,
            type_filter: TypeFilter::All,
            user_mask: "*.txt *.md".into(),
            history: vec![],
            view_mode: None,
        }
    }
}

/// Configuration a panel needs to render; rebuilt by the app when settings change.
#[derive(Clone, Default)]
pub struct Look {
    pub column_sets: Vec<ColumnSet>,
    pub colors: Vec<(Mask, egui::Color32)>,
    pub colors_on: bool,
    pub ignore: Option<Mask>,
    pub icons: bool,
    pub overlay: bool,
    pub tooltips: bool,
    pub dir_tabs: bool,
    pub cur_dir: bool,
    pub breadcrumbs: bool,
    pub tab_header: bool,
    pub drive_combo: bool,
    pub drive_buttons: bool,
    pub hist_hot_buttons: bool,
    pub status_bar: bool,
    pub thumb_size: f32,
    pub quick_contains: bool,
    pub history_limit: usize,
    pub drives: Vec<(String, PathBuf)>,
    pub favorites: Vec<PathBuf>,
    pub context: Vec<(String, String)>,
}

/// What the user asked for while the panel was drawn.
#[derive(Default)]
pub struct PanelEvent {
    pub preview: Option<PathBuf>,
    pub command: Option<String>,
    pub other: Option<PathBuf>,
    pub drop: Option<(Vec<PathBuf>, PathBuf)>,
}

#[derive(Clone)]
pub enum Nav {
    Child(String),
    Parent,
}

enum Request {
    Directory(PathBuf),
    Branch(PathBuf, Vec<PathBuf>),
    List(PathBuf, Vec<PathBuf>),
}

struct Scan {
    generation: u64,
    result: io::Result<(PathBuf, Vec<Entry>)>,
    modified: Option<SystemTime>,
}

#[derive(Clone, PartialEq)]
struct VisibleKey {
    entries: u64,
    filter: String,
    quick: Option<String>,
    sort: Sort,
    descending: bool,
    hidden: bool,
    system: bool,
    dir_by_name: bool,
    type_filter: TypeFilter,
    only: Option<u64>,
    look: u64,
}

fn interrupted(generation: &AtomicU64, expected: u64) -> io::Result<()> {
    if generation.load(Ordering::Relaxed) != expected {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Verouderde mapscan"));
    }
    Ok(())
}

fn scan_directory(
    path: PathBuf,
    generation: &AtomicU64,
    expected: u64,
) -> io::Result<(PathBuf, Vec<Entry>)> {
    let directory = path.canonicalize()?;
    let mut entries = Vec::new();
    for item in fs::read_dir(&directory)? {
        interrupted(generation, expected)?;
        let item = item?;
        let metadata = fs::symlink_metadata(item.path())?;
        entries.push(Entry::from(
            item.path(),
            item.file_name().to_string_lossy().into_owned(),
            &metadata,
        ));
        if entries.len() > 100_000 {
            return Err(io::Error::other(
                "Meer dan 100.000 mapitems; gebruik een kleinere map",
            ));
        }
    }
    Ok((directory, entries))
}

/// Branch view: every non-directory below `roots` (symlinked folders are not followed).
fn scan_branch(
    directory: PathBuf,
    roots: Vec<PathBuf>,
    generation: &AtomicU64,
    expected: u64,
) -> io::Result<(PathBuf, Vec<Entry>)> {
    let directory = directory.canonicalize()?;
    let mut entries = Vec::new();
    let mut stack = roots;
    while let Some(path) = stack.pop() {
        interrupted(generation, expected)?;
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() {
            for item in fs::read_dir(&path)? {
                stack.push(item?.path());
            }
            continue;
        }
        let name = path
            .strip_prefix(&directory)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        entries.push(Entry::from(path, name, &metadata));
        if entries.len() > 100_000 {
            return Err(io::Error::other("Meer dan 100.000 items in vertakkingsweergave"));
        }
    }
    Ok((directory, entries))
}

fn scan_list(
    directory: PathBuf,
    paths: Vec<PathBuf>,
    generation: &AtomicU64,
    expected: u64,
) -> io::Result<(PathBuf, Vec<Entry>)> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for path in paths.into_iter().take(100_000) {
        interrupted(generation, expected)?;
        if !path.is_absolute() || !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            let name = path.to_string_lossy().into_owned();
            entries.push(Entry::from(path, name, &metadata));
        }
    }
    Ok((directory, entries))
}

pub fn format_time(time: SystemTime) -> String {
    let seconds = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let time = seconds as libc::time_t;
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// Short local date for the file list: "vandaag 14:02", "gisteren 09:10", "2 nov 09:58", "12 mrt 2024".
pub fn short_time(time: SystemTime) -> String {
    fn local(t: SystemTime) -> Option<libc::tm> {
        let seconds = match t.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        (!unsafe { libc::localtime_r(&(seconds as libc::time_t), &mut tm) }.is_null()).then_some(tm)
    }
    const MONTHS: [&str; 12] = ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"];
    let (Some(tm), Some(now)) = (local(time), local(SystemTime::now())) else { return String::new() };
    let days = |t: &libc::tm| (t.tm_year as i64) * 400 + t.tm_yday as i64;
    let clock = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    let month = MONTHS[tm.tm_mon.clamp(0, 11) as usize];
    match days(&now) - days(&tm) {
        0 => format!("vandaag {clock}"),
        // Day numbers only compare within one year; January 1st falls back to the plain date.
        1 => format!("gisteren {clock}"),
        _ if tm.tm_year == now.tm_year => format!("{} {month} {clock}", tm.tm_mday),
        _ => format!("{} {month} {}", tm.tm_mday, tm.tm_year + 1900),
    }
}

/// Finder-style decimal size with a Dutch comma: "389 B", "18 kB", "201,6 MB".
pub fn short_size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} kB", (bytes + 500) / 1_000),
        _ => {
            let (value, unit) = [(1e12, "TB"), (1e9, "GB"), (1e6, "MB")].into_iter().find(|(d, _)| bytes as f64 >= *d).unwrap();
            format!("{:.1} {unit}", bytes as f64 / value).replace('.', ",")
        }
    }
}

/// Folder (filled, accent) or document (outline) glyph, with a small arrow for links.
pub fn paint_icon(painter: &egui::Painter, rect: egui::Rect, directory: bool, link: bool, visuals: &egui::Visuals, faded: bool) {
    let s = rect.width().min(rect.height());
    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(s, s));
    let at = |x: f32, y: f32| r.min + egui::vec2(x * s, y * s);
    let alpha = |c: egui::Color32| if faded { c.gamma_multiply(0.5) } else { c };
    if directory {
        let fill = alpha(visuals.hyperlink_color);
        painter.add(egui::Shape::convex_polygon(vec![at(0.06, 0.2), at(0.4, 0.2), at(0.5, 0.31), at(0.5, 0.36), at(0.06, 0.36)], fill, egui::Stroke::NONE));
        painter.rect_filled(egui::Rect::from_min_max(at(0.06, 0.3), at(0.94, 0.84)), s * 0.08, fill);
    } else {
        let stroke = egui::Stroke::new((s / 14.0).max(1.0), alpha(visuals.weak_text_color()));
        let points = vec![at(0.22, 0.08), at(0.58, 0.08), at(0.8, 0.3), at(0.8, 0.92), at(0.22, 0.92), at(0.22, 0.08)];
        painter.add(egui::Shape::line(points, stroke));
        painter.add(egui::Shape::line(vec![at(0.58, 0.08), at(0.58, 0.3), at(0.8, 0.3)], stroke));
    }
    if link {
        let stroke = egui::Stroke::new((s / 10.0).max(1.2), alpha(visuals.text_color()));
        painter.add(egui::Shape::line(vec![at(0.12, 0.98), at(0.12, 0.68), at(0.42, 0.68)], stroke));
        painter.add(egui::Shape::line_segment([at(0.12, 0.68), at(0.4, 0.96)], stroke));
    }
}

pub fn user_name(uid: u32) -> String {
    thread_local! {
        static CACHE: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(uid)
            .or_insert_with(|| {
                let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
                let mut buffer = vec![0 as libc::c_char; 4096];
                let mut result = std::ptr::null_mut();
                let status = unsafe {
                    libc::getpwuid_r(uid, &mut pwd, buffer.as_mut_ptr(), buffer.len(), &mut result)
                };
                if status == 0 && !result.is_null() {
                    unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }
                        .to_string_lossy()
                        .into_owned()
                } else {
                    uid.to_string()
                }
            })
            .clone()
    })
}

pub fn mode_string(entry: &Entry) -> String {
    let kind = if entry.link {
        'l'
    } else if entry.directory {
        'd'
    } else {
        '-'
    };
    let mut text = String::from(kind);
    for shift in [6, 3, 0] {
        let bits = (entry.mode >> shift) & 7;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    if entry.flags & UF_HIDDEN != 0 {
        text.push_str(" h");
    }
    if entry.flags & UF_IMMUTABLE != 0 {
        text.push_str(" 🔒");
    }
    text
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn kind(entry: &Entry) -> &'static str {
    if entry.link {
        "Link"
    } else if entry.directory {
        "Map"
    } else if entry.executable() {
        "Programma"
    } else if entry.regular {
        "Bestand"
    } else {
        "Speciaal"
    }
}

type Thumb = (PathBuf, Option<([usize; 2], Vec<u8>)>);

pub struct Panel {
    scan_tx: mpsc::Sender<Scan>,
    scan_rx: mpsc::Receiver<Scan>,
    generation: Arc<AtomicU64>,
    in_flight: usize,
    queued: Option<(u64, Request)>,
    loading: bool,
    pub directory: PathBuf,
    location: String,
    entries: Vec<Entry>,
    entries_gen: u64,
    selected: Option<usize>,
    /// Cursor on the ".." row; only counts while `selected` is None.
    at_parent: bool,
    marked: BTreeSet<PathBuf>,
    marked_gen: u64,
    tabs: Vec<Tab>,
    tab_index: usize,
    pub error: String,
    filter: String,
    hidden: bool,
    pub system: bool,
    sort: Sort,
    descending: bool,
    pub dir_sort_by_name: bool,
    scroll_to_selection: bool,
    pub view: View,
    pub columns: usize,
    pub comments_column: bool,
    pub type_filter: TypeFilter,
    pub user_mask: String,
    pub only_selected: bool,
    pub branch: bool,
    pub list_title: Option<String>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub quick: Option<String>,
    pub quick_filter: bool,
    remembered: Vec<PathBuf>,
    comments: BTreeMap<String, String>,
    sizes: HashMap<PathBuf, u64>,
    size_rx: Option<mpsc::Receiver<(PathBuf, u64)>>,
    size_cancel: Arc<AtomicU64>,
    pub sizes_pending: bool,
    disk_modified: Option<SystemTime>,
    restore_cursor: Option<PathBuf>,
    keep_marks: bool,
    pub nav: Option<Nav>,
    look: Look,
    look_gen: u64,
    memo: RefCell<Option<(VisibleKey, Vec<usize>)>>,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    thumb_tx: Option<mpsc::Sender<PathBuf>>,
    thumb_rx: Option<mpsc::Receiver<Thumb>>,
    pub tree: DirTree,
    pub view_mode: Option<usize>,
    pub focus_path: bool,
    editing_path: bool,
    pending_navigation: Option<PathBuf>,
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
            entries_gen: 0,
            selected: None,
            at_parent: false,
            marked: BTreeSet::new(),
            marked_gen: 0,
            tabs: vec![Tab::new(directory.clone())],
            tab_index: 0,
            error: String::new(),
            filter: String::new(),
            hidden: true,
            system: true,
            sort: Sort::Name,
            descending: false,
            dir_sort_by_name: false,
            scroll_to_selection: false,
            view: View::Full,
            columns: 0,
            comments_column: false,
            type_filter: TypeFilter::All,
            user_mask: "*.txt *.md".into(),
            only_selected: false,
            branch: false,
            list_title: None,
            back: vec![],
            forward: vec![],
            quick: None,
            quick_filter: false,
            remembered: vec![],
            comments: BTreeMap::new(),
            sizes: HashMap::new(),
            size_rx: None,
            size_cancel: Arc::new(AtomicU64::new(0)),
            sizes_pending: false,
            disk_modified: None,
            restore_cursor: None,
            keep_marks: false,
            nav: None,
            look: Look {
                column_sets: crate::config::Config::default().column_sets,
                history_limit: 50,
                thumb_size: 96.0,
                cur_dir: true,
                dir_tabs: true,
                ..Look::default()
            },
            look_gen: 0,
            memo: RefCell::new(None),
            thumbs: HashMap::new(),
            thumb_tx: None,
            thumb_rx: None,
            tree: DirTree::default(),
            view_mode: None,
            focus_path: false,
            editing_path: false,
            pending_navigation: None,
        };
        panel.load(directory, Request::Directory(PathBuf::new()), false);
        panel
    }

    pub fn configure(&mut self, look: Look) {
        self.look = look;
        self.look_gen += 1;
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.tab_index]
    }

    /// User navigation: records history and honours locked tabs.
    pub fn navigate(&mut self, directory: PathBuf) {
        if self.loading && directory == self.directory && !self.branch && self.list_title.is_none() {
            return;
        }
        let tab = &self.tabs[self.tab_index];
        if tab.lock == Lock::Locked && directory != tab.base && directory != self.directory {
            if self.tabs.len() >= 32 {
                self.error = "Tab is vergrendeld en er kunnen geen tabs meer bij (max. 32)".into();
                return;
            }
            self.tabs.push(Tab::new(directory.clone()));
            self.tab_index = self.tabs.len() - 1;
        } else if directory != self.directory {
            self.push_history();
            self.forward.clear();
        }
        self.load(directory, Request::Directory(PathBuf::new()), false);
    }

    fn push_history(&mut self) {
        if self.back.last() != Some(&self.directory) {
            self.back.push(self.directory.clone());
        }
        let limit = self.look.history_limit.max(1);
        if self.back.len() > limit {
            self.back.drain(..self.back.len() - limit);
        }
    }

    fn load(&mut self, directory: PathBuf, request: Request, keep: bool) {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.size_cancel.fetch_add(1, Ordering::Relaxed);
        self.size_rx = None;
        self.sizes_pending = false;
        if !keep {
            self.sizes.clear();
            self.marked.clear();
            self.marked_gen += 1;
            self.quick = None;
            self.branch = matches!(request, Request::Branch(..));
            self.list_title = if matches!(request, Request::List(..)) {
                self.list_title.take().or(Some("Lijst".into()))
            } else {
                None
            };
            self.restore_cursor = None;
            self.at_parent = false;
        }
        self.keep_marks = keep;
        self.directory = directory.clone();
        self.location = directory.to_string_lossy().into_owned();
        self.tabs[self.tab_index].path = directory.clone();
        self.entries.clear();
        self.entries_gen += 1;
        self.selected = None;
        self.error.clear();
        self.loading = true;
        let request = match request {
            Request::Directory(_) => Request::Directory(directory),
            Request::Branch(_, roots) => Request::Branch(directory, roots),
            Request::List(_, paths) => Request::List(directory, paths),
        };
        self.queued = Some((generation, request));
        self.dispatch_scan();
    }

    fn dispatch_scan(&mut self) {
        // shortcut: two workers/pane allow leaving one blocked folder; use isolated processes if hard cancellation is required.
        if self.in_flight >= 2 {
            return;
        }
        let Some((expected, request)) = self.queued.take() else {
            return;
        };
        let tx = self.scan_tx.clone();
        let generation = self.generation.clone();
        self.in_flight += 1;
        if let Err(error) = std::thread::Builder::new()
            .name("vernier-panel".into())
            .spawn(move || {
                let (result, modified) = match request {
                    Request::Directory(path) => {
                        let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
                        (scan_directory(path, &generation, expected), modified)
                    }
                    Request::Branch(path, roots) => {
                        (scan_branch(path, roots, &generation, expected), None)
                    }
                    Request::List(path, paths) => {
                        (scan_list(path, paths, &generation, expected), None)
                    }
                };
                let _ = tx.send(Scan {
                    generation: expected,
                    result,
                    modified,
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
                    self.tabs[self.tab_index].path = self.directory.clone();
                    self.comments = crate::comments::load(&self.directory);
                    self.entries = entries;
                    self.entries_gen += 1;
                    self.disk_modified = scan.modified;
                    self.error.clear();
                    if self.keep_marks {
                        let present: BTreeSet<_> = self.entries.iter().map(|e| e.path.clone()).collect();
                        self.marked.retain(|p| present.contains(p));
                        self.marked_gen += 1;
                    }
                    if let Some(cursor) = self.restore_cursor.take() {
                        self.selected = self.entries.iter().position(|e| e.path == cursor);
                    }
                }
                Err(error) => self.error = error.to_string(),
            }
        }
        if let Some(rx) = &self.size_rx {
            loop {
                match rx.try_recv() {
                    Ok((path, size)) => {
                        self.sizes.insert(path, size);
                        self.entries_gen += 1;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.size_rx = None;
                        self.sizes_pending = false;
                        break;
                    }
                }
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
        while self.loading || self.sizes_pending {
            self.poll();
            assert!(std::time::Instant::now() < deadline, "Mapscan bleef hangen");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub fn state(&self) -> PanelState {
        PanelState {
            tabs: self.tabs.iter().map(|t| t.path.clone()).collect(),
            tab_index: self.tab_index,
            hidden: self.hidden,
            sort: self.sort,
            descending: self.descending,
            tab_names: self.tabs.iter().map(|t| t.name.clone()).collect(),
            tab_locks: self.tabs.iter().map(|t| t.lock).collect(),
            tab_bases: self.tabs.iter().map(|t| t.base.clone()).collect(),
            view: if self.view == View::QuickView { View::Full } else { self.view },
            columns: self.columns,
            system: self.system,
            dir_sort_by_name: self.dir_sort_by_name,
            comments: self.comments_column,
            type_filter: self.type_filter.clone(),
            user_mask: self.user_mask.clone(),
            history: self.back.clone(),
            view_mode: self.view_mode,
        }
    }

    pub fn restore(&mut self, state: PanelState) {
        if state.tabs.is_empty() {
            return;
        }
        self.tabs = state
            .tabs
            .into_iter()
            .take(32)
            .enumerate()
            .map(|(i, path)| Tab {
                name: state.tab_names.get(i).cloned().flatten(),
                lock: state.tab_locks.get(i).copied().unwrap_or_default(),
                base: state.tab_bases.get(i).cloned().unwrap_or_else(|| path.clone()),
                path,
            })
            .collect();
        self.tab_index = state.tab_index.min(self.tabs.len() - 1);
        self.hidden = state.hidden;
        self.sort = state.sort;
        self.descending = state.descending;
        self.view = state.view;
        self.columns = state.columns;
        self.system = state.system;
        self.dir_sort_by_name = state.dir_sort_by_name;
        self.comments_column = state.comments;
        self.type_filter = state.type_filter;
        self.user_mask = state.user_mask;
        self.back = state.history.into_iter().take(500).collect();
        self.view_mode = state.view_mode;
        let path = self.tabs[self.tab_index].path.clone();
        self.load(path, Request::Directory(PathBuf::new()), false);
    }

    // ---------- selection ----------

    fn usable(entry: &Entry) -> bool {
        entry.regular || entry.directory
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        if self.marked.is_empty() {
            return self
                .selected_entry()
                .filter(|e| Self::usable(e))
                .map(|e| vec![e.path.clone()])
                .unwrap_or_default();
        }
        self.visible()
            .into_iter()
            .map(|i| &self.entries[i])
            .filter(|e| self.marked.contains(&e.path) && Self::usable(e))
            .map(|e| e.path.clone())
            .collect()
    }

    pub fn marked_count(&self) -> usize {
        self.marked.len()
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
            .find(|entry| entry.path == sources[0] && Self::usable(entry))
            .map(|entry| (entry.path.clone(), entry.directory))
    }

    fn set_marks(&mut self, marks: BTreeSet<PathBuf>) {
        self.marked = marks;
        self.marked_gen += 1;
    }

    /// Mark visible usable entries matching `predicate` (`mark == false` unmarks them).
    pub fn mark_where(&mut self, mark: bool, predicate: impl Fn(&Entry) -> bool) -> usize {
        let paths: Vec<_> = self
            .visible()
            .into_iter()
            .map(|i| &self.entries[i])
            .filter(|e| Self::usable(e) && predicate(e))
            .map(|e| e.path.clone())
            .collect();
        let mut marks = self.marked.clone();
        for path in &paths {
            if mark {
                marks.insert(path.clone());
            } else {
                marks.remove(path);
            }
        }
        self.set_marks(marks);
        paths.len()
    }

    pub fn select_all(&mut self) {
        self.set_marks(BTreeSet::new());
        self.mark_where(true, |_| true);
    }

    pub fn clear_marks(&mut self) {
        self.set_marks(BTreeSet::new());
    }

    /// cm_ExchangeSelection family; `files`/`folders` choose what is toggled.
    pub fn invert(&mut self, files: bool, folders: bool) {
        let candidates: Vec<_> = self
            .visible()
            .into_iter()
            .map(|i| &self.entries[i])
            .filter(|e| Self::usable(e) && ((e.directory && folders) || (!e.directory && files)))
            .map(|e| e.path.clone())
            .collect();
        let mut marks = self.marked.clone();
        for path in candidates {
            if !marks.remove(&path) {
                marks.insert(path);
            }
        }
        self.set_marks(marks);
    }

    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.selected_entry()
    }

    pub fn toggle_mark(&mut self) {
        if let Some(path) = self.selected_entry().filter(|e| Self::usable(e)).map(|e| e.path.clone()) {
            let mut marks = self.marked.clone();
            if !marks.remove(&path) {
                marks.insert(path);
            }
            self.set_marks(marks);
        }
    }

    /// cm_Select / cm_UnSelect / cm_Reverse: change the cursor item, then move down.
    pub fn mark_cursor(&mut self, mode: Option<bool>) {
        if let Some(path) = self.selected_entry().filter(|e| Self::usable(e)).map(|e| e.path.clone()) {
            let mut marks = self.marked.clone();
            match mode {
                Some(true) => {
                    marks.insert(path);
                }
                Some(false) => {
                    marks.remove(&path);
                }
                None => {
                    if !marks.remove(&path) {
                        marks.insert(path);
                    }
                }
            }
            self.set_marks(marks);
        }
        self.select_step(true);
    }

    pub fn remember_selection(&mut self) {
        let paths = self.selected_paths();
        if !paths.is_empty() {
            self.remembered = paths;
        }
    }

    pub fn restore_selection(&mut self) -> usize {
        let present: BTreeSet<_> = self.entries.iter().map(|e| e.path.clone()).collect();
        let marks: BTreeSet<_> = self
            .remembered
            .iter()
            .filter(|p| present.contains(*p))
            .cloned()
            .collect();
        let count = marks.len();
        self.set_marks(marks);
        count
    }

    /// Mark entries whose file name (case-insensitive) appears in `names` or whose full path is listed.
    pub fn mark_names(&mut self, names: &[String]) -> usize {
        let wanted: BTreeSet<String> = names
            .iter()
            .map(|n| n.trim().trim_end_matches('\r').to_lowercase())
            .filter(|n| !n.is_empty())
            .collect();
        self.mark_where(true, |e| {
            wanted.contains(&e.name.to_lowercase())
                || wanted.contains(&e.path.to_string_lossy().to_lowercase())
                || e.path
                    .file_name()
                    .is_some_and(|n| wanted.contains(&n.to_string_lossy().to_lowercase()))
        })
    }

    // ---------- navigation helpers ----------

    pub fn refresh(&mut self) {
        if self.branch || self.list_title.is_some() {
            self.reload_keep();
            return;
        }
        let directory = self.directory.clone();
        self.load(directory, Request::Directory(PathBuf::new()), false);
    }

    /// Re-read without losing marks or cursor (watcher, reread source).
    pub fn reload_keep(&mut self) {
        if self.loading {
            return;
        }
        self.restore_cursor = self.selected_entry().map(|e| e.path.clone());
        let directory = self.directory.clone();
        if self.branch {
            let roots = vec![directory.clone()];
            self.load(directory, Request::Branch(PathBuf::new(), roots), true);
        } else if self.list_title.is_some() {
            let paths = self.entries.iter().map(|e| e.path.clone()).collect();
            self.load(directory, Request::List(PathBuf::new(), paths), true);
        } else {
            self.load(directory, Request::Directory(PathBuf::new()), true);
        }
    }

    pub fn changed_on_disk(&self) -> bool {
        if !self.ready() || self.branch || self.list_title.is_some() {
            return false;
        }
        let now = fs::metadata(&self.directory).and_then(|m| m.modified()).ok();
        now.is_some() && now != self.disk_modified
    }

    pub fn parent(&mut self) {
        if self.branch || self.list_title.is_some() {
            let directory = self.directory.clone();
            self.navigate_reset(directory);
            return;
        }
        if let Some(parent) = self.directory.parent().map(Path::to_path_buf) {
            let child = self.directory.file_name().map(|n| n.to_owned());
            self.nav = Some(Nav::Parent);
            self.navigate(parent.clone());
            self.restore_cursor = child.map(|c| parent.join(c));
        }
    }

    fn navigate_reset(&mut self, directory: PathBuf) {
        self.load(directory, Request::Directory(PathBuf::new()), false);
    }

    pub fn go_root(&mut self) {
        self.navigate(PathBuf::from("/"));
    }

    pub fn back(&mut self) -> bool {
        let Some(previous) = self.back.pop() else {
            return false;
        };
        self.forward.push(self.directory.clone());
        self.load(previous, Request::Directory(PathBuf::new()), false);
        true
    }

    pub fn forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        self.push_history();
        self.load(next, Request::Directory(PathBuf::new()), false);
        true
    }

    /// Recent folders, newest first, without duplicates (cm_DirectoryHistory). `thin == false` keeps duplicates.
    pub fn history(&self, thin: bool) -> Vec<PathBuf> {
        let mut list: Vec<PathBuf> = self.forward.iter().cloned().collect();
        list.push(self.directory.clone());
        list.extend(self.back.iter().rev().cloned());
        if thin {
            let mut seen = BTreeSet::new();
            list.retain(|p| seen.insert(p.clone()));
        }
        list
    }

    pub fn toggle_branch(&mut self, selected_only: bool) {
        if self.branch && !selected_only {
            let directory = self.directory.clone();
            self.navigate_reset(directory);
            return;
        }
        let roots = if selected_only {
            self.selected_paths()
        } else {
            vec![self.directory.clone()]
        };
        if roots.is_empty() {
            self.error = "Selecteer eerst mappen of bestanden voor de vertakkingsweergave".into();
            return;
        }
        let directory = self.directory.clone();
        self.load(directory, Request::Branch(PathBuf::new(), roots), false);
    }

    /// LOADLIST / search results "feed to listbox": a virtual panel of absolute paths.
    pub fn show_list(&mut self, title: String, paths: Vec<PathBuf>) {
        self.list_title = Some(title);
        let directory = self.directory.clone();
        self.load(directory, Request::List(PathBuf::new(), paths), false);
        self.list_title.get_or_insert_with(|| "Lijst".into());
    }

    /// cm_CountDirContent / cm_GetFileSpace: total sizes of folders in a background thread.
    pub fn count_dir_sizes(&mut self, only: Option<Vec<PathBuf>>) {
        let targets: Vec<PathBuf> = only.unwrap_or_else(|| {
            self.entries
                .iter()
                .filter(|e| e.directory)
                .map(|e| e.path.clone())
                .collect()
        });
        let token = self.size_cancel.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = self.size_cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.size_rx = Some(rx);
        self.sizes_pending = true;
        std::thread::spawn(move || {
            for target in targets {
                let mut total = 0u64;
                let mut stack = vec![target.clone()];
                while let Some(path) = stack.pop() {
                    if cancel.load(Ordering::Relaxed) != token {
                        return;
                    }
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    if meta.is_dir() {
                        if let Ok(items) = fs::read_dir(&path) {
                            stack.extend(items.filter_map(Result::ok).map(|i| i.path()));
                        }
                    } else {
                        total = total.saturating_add(meta.len());
                    }
                }
                if tx.send((target, total)).is_err() {
                    return;
                }
            }
        });
    }

    pub fn stop_dir_sizes(&mut self) {
        self.size_cancel.fetch_add(1, Ordering::Relaxed);
        self.size_rx = None;
        self.sizes_pending = false;
    }

    pub fn size_of(&self, entry: &Entry) -> Option<u64> {
        if entry.directory {
            self.sizes.get(&entry.path).copied()
        } else {
            Some(entry.size)
        }
    }

    pub fn comment(&self, entry: &Entry) -> Option<&String> {
        self.comments.get(&entry.name.to_lowercase())
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    // ---------- tabs ----------

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }
    pub fn tab_index(&self) -> usize {
        self.tab_index
    }

    pub fn new_tab(&mut self, path: PathBuf, background: bool) -> bool {
        if self.tabs.len() >= 32 {
            self.error = "Maximaal 32 tabs per paneel".into();
            return false;
        }
        self.tabs.insert(self.tab_index + 1, Tab::new(path.clone()));
        if background {
            return true;
        }
        self.tab_index += 1;
        self.navigate_reset(path);
        true
    }

    pub fn activate_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tab_index = index;
        let tab = &self.tabs[index];
        let path = if tab.lock == Lock::Resets { tab.base.clone() } else { tab.path.clone() };
        self.navigate_reset(path);
    }

    pub fn close_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.tabs.remove(self.tab_index);
            self.tab_index = self.tab_index.min(self.tabs.len() - 1);
            self.activate_tab(self.tab_index);
        }
    }

    pub fn close_all_tabs(&mut self) {
        let current = self.tabs[self.tab_index].clone();
        self.tabs = vec![current];
        self.tab_index = 0;
    }

    pub fn close_duplicate_tabs(&mut self) -> usize {
        let before = self.tabs.len();
        let current = self.tabs[self.tab_index].path.clone();
        let mut seen = BTreeSet::new();
        let mut index = 0;
        let mut new_index = 0;
        self.tabs.retain(|tab| {
            let keep = seen.insert(tab.path.clone());
            if keep && tab.path == current && new_index == 0 {
                new_index = index;
            }
            if keep {
                index += 1;
            }
            keep
        });
        self.tab_index = new_index.min(self.tabs.len() - 1);
        before - self.tabs.len()
    }

    pub fn move_tab(&mut self, right: bool) {
        let target = if right {
            self.tab_index + 1
        } else {
            self.tab_index.wrapping_sub(1)
        };
        if target < self.tabs.len() {
            self.tabs.swap(self.tab_index, target);
            self.tab_index = target;
        }
    }

    pub fn cycle_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        let index = if forward { (self.tab_index + 1) % n } else { (self.tab_index + n - 1) % n };
        self.activate_tab(index);
    }

    pub fn rename_tab(&mut self, name: String) {
        self.tab().name = if name.trim().is_empty() { None } else { Some(name) };
    }

    pub fn set_lock(&mut self, lock: Lock, all: bool) {
        let range = if all { 0..self.tabs.len() } else { self.tab_index..self.tab_index + 1 };
        for tab in &mut self.tabs[range] {
            tab.lock = lock;
            tab.base = tab.path.clone();
        }
    }

    pub fn toggle_lock(&mut self, lock: Lock) {
        let current = self.tab().lock;
        self.set_lock(if current == lock { Lock::None } else { lock }, false);
    }

    pub fn go_locked_dir(&mut self) {
        let base = self.tabs[self.tab_index].base.clone();
        self.navigate_reset(base);
    }

    pub fn take_tabs(&mut self) -> (Vec<Tab>, usize) {
        (self.tabs.clone(), self.tab_index)
    }

    pub fn set_tabs(&mut self, tabs: Vec<Tab>, index: usize, append: bool) {
        if tabs.is_empty() {
            return;
        }
        if append {
            let room = 32usize.saturating_sub(self.tabs.len());
            self.tabs.extend(tabs.into_iter().take(room));
            return;
        }
        self.tabs = tabs.into_iter().take(32).collect();
        self.activate_tab(index.min(self.tabs.len() - 1));
    }

    // ---------- sorting / filtering ----------

    pub fn set_sort(&mut self, sort: Sort) {
        if self.sort == sort {
            self.descending = !self.descending;
        } else {
            self.sort = sort;
            self.descending = false;
        }
    }
    pub fn reverse_order(&mut self) {
        self.descending = !self.descending;
    }

    pub fn column_set(&self) -> Vec<Column> {
        let mut columns = self
            .look
            .column_sets
            .get(self.columns)
            .map(|s| s.columns.clone())
            .unwrap_or_else(|| vec![Column::Name, Column::Ext, Column::Size, Column::Date]);
        if self.comments_column && !columns.contains(&Column::Comment) {
            columns.push(Column::Comment);
        }
        columns
    }

    pub fn sort_by_column(&mut self, n: usize) {
        let columns = self.column_set();
        if let Some(column) = columns.get(n.saturating_sub(1)).or(if n == 99 { columns.last() } else { None }) {
            self.set_sort(Sort::of(*column));
        }
    }

    pub fn set_hidden(&mut self, dotfiles: Option<bool>, system: Option<bool>) {
        if let Some(value) = dotfiles {
            self.hidden = value;
        }
        if let Some(value) = system {
            self.system = value;
        }
    }
    pub fn hidden(&self) -> (bool, bool) {
        (self.hidden, self.system)
    }

    fn look_key(&self) -> u64 {
        self.look_gen
    }

    fn passes(&self, entry: &Entry, filter: &str, type_mask: &Option<Mask>) -> bool {
        if !self.hidden && entry.name.starts_with('.') {
            return false;
        }
        if !self.system && entry.flags & UF_HIDDEN != 0 {
            return false;
        }
        if !entry.name.to_lowercase().contains(filter) {
            return false;
        }
        if let Some(ignore) = &self.look.ignore
            && ignore.matches(&entry.name, entry.directory)
        {
            return false;
        }
        if self.only_selected && !self.marked.contains(&entry.path) {
            return false;
        }
        match &self.type_filter {
            TypeFilter::All => {}
            TypeFilter::Executables => {
                if !entry.directory && !entry.executable() {
                    return false;
                }
            }
            TypeFilter::Mask(_) => {
                if !entry.directory
                    && let Some(mask) = type_mask
                    && !mask.matches(&entry.name, false)
                {
                    return false;
                }
            }
        }
        if self.quick_filter
            && let Some(quick) = &self.quick
            && !quick.is_empty()
            && !entry.name.to_lowercase().contains(&quick.to_lowercase())
        {
            return false;
        }
        true
    }

    pub fn visible(&self) -> Vec<usize> {
        let key = VisibleKey {
            entries: self.entries_gen,
            filter: self.filter.clone(),
            quick: if self.quick_filter { self.quick.clone() } else { None },
            sort: self.sort,
            descending: self.descending,
            hidden: self.hidden,
            system: self.system,
            dir_by_name: self.dir_sort_by_name,
            type_filter: self.type_filter.clone(),
            only: self.only_selected.then_some(self.marked_gen),
            look: self.look_key(),
        };
        if let Some((cached, order)) = &*self.memo.borrow()
            && *cached == key
        {
            return order.clone();
        }
        let filter = self.filter.to_lowercase();
        let type_mask = match &self.type_filter {
            TypeFilter::Mask(spec) => Mask::new(spec).ok(),
            _ => None,
        };
        let mut indices: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.passes(entry, &filter, &type_mask))
            .map(|(index, _)| index)
            .collect();
        if self.sort != Sort::Unsorted {
            indices.sort_by_cached_key(|index| {
                let entry = &self.entries[*index];
                let name = entry.name.to_lowercase();
                let sort = if entry.directory && self.dir_sort_by_name { Sort::Name } else { self.sort };
                let key: (u64, String) = match sort {
                    Sort::Name | Sort::Unsorted => (0, name.clone()),
                    Sort::Size => (self.size_of(entry).unwrap_or(0), name.clone()),
                    Sort::Date => (
                        entry
                            .modified
                            .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs())
                            .unwrap_or(0),
                        name.clone(),
                    ),
                    Sort::Extension => (0, entry.extension().to_lowercase()),
                    Sort::Attributes => (entry.mode as u64, name.clone()),
                    Sort::Owner => (0, user_name(entry.uid)),
                    Sort::Comment => (0, self.comment(entry).cloned().unwrap_or_default().to_lowercase()),
                    Sort::Kind => (0, kind(entry).to_string()),
                };
                // Keep directories first in either sort direction; path breaks display-name ties.
                (!entry.directory, key, name, entry.path.clone())
            });
            if self.descending {
                let split = indices.partition_point(|index| self.entries[*index].directory);
                if !self.dir_sort_by_name {
                    indices[..split].reverse();
                }
                indices[split..].reverse();
            }
        }
        *self.memo.borrow_mut() = Some((key, indices.clone()));
        indices
    }

    fn selected_entry(&self) -> Option<&Entry> {
        let index = self.selected?;
        let entry = self.entries.get(index)?;
        let filter = self.filter.to_lowercase();
        let type_mask = match &self.type_filter {
            TypeFilter::Mask(spec) => Mask::new(spec).ok(),
            _ => None,
        };
        self.passes(entry, &filter, &type_mask).then_some(entry)
    }

    pub fn selected_file(&self) -> Option<PathBuf> {
        self.selected_entry()
            .filter(|entry| entry.regular)
            .map(|entry| entry.path.clone())
    }

    pub fn cursor_path(&self) -> Option<PathBuf> {
        self.selected_entry().map(|e| e.path.clone())
    }

    pub fn select_step(&mut self, down: bool) {
        self.select_by(if down { 1 } else { -1 });
    }

    /// Where the ".." row leads; None when the row is not shown.
    fn parent_target(&self) -> Option<PathBuf> {
        if self.view == View::Tree {
            None
        } else if self.branch || self.list_title.is_some() {
            // From a branch or list view, parent() returns to the folder itself.
            Some(self.directory.clone())
        } else {
            self.directory.parent().map(Path::to_path_buf)
        }
    }

    fn on_parent_row(&self) -> bool {
        self.at_parent && self.selected.is_none() && self.parent_target().is_some()
    }

    pub fn select_by(&mut self, delta: isize) {
        let visible = self.visible();
        if visible.is_empty() {
            self.selected = None;
            self.at_parent = true;
            return;
        }
        let position = self
            .selected
            .and_then(|index| visible.iter().position(|item| *item == index));
        if delta < 0 && self.parent_target().is_some() && (self.on_parent_row() || position.is_some_and(|p| (p as isize) < -delta)) {
            self.selected = None;
            self.at_parent = true;
            return;
        }
        self.at_parent = false;
        let next = match position {
            Some(position) => (position as isize + delta).clamp(0, visible.len() as isize - 1) as usize,
            None if delta > 0 => 0,
            None => visible.len() - 1,
        };
        self.selected = Some(visible[next]);
        self.scroll_to_selection = true;
    }

    /// cm_GoToFirstEntry / FirstFile / Last / Next/PrevSelected.
    pub fn go_to(&mut self, target: &str) {
        let visible = self.visible();
        let position = self
            .selected
            .and_then(|index| visible.iter().position(|item| *item == index));
        let found = match target {
            "first" => visible.first().copied(),
            "last" => visible.last().copied(),
            "first_file" => visible.iter().copied().find(|i| !self.entries[*i].directory),
            "next_selected" => visible
                .iter()
                .skip(position.map_or(0, |p| p + 1))
                .copied()
                .find(|i| self.marked.contains(&self.entries[*i].path)),
            "prev_selected" => visible[..position.unwrap_or(visible.len())]
                .iter()
                .rev()
                .copied()
                .find(|i| self.marked.contains(&self.entries[*i].path)),
            _ => None,
        };
        if found.is_some() {
            self.selected = found;
            self.scroll_to_selection = true;
        }
    }


    /// Quick search: jump to the next entry whose name starts with (or contains) the typed text.
    pub fn quick_search(&mut self, text: &str, from_next: bool, backwards: bool) -> bool {
        let needle = text.to_lowercase();
        if needle.is_empty() {
            return false;
        }
        let visible = self.visible();
        let position = self
            .selected
            .and_then(|index| visible.iter().position(|item| *item == index))
            .unwrap_or(0);
        let n = visible.len();
        let contains = self.look.quick_contains;
        for step in 0..n {
            let offset = if from_next { step + 1 } else { step };
            let pos = if backwards {
                (position + n * 2 - offset % n) % n
            } else {
                (position + offset) % n
            };
            let name = self.entries[visible[pos]].name.to_lowercase();
            if (contains && name.contains(&needle)) || name.starts_with(&needle) {
                self.selected = Some(visible[pos]);
                self.scroll_to_selection = true;
                return true;
            }
        }
        false
    }

    /// Returns a regular file to preview, never an executable to launch.
    pub fn activate(&mut self) -> Option<PathBuf> {
        if self.on_parent_row() {
            self.parent();
            return None;
        }
        let entry = self.selected_entry()?;
        let path = entry.path.clone();
        if entry.directory {
            if !self.branch && self.list_title.is_none() {
                self.nav = Some(Nav::Child(entry.name.clone()));
            }
            self.navigate(path);
            None
        } else if entry.regular {
            Some(path)
        } else {
            None
        }
    }

    /// Panel footer: marking or counts on the left, free space on the right.
    fn status_parts(&self, visible: &[usize]) -> (String, String) {
        let (mut files, mut dirs, mut count, mut bytes) = (0, 0, 0, 0u64);
        for &i in visible {
            let entry = &self.entries[i];
            if entry.directory { dirs += 1 } else { files += 1 }
            if self.marked.contains(&entry.path) {
                count += 1;
                bytes = bytes.saturating_add(self.size_of(entry).unwrap_or(0));
            }
        }
        let left = if count > 0 {
            format!("{count} van {} gemarkeerd · {}", visible.len(), short_size(bytes))
        } else {
            format!("{dirs} {}, {files} {}", if dirs == 1 { "map" } else { "mappen" }, if files == 1 { "bestand" } else { "bestanden" })
        };
        (left, free_short(&self.directory))
    }

    // ---------- thumbnails ----------

    fn request_thumb(&mut self, path: &Path, size: u32) {
        if self.thumbs.contains_key(path) {
            return;
        }
        self.thumbs.insert(path.to_path_buf(), None);
        if self.thumb_tx.is_none() {
            let (tx, rx) = mpsc::channel::<PathBuf>();
            let (out_tx, out_rx) = mpsc::channel();
            std::thread::spawn(move || {
                while let Ok(path) = rx.recv() {
                    let thumb = thumbnail(&path, size);
                    if out_tx.send((path, thumb)).is_err() {
                        return;
                    }
                }
            });
            self.thumb_tx = Some(tx);
            self.thumb_rx = Some(out_rx);
        }
        if let Some(tx) = &self.thumb_tx {
            let _ = tx.send(path.to_path_buf());
        }
    }

    fn receive_thumbs(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.thumb_rx else {
            return;
        };
        while let Ok((path, thumb)) = rx.try_recv() {
            let texture = thumb.map(|(size, rgba)| {
                ctx.load_texture(
                    format!("thumb:{}", path.display()),
                    egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.thumbs.insert(path, texture);
        }
    }

    pub fn reload_thumbs(&mut self, selected_only: bool) {
        if selected_only {
            for path in self.selected_paths() {
                self.thumbs.remove(&path);
            }
        } else {
            self.thumbs.clear();
            self.thumb_tx = None;
            self.thumb_rx = None;
        }
    }

    fn color_of(&self, entry: &Entry) -> Option<egui::Color32> {
        if !self.look.colors_on {
            return None;
        }
        self.look
            .colors
            .iter()
            .find(|(mask, _)| mask.matches(&entry.name, entry.directory))
            .map(|(_, color)| *color)
    }

    fn cell_text(&self, entry: &Entry, column: Column) -> String {
        match column {
            Column::Name => {
                if self.look.icons {
                    entry.name.clone()
                } else if entry.directory {
                    format!("[Map]  {}", entry.name)
                } else if !entry.regular {
                    format!("[Link/speciaal]  {}", entry.name)
                } else {
                    entry.name.clone()
                }
            }
            Column::Ext => entry.extension(),
            Column::Size => match (entry.directory, self.size_of(entry)) {
                (true, None) => "—".into(),
                (_, Some(size)) => short_size(size),
                (false, None) => String::new(),
            },
            Column::Date => entry.modified.map(short_time).unwrap_or_default(),
            Column::Attributes => mode_string(entry),
            Column::Owner => user_name(entry.uid),
            Column::Comment => self.comment(entry).cloned().unwrap_or_default(),
            Column::Kind => kind(entry).into(),
        }
    }

    fn column_width(column: Column) -> f32 {
        match column {
            Column::Name => 0.0,
            Column::Ext => 55.0,
            Column::Size => 110.0,
            Column::Date => 120.0,
            Column::Attributes => 105.0,
            Column::Owner => 80.0,
            Column::Comment => 180.0,
            Column::Kind => 80.0,
        }
    }

    // ---------- rendering ----------

    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        rect: egui::Rect,
        columns: &[Column],
        widths: &[f32],
        visible: &[usize],
        row: usize,
        active: &mut usize,
        id: usize,
        event: &mut PanelEvent,
    ) {
        let entry = self.entries[index].clone();
        let response = ui
            .interact(rect, ui.id().with(("row", index)), egui::Sense::click_and_drag())
            .on_hover_text(if self.look.tooltips {
                format!(
                    "{}\n{} · {}",
                    entry.path.display(),
                    self.size_of(&entry).map(|b| format!("{} ({b} bytes)", human_size(b))).unwrap_or_else(|| "Map".into()),
                    entry.modified.map(format_time).unwrap_or_default()
                )
            } else {
                entry.path.to_string_lossy().into_owned()
            });
        let selected = self.selected == Some(index);
        let marked = self.marked.contains(&entry.path);
        let label = self.cell_text(&entry, Column::Name);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected || marked, &label)
        });
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(rect);
        // Cursor = bar (accent in the active panel), marking = red text, as in Total Commander.
        if selected {
            painter.rect_filled(rect, 4.0, if *active == id { visuals.selection.bg_fill } else { visuals.widgets.active.weak_bg_fill });
        } else if response.hovered() {
            painter.rect_filled(rect, 4.0, visuals.widgets.inactive.weak_bg_fill);
        } else if row % 2 == 1 && columns.len() > 1 {
            painter.rect_filled(rect, 0.0, visuals.faint_bg_color);
        }
        let color = if marked {
            visuals.error_fg_color
        } else {
            self.color_of(&entry).unwrap_or(visuals.text_color())
        };
        let dim = if marked { color.gamma_multiply(0.85) } else { visuals.weak_text_color() };
        let font = egui::TextStyle::Button.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let small = egui::FontId::new(small.size + 1.0, small.family);
        let mut x = rect.left() + 8.0;
        for (column, width) in columns.iter().zip(widths) {
            let mut cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(*width - 10.0, rect.height()));
            let text = self.cell_text(&entry, *column);
            let name = *column == Column::Name;
            if name && self.look.icons && self.view != View::Thumbs {
                let icon = egui::Rect::from_min_size(cell.min, egui::vec2(16.0, rect.height()));
                paint_icon(&painter, icon.shrink2(egui::vec2(0.0, (rect.height() - 16.0).max(0.0) / 2.0)), entry.directory, entry.link && self.look.overlay, &visuals, entry.name.starts_with('.'));
                cell.min.x += 22.0;
            }
            let (font, color) = if name { (font.clone(), color) } else { (small.clone(), dim) };
            let galley = ui.fonts_mut(|f| f.layout_no_wrap(text, font, color));
            let align_right = matches!(column, Column::Size | Column::Date);
            let pos = if align_right {
                egui::pos2(cell.right() - galley.size().x, cell.center().y - galley.size().y / 2.0)
            } else {
                egui::pos2(cell.left(), cell.center().y - galley.size().y / 2.0)
            };
            ui.painter_at(cell).galley(pos, galley, color);
            x += width;
        }
        if response.drag_started() {
            let mut sources = self.selected_paths();
            if !marked {
                sources = vec![entry.path.clone()];
            }
            egui::DragAndDrop::set_payload(ui.ctx(), DragPayload { from: id, paths: sources });
        }
        if response.clicked() {
            let modifiers = ui.input(|i| i.modifiers);
            let mut marks = self.marked.clone();
            if modifiers.shift {
                if let Some(anchor) = self.selected.and_then(|i| visible.iter().position(|v| *v == i)) {
                    for i in &visible[anchor.min(row)..=anchor.max(row)] {
                        marks.insert(self.entries[*i].path.clone());
                    }
                }
            } else if modifiers.command {
                if !marks.remove(&entry.path) {
                    marks.insert(entry.path.clone());
                }
            } else {
                marks.clear();
            }
            self.set_marks(marks);
            self.selected = Some(index);
            *active = id;
        }
        if response.secondary_clicked() {
            self.selected = Some(index);
            *active = id;
        }
        let context = self.look.context.clone();
        response.context_menu(|ui| {
            ui.label(&entry.name);
            ui.separator();
            for (label, command) in &context {
                if ui.button(label).clicked() {
                    event.command = Some(command.clone());
                    ui.close();
                }
            }
        });
        if response.double_clicked() {
            self.selected = Some(index);
            *active = id;
            if entry.directory {
                if !self.branch && self.list_title.is_none() {
                    self.nav = Some(Nav::Child(entry.name.clone()));
                }
                event.other = None;
                self.pending_navigation = Some(entry.path.clone());
            } else if entry.regular {
                event.preview = Some(entry.path.clone());
            }
        }
        if let Some(payload) = response.dnd_release_payload::<DragPayload>()
            && entry.directory
            && !payload.paths.contains(&entry.path)
        {
            event.drop = Some((payload.paths.clone(), entry.path.clone()));
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: usize,
        active: &mut usize,
        typing: &mut bool,
    ) -> PanelEvent {
        let mut event = PanelEvent::default();
        let mut navigate: Option<PathBuf> = None;
        self.receive_thumbs(ui.ctx());
        use crate::chrome::icon_button;
        use egui_phosphor::regular as ph;
        let mut switch = None;
        let mut close = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if self.look.drive_combo {
                let current = self
                    .look
                    .drives
                    .iter()
                    .filter(|(_, p)| self.directory.starts_with(p))
                    .max_by_key(|(_, p)| p.as_os_str().len())
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| "Volume".into());
                egui::ComboBox::from_id_salt(("drive", id))
                    .selected_text(format!("{} {current}", ph::HARD_DRIVES))
                    .show_ui(ui, |ui| {
                        for (name, path) in &self.look.drives {
                            if ui.selectable_label(false, name).clicked() {
                                navigate = Some(path.clone());
                                *active = id;
                            }
                        }
                    });
            }
            if self.look.dir_tabs {
                for (index, tab) in self.tabs.iter().enumerate() {
                    let on = index == self.tab_index;
                    let mut button = egui::Button::new(egui::RichText::new(tab.title()).size(12.0)).corner_radius(5);
                    button = if on {
                        let v = ui.visuals();
                        button.fill(if *active == id { v.selection.stroke.color } else { v.widgets.hovered.weak_bg_fill })
                    } else {
                        button.frame(false)
                    };
                    let response = ui.add(button).on_hover_text(tab.path.display().to_string());
                    if response.clicked() {
                        switch = Some(index);
                    }
                    if response.middle_clicked() && self.tabs.len() > 1 {
                        switch = Some(index);
                        close = true;
                    }
                    response.context_menu(|ui| {
                        if ui.add_enabled(self.tabs.len() > 1, egui::Button::new("Tab sluiten (⌘W)")).clicked() {
                            switch = Some(index);
                            close = true;
                            ui.close();
                        }
                    });
                }
                if icon_button(ui, ph::PLUS, "Nieuwe tab").clicked() && self.tabs.len() < 32 {
                    self.tabs.push(Tab::new(self.directory.clone()));
                    switch = Some(self.tabs.len() - 1);
                }
            }
        });
        if self.look.drive_buttons {
            ui.horizontal_wrapped(|ui| {
                for (name, path) in &self.look.drives {
                    if ui.small_button(name).on_hover_text(path.display().to_string()).clicked() {
                        navigate = Some(path.clone());
                        *active = id;
                    }
                }
            });
        }
        if let Some(index) = switch {
            self.tab_index = index;
            *active = id;
        }
        if close {
            self.close_tab();
        } else if let Some(index) = switch {
            self.activate_tab(index);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.set_min_height(24.0);
            let editing = self.look.cur_dir || self.editing_path || self.focus_path;
            let icons = 6.0 * 26.0;
            if editing {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.location)
                        .desired_width((ui.available_width() - icons).max(60.0))
                        .hint_text(crate::form::hint("Absoluut mappad")),
                );
                if std::mem::take(&mut self.focus_path) {
                    self.editing_path = true;
                    response.request_focus();
                }
                *typing |= response.has_focus() || response.lost_focus();
                if response.has_focus() {
                    *active = id;
                }
                if response.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        navigate = Some(PathBuf::from(&self.location));
                        *active = id;
                    }
                    self.editing_path = false;
                }
            } else if self.look.breadcrumbs {
                let parts: Vec<_> = self.directory.components().collect();
                let mut acc = PathBuf::new();
                // Keep only the last crumbs that fit; earlier ones collapse to "…".
                let room = (ui.available_width() - icons).max(60.0);
                let mut start = 0;
                let width = |c: &std::path::Component| c.as_os_str().to_string_lossy().chars().count() as f32 * 7.5 + 26.0;
                while start + 1 < parts.len() && parts[start..].iter().map(width).sum::<f32>() > room {
                    start += 1;
                }
                for (n, component) in parts.iter().enumerate() {
                    acc.push(component);
                    if n < start && n > 0 {
                        continue;
                    }
                    let last = n + 1 == parts.len();
                    let label = match component {
                        std::path::Component::RootDir => ph::HARD_DRIVE.to_string(),
                        other => other.as_os_str().to_string_lossy().into_owned(),
                    };
                    let v = ui.visuals();
                    let text = egui::RichText::new(label).size(13.0).color(if last { v.text_color() } else { v.weak_text_color() });
                    let response = ui.add(egui::Button::new(text).frame(false)).on_hover_text(acc.display().to_string());
                    if n == 0 {
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Opstartschijf"));
                    }
                    if response.clicked() {
                        navigate = Some(acc.clone());
                        *active = id;
                    }
                    if n == 0 && start > 1 {
                        ui.weak("› …");
                    }
                    if !last {
                        ui.weak("›");
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, ph::PENCIL_SIMPLE, "Pad bewerken").clicked() {
                    self.focus_path = true;
                    *active = id;
                }
                if icon_button(ui, ph::ARROW_CLOCKWISE, "Vernieuwen").clicked() {
                    self.refresh();
                    *active = id;
                }
                if icon_button(ui, ph::ARROW_UP, "Bovenliggende map").clicked() {
                    self.parent();
                    *active = id;
                }
                if self.look.hist_hot_buttons {
                    let favorites = egui::containers::menu::MenuButton::from_button(egui::Button::new(egui::RichText::new(ph::STAR).size(15.0)).frame(false).min_size(egui::vec2(24.0, 22.0))).ui(ui, |ui| {
                        for path in &self.look.favorites {
                            if ui.button(path.display().to_string()).clicked() {
                                navigate = Some(path.clone());
                                *active = id;
                                ui.close();
                            }
                        }
                    });
                    favorites.0.on_hover_text("Favoriete mappen").widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Favoriete mappen"));
                    let history = egui::containers::menu::MenuButton::from_button(egui::Button::new(egui::RichText::new(ph::CLOCK_COUNTER_CLOCKWISE).size(15.0)).frame(false).min_size(egui::vec2(24.0, 22.0))).ui(ui, |ui| {
                        for path in self.history(true) {
                            if ui.button(path.display().to_string()).clicked() {
                                navigate = Some(path);
                                *active = id;
                                ui.close();
                            }
                        }
                    });
                    history.0.on_hover_text("Mapgeschiedenis").widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Mapgeschiedenis"));
                    ui.add_enabled_ui(!self.forward.is_empty(), |ui| {
                        if icon_button(ui, ph::ARROW_RIGHT, "Vooruit").clicked() {
                            self.forward();
                            *active = id;
                        }
                    });
                    ui.add_enabled_ui(!self.back.is_empty(), |ui| {
                        if icon_button(ui, ph::ARROW_LEFT, "Terug").clicked() {
                            self.back();
                            *active = id;
                        }
                    });
                }
            });
        });
        ui.add_space(4.0);
        let mut badges = Vec::new();
        if self.branch {
            badges.push("Vertakkingsweergave (Ctrl+B sluit)".to_string());
        }
        if let Some(title) = &self.list_title {
            badges.push(format!("Lijst: {title} (Backspace sluit)"));
        }
        if self.only_selected {
            badges.push("Alleen geselecteerde".into());
        }
        match &self.type_filter {
            TypeFilter::All => {}
            TypeFilter::Executables => badges.push("Alleen programma's".into()),
            TypeFilter::Mask(m) => badges.push(format!("Masker: {m}")),
        }
        if !self.filter.is_empty() {
            badges.push(format!("Filter: {}", self.filter));
        }
        if !badges.is_empty() {
            ui.label(egui::RichText::new(badges.join(" · ")).small().color(ui.visuals().warn_fg_color));
        }
        if self.loading {
            // No animated spinner: a blocked filesystem must not drive continuous GPU redraws.
            ui.weak("Map lezen…").on_hover_text("Navigeren blijft mogelijk. macOS-toegang moet je zelf toestaan; geblokkeerde OS-aanroepen zijn niet direct annuleerbaar.");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self.sizes_pending {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        let visible = self.visible();
        if self.selected.is_some() {
            self.at_parent = false;
        }
        if self.selected.is_some_and(|index| !visible.contains(&index)) {
            self.selected = None;
        }
        egui::TopBottomPanel::bottom(ui.id().with(("panel-status", id)))
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 4)))
            .show_separator_line(true)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.look.status_bar {
                        let (left, right) = self.status_parts(&visible);
                        ui.label(egui::RichText::new(left).small().color(ui.visuals().weak_text_color()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(right).small().color(ui.visuals().weak_text_color()));
                        });
                    } else {
                        ui.small(format!("{} van {} items · {} geselecteerd", visible.len(), self.entries.len(), self.selected_paths().len()));
                    }
                });
            });
        if let Some(quick) = &self.quick {
            ui.colored_label(ui.visuals().hyperlink_color, format!("{} {quick}▏", ph::MAGNIFYING_GLASS)).on_hover_text("Snel zoeken · Esc sluit · ↑/↓ volgende");
        }
        match self.view {
            View::Tree => {
                if let Some(path) = self.tree.show(ui, &self.directory.clone(), self.hidden) {
                    event.other = Some(path);
                    *active = id;
                }
            }
            View::Thumbs => self.show_thumbs(ui, &visible, active, id, &mut event),
            View::Brief => self.show_brief(ui, &visible, active, id, &mut event),
            View::Full | View::QuickView => self.show_full(ui, &visible, active, id, &mut event),
        }
        // A drop on empty panel space targets the panel's own folder.
        let panel_rect = ui.min_rect();
        if event.drop.is_none()
            && ui.ctx().input(|i| i.pointer.any_released())
            && ui.rect_contains_pointer(panel_rect)
            && let Some(payload) = egui::DragAndDrop::payload::<DragPayload>(ui.ctx())
            && payload.from != id
        {
            event.drop = Some((payload.paths.clone(), self.directory.clone()));
            egui::DragAndDrop::clear_payload(ui.ctx());
        }
        if let Some(path) = self.pending_navigation.take() {
            navigate = Some(path);
        }
        if let Some(directory) = navigate {
            self.navigate(directory);
        }
        event
    }

    /// Fixed ".." row above the list; not an entry, so it can never be marked, copied or deleted.
    /// Returns true after navigating: `visible` is stale then and must not be drawn.
    fn parent_row(&mut self, ui: &mut egui::Ui, active: &mut usize, id: usize, event: &mut PanelEvent) -> bool {
        let Some(target) = self.parent_target() else { return false };
        let height = ui.text_style_height(&egui::TextStyle::Button).max(24.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let response = ui
            .interact(rect, ui.id().with("parent-row"), egui::Sense::click_and_drag())
            .on_hover_text(format!("Bovenliggende map (dubbelklik, Enter of Backspace)\n{}", target.display()));
        let selected = self.on_parent_row();
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, "Bovenliggende map"));
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(rect);
        if selected {
            painter.rect_filled(rect, 4.0, if *active == id { visuals.selection.bg_fill } else { visuals.widgets.active.weak_bg_fill });
        } else if response.hovered() {
            painter.rect_filled(rect, 4.0, visuals.widgets.inactive.weak_bg_fill);
        }
        let mut x = rect.left() + 8.0;
        if self.look.icons {
            paint_icon(&painter, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 8.0), egui::vec2(16.0, 16.0)), true, false, &visuals, false);
            x += 22.0;
        }
        painter.text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, "..", egui::TextStyle::Button.resolve(ui.style()), visuals.text_color());
        if response.clicked() {
            self.selected = None;
            self.at_parent = true;
            *active = id;
        }
        if let Some(payload) = response.dnd_release_payload::<DragPayload>() {
            event.drop = Some((payload.paths.clone(), target));
        }
        if response.double_clicked() {
            self.parent();
            return true;
        }
        false
    }

    fn show_full(&mut self, ui: &mut egui::Ui, visible: &[usize], active: &mut usize, id: usize, event: &mut PanelEvent) {
        let columns = self.column_set();
        let total = ui.available_width();
        let fixed: f32 = columns.iter().map(|c| Self::column_width(*c)).sum();
        let widths: Vec<f32> = columns
            .iter()
            .map(|c| {
                let w = Self::column_width(*c);
                if w == 0.0 { (total - fixed).max(120.0) } else { w }
            })
            .collect();
        if self.look.tab_header {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 22.0), egui::Sense::hover());
            let v = ui.visuals().clone();
            let painter = ui.painter_at(rect);
            painter.hline(rect.x_range(), rect.bottom() - 0.5, v.widgets.noninteractive.bg_stroke);
            let font = egui::TextStyle::Small.resolve(ui.style());
            let mut x = rect.left();
            for (column, width) in columns.iter().zip(&widths) {
                let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(*width, rect.height()));
                x += width;
                let sort = Sort::of(*column);
                let arrow = if self.sort == sort { if self.descending { " ▼" } else { " ▲" } } else { "" };
                let label = format!("{}{arrow}", column.label());
                let response = ui.interact(cell, ui.id().with(("head", *column as u8)), egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
                if response.hovered() {
                    painter.rect_filled(cell.shrink(1.0), 4.0, v.widgets.inactive.weak_bg_fill);
                }
                let color = if self.sort == sort { v.text_color() } else { v.weak_text_color() };
                let galley = ui.fonts_mut(|f| f.layout_no_wrap(label, font.clone(), color));
                let y = cell.center().y - galley.size().y / 2.0;
                let left = cell.left() + 8.0 + if *column == Column::Name && self.look.icons { 22.0 } else { 0.0 };
                let pos = if matches!(column, Column::Size | Column::Date) { egui::pos2(cell.right() - 2.0 - galley.size().x, y) } else { egui::pos2(left, y) };
                painter.galley(pos, galley, color);
                if response.clicked() {
                    self.set_sort(sort);
                    *active = id;
                }
            }
        }
        if self.parent_row(ui, active, id, event) {
            return;
        }
        let row_height = ui.text_style_height(&egui::TextStyle::Button).max(24.0);
        let mut scroll = egui::ScrollArea::vertical().id_salt("files").auto_shrink([false, false]);
        if self.scroll_to_selection {
            if let Some(position) = self.selected.and_then(|index| visible.iter().position(|i| *i == index)) {
                scroll = scroll.vertical_scroll_offset(reveal_offset(ui, "files", position, visible.len(), row_height));
            }
            self.scroll_to_selection = false;
        }
        scroll.show_rows(ui, row_height, visible.len(), |ui, range| {
            for row in range {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), egui::Sense::hover());
                self.row(ui, visible[row], rect, &columns, &widths, visible, row, active, id, event);
            }
        });
    }

    fn show_brief(&mut self, ui: &mut egui::Ui, visible: &[usize], active: &mut usize, id: usize, event: &mut PanelEvent) {
        if self.parent_row(ui, active, id, event) {
            return;
        }
        let row_height = ui.text_style_height(&egui::TextStyle::Button).max(20.0);
        let cell = 220.0f32;
        let per_row = ((ui.available_width() / cell).floor() as usize).max(1);
        let rows = visible.len().div_ceil(per_row);
        let width = ui.available_width() / per_row as f32;
        let mut scroll = egui::ScrollArea::vertical().id_salt("files-brief").auto_shrink([false, false]);
        if self.scroll_to_selection {
            if let Some(position) = self.selected.and_then(|index| visible.iter().position(|i| *i == index)) {
                scroll = scroll.vertical_scroll_offset(reveal_offset(ui, "files-brief", position / per_row, rows, row_height));
            }
            self.scroll_to_selection = false;
        }
        scroll.show_rows(ui, row_height, rows, |ui, range| {
            for r in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for c in 0..per_row {
                        let position = r * per_row + c;
                        let Some(&index) = visible.get(position) else { break };
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, row_height), egui::Sense::hover());
                        self.row(ui, index, rect, &[Column::Name], &[width], visible, position, active, id, event);
                    }
                });
            }
        });
    }

    fn show_thumbs(&mut self, ui: &mut egui::Ui, visible: &[usize], active: &mut usize, id: usize, event: &mut PanelEvent) {
        if self.parent_row(ui, active, id, event) {
            return;
        }
        let size = self.look.thumb_size.max(24.0);
        let label = ui.text_style_height(&egui::TextStyle::Small) + 4.0;
        let tile = egui::vec2(size + 12.0, size + label + 8.0);
        let per_row = ((ui.available_width() / tile.x).floor() as usize).max(1);
        let rows = visible.len().div_ceil(per_row);
        egui::ScrollArea::vertical()
            .id_salt("files-thumbs")
            .auto_shrink([false, false])
            .show_rows(ui, tile.y, rows, |ui, range| {
                for r in range {
                    ui.horizontal(|ui| {
                        for c in 0..per_row {
                            let position = r * per_row + c;
                            let Some(&index) = visible.get(position) else { break };
                            let (rect, _) = ui.allocate_exact_size(tile, egui::Sense::hover());
                            let entry = self.entries[index].clone();
                            let image_rect = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 4.0), egui::vec2(size, size));
                            if entry.regular && is_image(&entry.name) {
                                self.request_thumb(&entry.path, size as u32);
                            }
                            match self.thumbs.get(&entry.path) {
                                Some(Some(texture)) => {
                                    let ts = texture.size_vec2();
                                    let scale = (size / ts.x).min(size / ts.y).min(1.0);
                                    let drawn = egui::Rect::from_center_size(image_rect.center(), ts * scale);
                                    ui.painter().image(texture.id(), drawn, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                                }
                                _ => paint_icon(ui.painter(), egui::Rect::from_center_size(image_rect.center(), egui::vec2(size * 0.5, size * 0.5)), entry.directory, entry.link, ui.visuals(), false),
                            }
                            let label_rect = egui::Rect::from_min_size(egui::pos2(rect.left(), image_rect.bottom() + 2.0), egui::vec2(tile.x, label));
                            self.row(ui, index, label_rect, &[Column::Name], &[tile.x], visible, position, active, id, event);
                        }
                    });
                }
            });
        if self.thumbs.values().any(Option::is_none) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

#[derive(Clone)]
pub struct DragPayload {
    pub from: usize,
    pub paths: Vec<PathBuf>,
}

/// Smallest scroll that shows `row`. Clamped here: egui only clamps after drawing, which flickers.
fn reveal_offset(ui: &egui::Ui, salt: &str, row: usize, rows: usize, height: f32) -> f32 {
    let id = ui.make_persistent_id(egui::Id::new(salt));
    let current = egui::scroll_area::State::load(ui.ctx(), id).map_or(0.0, |state| state.offset.y);
    let (view, spacing) = (ui.available_height(), ui.spacing().item_spacing.y);
    let top = row as f32 * (height + spacing);
    let end = rows as f32 * (height + spacing) - spacing;
    current.max(top + height - view).min(top).min(end - view).max(0.0)
}

pub fn is_image(name: &str) -> bool {
    let lower = name.to_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn thumbnail(path: &Path, size: u32) -> Option<([usize; 2], Vec<u8>)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(size, size).to_rgba8();
    Some(([image.width() as usize, image.height() as usize], image.into_raw()))
}

fn free_short(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return String::new() };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut stat) } != 0 {
        return String::new();
    }
    let free = stat.f_bavail as u64 * stat.f_frsize;
    format!("{} vrij van {}", short_size(free), short_size(stat.f_blocks as u64 * stat.f_frsize))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_size_and_time_read_like_finder() {
        assert_eq!(short_size(389), "389 B");
        assert_eq!(short_size(17_975), "18 kB");
        assert_eq!(short_size(201_565_645), "201,6 MB");
        assert_eq!(short_size(6_540_910_592), "6,5 GB");
        let now = SystemTime::now();
        assert!(short_time(now).starts_with("vandaag "));
        assert!(short_time(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400 * 400)).ends_with("1971"));
    }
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
        assert!(matches!(&panel.queued.as_ref().unwrap().1, Request::Directory(p) if *p == b));
        assert!(!panel.ready());
        assert!(panel.selected_paths().is_empty());
        for generation in [old + 1, old] {
            panel
                .scan_tx
                .send(Scan { generation, result: Ok((a.clone(), vec![])), modified: None })
                .unwrap();
        }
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
        panel.tabs.push(Tab::new(temp.path().to_path_buf()));
        panel.tab_index = 1;
        panel.rename_tab("Werk".into());
        panel.set_lock(Lock::Locked, false);
        panel.descending = true;
        panel.sort = Sort::Date;
        let data = serde_json::to_vec(&panel.state()).unwrap();
        let mut restored = Panel::new(temp.path().to_path_buf());
        restored.restore(serde_json::from_slice(&data).unwrap());
        restored.wait();
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.tab_index, 1);
        assert!(restored.descending);
        assert_eq!(restored.sort, Sort::Date);
        assert_eq!(restored.tabs[1].name.as_deref(), Some("Werk"));
        assert_eq!(restored.tabs[1].lock, Lock::Locked);
        assert!(restored.selected_paths().is_empty());
        // Vernier 0.41 panel state (no new fields) still loads.
        let old: PanelState = serde_json::from_str(&format!(
            r#"{{"tabs":["{}"],"tab_index":0,"hidden":false,"sort":"Size","descending":false}}"#,
            temp.path().display()
        ))
        .unwrap();
        restored.restore(old);
        restored.wait();
        assert_eq!(restored.sort, Sort::Size);
        assert!(!restored.hidden);
        assert_eq!(restored.tabs.len(), 1);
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
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0))),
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
    fn double_click_on_parent_row_goes_up_in_every_list_view() {
        fn frame(context: &egui::Context, panel: &mut Panel, time: f64, events: Vec<egui::Event>) -> Option<egui::Pos2> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let output = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui, 0, &mut 0, &mut false);
                });
            });
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == ".." => Some(text.pos + text.galley.size() / 2.0),
                _ => None,
            })
        }
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let child = top.join("sub");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("a.txt"), "x").unwrap();
        for view in [View::Full, View::Brief, View::Thumbs] {
            let mut panel = Panel::new(child.clone());
            panel.wait();
            panel.view = view;
            let context = egui::Context::default();
            frame(&context, &mut panel, 0.0, vec![]);
            let pos = frame(&context, &mut panel, 0.1, vec![]).expect(".. row is drawn");
            assert!(panel.selected_paths().is_empty());
            for (step, pressed) in [true, false, true, false].into_iter().enumerate() {
                assert_eq!(panel.directory, child, "a single click must not navigate");
                let button = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                frame(&context, &mut panel, 0.2 + step as f64 * 0.05, vec![egui::Event::PointerMoved(pos), button]);
            }
            assert_eq!(panel.directory, top);
            panel.wait();
            assert_eq!(panel.cursor_path(), Some(child.clone()));
        }
        let mut root = Panel::new(PathBuf::from("/"));
        root.wait();
        assert!(frame(&egui::Context::default(), &mut root, 0.0, vec![]).is_none());
    }

    #[test]
    fn cursor_steps_never_draw_a_shifted_frame() {
        fn rows(context: &egui::Context, panel: &mut Panel) -> Vec<(String, f32)> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
                ..Default::default()
            };
            let output = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui, 0, &mut 0, &mut false);
                });
            });
            let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text().starts_with("rij-") && shape.clip_rect.contains(text.pos) => Some((text.galley.text().to_string(), text.pos.y)),
                _ => None,
            });
            texts.collect()
        }
        for (view, count) in [(View::Full, 5), (View::Full, 60), (View::Brief, 5), (View::Brief, 200)] {
            let temp = tempfile::tempdir().unwrap();
            for n in 0..count {
                fs::write(temp.path().join(format!("rij-{n:03}")), "x").unwrap();
            }
            let mut panel = Panel::new(temp.path().to_path_buf());
            panel.wait();
            panel.view = view;
            let context = egui::Context::default();
            rows(&context, &mut panel);
            let mut before = rows(&context, &mut panel);
            for down in std::iter::repeat_n(true, count).chain(std::iter::repeat_n(false, count - 1)) {
                panel.select_step(down);
                let first = rows(&context, &mut panel);
                assert_eq!(first, rows(&context, &mut panel), "the first frame after a step is already final");
                let cursor = panel.cursor_entry().unwrap().name.clone();
                assert!(first.iter().any(|(name, _)| *name == cursor), "{cursor} is in view");
                if before.iter().skip(1).rev().skip(1).any(|(name, _)| *name == cursor) && count == 5 {
                    assert_eq!(first, before, "a visible cursor does not scroll the list");
                }
                before = first;
            }
        }
    }

    #[test]
    fn arrow_keys_reach_parent_row_and_enter_goes_up() {
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let child = top.join("sub");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("a.txt"), "x").unwrap();
        fs::write(child.join("b.txt"), "x").unwrap();
        let mut panel = Panel::new(child.clone());
        panel.wait();
        panel.select_step(true);
        assert_eq!(panel.cursor_path(), Some(child.join("a.txt")));
        panel.select_step(false);
        panel.select_step(false);
        assert!(panel.on_parent_row(), "stays on .. instead of wrapping");
        panel.toggle_mark();
        assert!(panel.selected_paths().is_empty(), ".. can never be a file operation source");
        panel.reload_keep();
        panel.wait();
        assert!(panel.on_parent_row(), "a refresh keeps the cursor");
        panel.select_step(true);
        assert_eq!(panel.cursor_path(), Some(child.join("a.txt")));
        panel.select_step(false);
        assert!(panel.activate().is_none());
        panel.wait();
        assert_eq!(panel.directory, top);
        assert_eq!(panel.cursor_path(), Some(child.clone()));
        assert!(!panel.on_parent_row());
        // An empty folder has only the ".." row.
        let empty = child.join("leeg");
        fs::create_dir(&empty).unwrap();
        panel.navigate(empty);
        panel.wait();
        panel.select_step(true);
        panel.activate();
        panel.wait();
        assert_eq!(panel.directory, child);
        // No row in "/" and in the tree view.
        let mut root = Panel::new(PathBuf::from("/"));
        root.wait();
        root.select_step(true);
        root.select_step(false);
        assert!(root.cursor_path().is_some());
        panel.view = View::Tree;
        panel.select_step(false);
        assert!(!panel.on_parent_row() && panel.cursor_path().is_some());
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

    fn names(panel: &Panel) -> Vec<String> {
        panel.visible().into_iter().map(|i| panel.entries[i].name.clone()).collect()
    }

    #[test]
    fn date_sort_history_selection_commands_and_quick_search() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for (name, age) in [("old.txt", 300), ("new.txt", 10), ("mid.rs", 100)] {
            let path = root.join(name);
            fs::write(&path, name).unwrap();
            let time = SystemTime::now() - std::time::Duration::from_secs(age);
            fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        }
        fs::create_dir(root.join("sub")).unwrap();
        let mut panel = Panel::new(root.clone());
        panel.wait();
        panel.sort = Sort::Date;
        assert_eq!(names(&panel), ["sub", "old.txt", "mid.rs", "new.txt"]);
        panel.sort = Sort::Unsorted;
        assert_eq!(names(&panel).len(), 4);
        panel.sort = Sort::Name;
        // Selection family
        let mask = Mask::new("*.txt").unwrap();
        assert_eq!(panel.mark_where(true, |e| mask.matches(&e.name, e.directory)), 2);
        panel.invert(true, false);
        assert_eq!(panel.selected_paths(), vec![root.join("mid.rs")]);
        panel.remember_selection();
        panel.clear_marks();
        assert_eq!(panel.restore_selection(), 1);
        panel.only_selected = true;
        assert_eq!(names(&panel), ["mid.rs"]);
        panel.only_selected = false;
        panel.clear_marks();
        assert_eq!(panel.mark_names(&["NEW.TXT".into(), root.join("old.txt").display().to_string()]), 2);
        // Quick search jumps by prefix.
        assert!(panel.quick_search("mi", false, false));
        assert_eq!(panel.cursor_path().unwrap(), root.join("mid.rs"));
        assert!(!panel.quick_search("zzz", false, false));
        // History back/forward.
        panel.navigate(root.join("sub"));
        panel.wait();
        assert!(panel.back());
        panel.wait();
        assert_eq!(panel.directory, root);
        assert!(panel.forward());
        panel.wait();
        assert_eq!(panel.directory, root.join("sub"));
        assert_eq!(panel.history(true), vec![root.join("sub"), root.clone()]);
        // Branch view lists files of subfolders with relative names.
        fs::write(root.join("sub/deep.txt"), "d").unwrap();
        panel.navigate(root.clone());
        panel.wait();
        panel.toggle_branch(false);
        panel.wait();
        assert!(names(&panel).contains(&"sub/deep.txt".to_string()));
        panel.toggle_branch(false);
        panel.wait();
        assert!(!panel.branch);
        // Directory sizes
        panel.count_dir_sizes(None);
        panel.wait();
        let sub = panel.entries.iter().find(|e| e.name == "sub").unwrap().clone();
        assert_eq!(panel.size_of(&sub), Some(1));
        // Feed list
        panel.show_list("test".into(), vec![root.join("old.txt"), PathBuf::from("relative")]);
        panel.wait();
        assert_eq!(panel.count(), 1);
    }

    #[test]
    fn locked_tabs_open_new_tabs_and_reset_tabs_return_home() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir(root.join("x")).unwrap();
        let mut panel = Panel::new(root.clone());
        panel.wait();
        panel.set_lock(Lock::Locked, false);
        panel.navigate(root.join("x"));
        panel.wait();
        assert_eq!(panel.tabs.len(), 2);
        assert_eq!(panel.tabs[0].path, root);
        panel.activate_tab(0);
        panel.wait();
        panel.set_lock(Lock::Resets, false);
        panel.navigate(root.join("x"));
        panel.wait();
        assert_eq!(panel.tabs.len(), 2);
        panel.activate_tab(1);
        panel.wait();
        panel.activate_tab(0);
        panel.wait();
        assert_eq!(panel.directory, root);
        panel.new_tab(root.clone(), true);
        assert_eq!(panel.close_duplicate_tabs(), 1);
        panel.move_tab(true);
        assert_eq!(panel.tab_index, 1);
    }
}
