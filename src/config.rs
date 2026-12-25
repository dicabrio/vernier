//! User configuration for the Total Commander-style commands. Every field defaults, so
//! settings files written by Vernier 0.41 keep loading.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Column {
    Name,
    Ext,
    Size,
    Date,
    Attributes,
    Owner,
    Comment,
    Kind,
}

impl Column {
    pub const ALL: [Column; 8] = [
        Column::Name,
        Column::Ext,
        Column::Size,
        Column::Date,
        Column::Attributes,
        Column::Owner,
        Column::Comment,
        Column::Kind,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Column::Name => "Naam",
            Column::Ext => "Ext",
            Column::Size => "Grootte",
            Column::Date => "Datum",
            Column::Attributes => "Attributen",
            Column::Owner => "Eigenaar",
            Column::Comment => "Commentaar",
            Column::Kind => "Soort",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct ColumnSet {
    pub name: String,
    pub columns: Vec<Column>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct ColorRule {
    pub mask: String,
    pub color: [u8; 3],
}

impl Default for ViewMode {
    fn default() -> Self {
        Self { name: String::new(), columns: usize::MAX, colors: true, icons: true, auto_path: String::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ViewMode {
    pub name: String,
    /// Index into `column_sets`; `usize::MAX` keeps the panel's current columns.
    pub columns: usize,
    pub colors: bool,
    pub icons: bool,
    /// Wildcard mask on the full directory path for automatic switching; empty = manual only.
    pub auto_path: String,
}

/// A button-bar, user-menu or hotkey target: an internal `cm_*`/parameter command or a shell command.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Button {
    pub label: String,
    pub command: String,
    pub params: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct Hotkey {
    pub key: String,
    pub command: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Association {
    pub mask: String,
    /// Shell command template; `%P` = full path, `%N` = name, `%D` = directory. Empty = macOS default app.
    pub open: String,
    pub view: String,
    pub edit: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct StoredSearch {
    pub name: String,
    pub root: PathBuf,
    pub pattern: String,
    pub wildcard: bool,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct StoredSync {
    pub name: String,
    pub left: PathBuf,
    pub right: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct StoredRename {
    pub name: String,
    pub find: String,
    pub replace: String,
    pub prefix: String,
    pub number: bool,
    pub regex: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    // Layout (cm_Vis*)
    pub button_bar: bool,
    pub button_bar2: bool,
    pub drive_buttons: bool,
    pub two_drive_bars: bool,
    pub flat_buttons: bool,
    pub flat_interface: bool,
    pub drive_combo: bool,
    pub cur_dir: bool,
    pub breadcrumbs: bool,
    pub tab_header: bool,
    pub status_bar: bool,
    pub command_line: bool,
    pub key_buttons: bool,
    pub dir_tabs: bool,
    pub hist_hot_buttons: bool,
    pub vertical: bool,
    pub split: f32,
    /// 0 = none, 1 = one shared tree, 2 = one tree per panel.
    pub separate_tree: u8,
    // Display
    pub dark: bool,
    pub zoom: f32,
    pub icons: bool,
    pub overlay_icons: bool,
    pub colors_on: bool,
    pub tooltips: bool,
    pub ignore_on: bool,
    pub watch: bool,
    pub thumb_size: f32,
    pub language_en: bool,
    // Operation
    pub select_folders: bool,
    pub quick_search_letters: bool,
    pub quick_search_contains: bool,
    pub quick_filter: bool,
    pub history_limit: usize,
    pub log: bool,
    pub log_file: PathBuf,
    pub confirm_exit: bool,
    pub check_updates: bool,
    /// Unix time of the last automatic update check.
    pub update_checked: u64,
    pub save_window: bool,
    pub window: Option<[f32; 4]>,
    pub sync_change_dir: bool,
    pub auto_view_modes: bool,
    // Tools
    pub ext_viewer: String,
    pub ext_editor: String,
    pub ext_diff: String,
    pub use_ext_viewer: bool,
    pub use_ext_editor: bool,
    pub use_ext_diff: bool,
    pub packer: String,
    pub ftp_ascii_ext: String,
    pub text_ext: String,
    /// Index into `encoding::ZIP_NAME_CHOICES` for ZIP names without the UTF-8 flag.
    pub zip_names: usize,
    // Collections
    pub buttons: Vec<Button>,
    pub buttons2: Vec<Button>,
    pub hotkeys: Vec<Hotkey>,
    pub user_menu: Vec<Button>,
    pub associations: Vec<Association>,
    pub colors: Vec<ColorRule>,
    pub ignore: Vec<String>,
    pub column_sets: Vec<ColumnSet>,
    pub view_modes: Vec<ViewMode>,
    pub cmd_history: Vec<String>,
    pub searches: Vec<StoredSearch>,
    pub syncs: Vec<StoredSync>,
    pub renames: Vec<StoredRename>,
}

fn button(command: &str, label: &str) -> Button {
    Button {
        label: label.into(),
        command: command.into(),
        params: String::new(),
    }
}

/// The DEFAULT.BAR / VERTICAL.BAR command sets shipped with Total Commander 11.58.
pub fn default_buttons() -> Vec<Button> {
    [
        ("cm_Copy", "Kopiëren"),
        ("cm_RenMov", "Verplaatsen"),
        ("cm_MkDir", "Nieuwe map"),
        ("cm_Delete", "Prullenmand"),
        ("", ""),
        ("cm_PackFiles", "Inpakken"),
        ("cm_UnpackFiles", "Uitpakken"),
        ("", ""),
        ("cm_SearchFor", "Zoeken"),
        ("cm_MultiRenameFiles", "Meervoudig hernoemen"),
        ("cm_FileSync", "Mappen synchroniseren"),
        ("cm_FtpConnect", "FTP verbinden"),
        ("cm_ExecuteDOS", "Terminal"),
        ("", ""),
        ("cm_SrcShort", "Korte weergave"),
        ("cm_SrcLong", "Volledige weergave"),
        ("cm_SrcThumbs", "Miniaturen"),
        ("cm_SwitchSeparateTree", "Mappenboom"),
    ]
    .into_iter()
    .map(|(command, label)| button(command, label))
    .collect()
}

pub fn default_buttons2() -> Vec<Button> {
    [
        ("cm_List", "Bekijk"),
        ("cm_Edit", "Bewerk"),
        ("cm_Copy", "Kopieer"),
        ("cm_RenMov", "Verplaats"),
        ("cm_PackFiles", "Inpak"),
        ("cm_MkDir", "Map"),
    ]
    .into_iter()
    .map(|(command, label)| button(command, label))
    .collect()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            button_bar: true,
            button_bar2: false,
            drive_buttons: false,
            two_drive_bars: true,
            flat_buttons: false,
            flat_interface: false,
            drive_combo: true,
            cur_dir: false,
            breadcrumbs: true,
            tab_header: true,
            status_bar: true,
            command_line: true,
            key_buttons: true,
            dir_tabs: true,
            hist_hot_buttons: true,
            vertical: false,
            split: 0.5,
            separate_tree: 0,
            dark: true,
            zoom: 1.0,
            icons: true,
            overlay_icons: true,
            colors_on: true,
            tooltips: true,
            ignore_on: false,
            watch: true,
            thumb_size: 96.0,
            language_en: false,
            select_folders: true,
            quick_search_letters: true,
            quick_search_contains: false,
            quick_filter: false,
            history_limit: 50,
            log: false,
            log_file: PathBuf::new(),
            confirm_exit: false,
            check_updates: true,
            update_checked: 0,
            save_window: true,
            window: None,
            sync_change_dir: false,
            auto_view_modes: true,
            ext_viewer: "open -a TextEdit %P".into(),
            ext_editor: "open -a TextEdit %P".into(),
            ext_diff: "opendiff %1 %2".into(),
            use_ext_viewer: false,
            use_ext_editor: false,
            use_ext_diff: false,
            packer: "zip".into(),
            ftp_ascii_ext: "txt htm html css js xml csv ini sh bat".into(),
            text_ext: "txt md rs toml json xml html css js py sh c h cpp ini log csv".into(),
            zip_names: 0,
            buttons: default_buttons(),
            buttons2: default_buttons2(),
            hotkeys: vec![],
            user_menu: vec![button("cm_ExecuteDOS", "Terminal in huidige map")],
            associations: vec![],
            colors: vec![
                ColorRule {
                    mask: "*.zip *.tar *.tgz *.gz *.7z *.rar *.bz2 *.xz".into(),
                    color: [230, 160, 60],
                },
                ColorRule {
                    mask: "*.png *.jpg *.jpeg *.gif *.webp *.bmp *.heic".into(),
                    color: [120, 190, 240],
                },
                ColorRule {
                    mask: "*.app *.command *.sh".into(),
                    color: [120, 220, 120],
                },
            ],
            ignore: vec![".DS_Store".into(), ".localized".into()],
            column_sets: vec![
                ColumnSet {
                    name: "Standaard".into(),
                    columns: vec![Column::Name, Column::Ext, Column::Size, Column::Date],
                },
                ColumnSet {
                    name: "Rechten".into(),
                    columns: vec![
                        Column::Name,
                        Column::Size,
                        Column::Attributes,
                        Column::Owner,
                        Column::Date,
                    ],
                },
                ColumnSet {
                    name: "Commentaar".into(),
                    columns: vec![Column::Name, Column::Size, Column::Comment],
                },
            ],
            view_modes: vec![
                ViewMode {
                    name: "Foto's".into(),
                    columns: usize::MAX,
                    colors: true,
                    icons: true,
                    auto_path: "*/Pictures*".into(),
                },
                ViewMode {
                    name: "Sober".into(),
                    columns: 0,
                    colors: false,
                    icons: false,
                    auto_path: String::new(),
                },
            ],
            cmd_history: vec![],
            searches: vec![],
            syncs: vec![],
            renames: vec![],
        }
    }
}

impl Config {
    /// Clamp values that would make the UI unusable after a hand-edited settings file.
    pub fn sanitize(&mut self) {
        self.split = self.split.clamp(0.0, 1.0);
        self.zoom = self.zoom.clamp(0.5, 3.0);
        self.thumb_size = self.thumb_size.clamp(24.0, 256.0);
        self.history_limit = self.history_limit.clamp(1, 500);
        self.cmd_history.truncate(200);
        for list in [&mut self.buttons, &mut self.buttons2, &mut self.user_menu] {
            list.truncate(200);
        }
        if self.column_sets.is_empty() {
            self.column_sets = Config::default().column_sets;
        }
        for set in &mut self.column_sets {
            if !set.columns.contains(&Column::Name) {
                set.columns.insert(0, Column::Name);
            }
        }
    }
}

/// Parse a Total Commander `.BAR` file (`[Buttonbar]`, `cmdN=`, `menuN=`, `paramN=`).
pub fn parse_bar(text: &str) -> Vec<Button> {
    let mut buttons = std::collections::BTreeMap::<usize, Button>::new();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let key = key.to_ascii_lowercase();
        let (field, number) = key.split_at(key.find(|c: char| c.is_ascii_digit()).unwrap_or(key.len()));
        let Ok(number) = number.parse::<usize>() else {
            continue;
        };
        let entry = buttons.entry(number).or_default();
        match field {
            "cmd" => entry.command = value.trim().into(),
            "menu" => entry.label = value.trim().into(),
            "param" => entry.params = value.trim().into(),
            _ => {}
        }
    }
    buttons
        .into_values()
        .filter(|b| !b.command.is_empty() && b.command != "-2")
        .map(|mut b| {
            if b.label.is_empty() {
                b.label = b.command.trim_start_matches("cm_").to_string();
            }
            b
        })
        .collect()
}

/// Serialise buttons back to a TC-compatible `.BAR` file.
pub fn write_bar(buttons: &[Button]) -> String {
    let mut text = format!("[Buttonbar]\nButtoncount={}\n", buttons.len());
    for (index, b) in buttons.iter().enumerate() {
        let n = index + 1;
        text.push_str(&format!("button{n}=\ncmd{n}={}\nmenu{n}={}\n", b.command, b.label));
        if !b.params.is_empty() {
            text.push_str(&format!("param{n}={}\n", b.params));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_shape_and_partial_config_load_with_defaults() {
        let config: Config = serde_json::from_str(r#"{"dark":false,"buttons":[{"command":"cm_Copy"}]}"#).unwrap();
        assert!(!config.dark);
        assert_eq!(config.buttons[0].command, "cm_Copy");
        assert!(config.button_bar);
        let mut wild: Config = serde_json::from_str(r#"{"zoom":99,"column_sets":[{"name":"x","columns":["Size"]}]}"#).unwrap();
        wild.sanitize();
        assert_eq!(wild.zoom, 3.0);
        assert_eq!(wild.column_sets[0].columns[0], Column::Name);
    }

    #[test]
    fn tc_bar_files_roundtrip() {
        let tc = "[Buttonbar]\r\nButtoncount=3\r\nbutton1=wcmicons.dll\r\ncmd1=cm_Rereadsource\r\nbutton2=\r\nbutton3=x\r\ncmd3=notepad.exe\r\nmenu3=Notepad\r\nparam3=%P\r\n";
        let buttons = parse_bar(tc);
        assert_eq!(buttons.len(), 2);
        assert_eq!(buttons[0].command, "cm_Rereadsource");
        assert_eq!(buttons[1].label, "Notepad");
        assert_eq!(buttons[1].params, "%P");
        assert_eq!(parse_bar(&write_bar(&buttons)), buttons);
    }
}
