//! Total Commander 11.58 internal commands (`cm_*` from TOTALCMD.INC) and parameter commands,
//! mapped onto Vernier operations. Button bars, hotkeys, the command line, the command browser
//! and the main menu all run commands by name through [`parse`].
use crate::panel::{Lock, Sort, View};

pub const INC: &str = include_str!("../tc/TOTALCMD.INC");

/// `(name, id, English description)` for every `cm_*` command in TOTALCMD.INC.
pub fn catalog() -> Vec<(&'static str, i32, &'static str)> {
    INC.lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            let (name, rest) = line.split_once('=')?;
            if !name.starts_with("cm_") {
                return None;
            }
            let (id, help) = rest.split_once(';').unwrap_or((rest, ""));
            Some((name, id.trim().parse().ok()?, help))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Source,
    Target,
    Left,
    Right,
}

impl Side {
    pub fn index(self, active: usize) -> usize {
        match self {
            Side::Source => active,
            Side::Target => 1 - active,
            Side::Left => 0,
            Side::Right => 1,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SideOp {
    View(View),
    Comments,
    HideQuickView,
    Execs,
    AllFiles,
    UserSpec,
    UserDef,
    Sort(Sort),
    NegOrder,
    OpenDrives,
    CustomViewMenu,
    PathFocus,
    ViewModeList,
    DirBranch(bool),
    ActivateTab(usize),
    SortByCol(usize),
    CustomView(usize),
    NextCustomView(bool),
    ViewMode(usize),
    TabsList,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Names {
    Name,
    Full,
    Net,
    PathOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Special {
    Desktop,
    Computer,
    Settings,
    Fonts,
    Network,
    Printers,
    Trash,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flag {
    ButtonBar,
    ButtonBar2,
    DriveButtons,
    TwoDriveButtons,
    FlatDriveButtons,
    FlatInterface,
    DriveCombo,
    CurDir,
    BreadCrumbs,
    TabHeader,
    StatusBar,
    CmdLine,
    KeyButtons,
    DirTabs,
    HistHotButtons,
    OverlayIcons,
    WatchDirs,
    IgnoreList,
    ColorsByType,
    FileTips,
    Vertical,
    AutoViewModes,
    SyncChangeDir,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Left,
    Right,
    Source,
    Target,
    CmdLine,
    ButtonBar,
    Tree(Side),
    MainMenu,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Layout,
    Display,
    Icons,
    Font,
    Colors,
    Tabs,
    Columns,
    ViewModes,
    Language,
    Operation,
    Viewer,
    Copy,
    Refresh,
    QuickSearch,
    Ftp,
    Plugins,
    Thumbnails,
    Log,
    Ignore,
    History,
    Packer,
    Confirmation,
    SavePos,
    Buttons,
    Hotkeys,
    UserMenu,
    Associations,
}

/// What a selection command applies to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Both,
    Files,
    Folders,
    Configured,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Same {
    Ext,
    Name,
    NameExt,
    Path,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Side(Side, SideOp),
    // File operations
    List { multi: bool, plugins: bool },
    ListExternal,
    Edit,
    EditNewFile,
    EditFileMenu,
    Copy,
    CopySamePanel,
    MkDir { other: bool },
    RenMov,
    Delete,
    TestArchive,
    PackFiles { moving: bool },
    UnpackFiles,
    RenameOnly,
    Properties,
    ModernShare,
    CreateShortcut,
    Return,
    OpenAsUser,
    Split,
    Combine,
    Encode,
    Decode,
    CrcCreate,
    CrcCheck,
    SetAttrib,
    // Configuration
    Config(Page),
    SaveSettings,
    EditIni,
    SaveDirHistory,
    // Network
    NetConnect,
    NetDisconnect,
    NetShare(bool),
    AdministerServer,
    ShowFileUser,
    // Misc
    GetFileSpace,
    VolumeId,
    VersionInfo,
    ExecuteDos,
    CompareDirs { subdirs: bool },
    ContextMenu,
    DriveContextMenu,
    ContextMenuInternal,
    EditComment,
    Focus(Focus),
    CountDirContent,
    UnloadPlugins,
    Exchange,
    MatchSrc,
    ReloadThumbs { selected: bool },
    ReloadIcons,
    // Print
    PrintDir { sub: bool },
    PrintFile,
    // Mark
    SelectGroup { mark: bool, what: What, preload_ext: bool },
    SelectAll { mark: bool, what: What },
    Invert(What),
    SelectSame { mark: bool, same: Same },
    RestoreSelection,
    SaveSelection,
    SaveSelectionToFile { utf16: bool },
    SaveDetailsToFile { header: bool, utf16: bool },
    LoadSelectionFromFile,
    LoadSelectionFromClip,
    MarkCursor(Option<bool>),
    // Security
    Permissions,
    Owner,
    // Clipboard
    CutToClipboard,
    CopyToClipboard,
    Paste,
    CopyNames(Names),
    CopyPathOf(Side),
    CopyDetails { header: bool, names: Names },
    // FTP
    FtpConnect,
    FtpNew,
    FtpDisconnect,
    FtpHidden,
    FtpAbort,
    FtpResume,
    FtpMode,
    FtpAddToList,
    FtpDownloadList,
    // Navigation
    Back,
    Forward,
    History { thin: bool },
    Hotlist,
    Root,
    Parent,
    GoToDir,
    Open(Special),
    CdTree,
    TransferDir(Side),
    EditPath,
    GoTo(&'static str),
    NextDrive(bool),
    Drive(char),
    DriveByIndex,
    // Help & window
    HelpIndex,
    Keyboard,
    Register,
    Homepage,
    CheckUpdates,
    About,
    Exit,
    Minimize,
    Maximize,
    RestoreWindow,
    // Command line
    ClearCmd,
    NextCmd,
    PrevCmd,
    AddToCmd { path: bool, name: bool },
    CmdHistory,
    // Tools
    MultiRename,
    SysInfo,
    TransferManager,
    Search { cursor_dir: bool },
    SearchStandalone,
    FileSync,
    Associate,
    InternalAssociate,
    CompareFiles { internal: bool },
    CommandBrowser,
    SeparateQuickView,
    UpdateQuickView,
    // View
    Toggle(Flag),
    ShowHint,
    QuickSearch(Option<bool>),
    RereadSource,
    ShowOnlySelected,
    SwitchHidden { dot: bool, system: bool },
    SwitchDirSort,
    Separator(u8),
    SeparateTree(Option<u8>),
    ToggleSeparateTree(u8),
    ArchiveEncoding,
    DarkMode(Option<bool>),
    Zoom(bool),
    UserMenu(usize),
    // Tabs
    NewTab { background: bool, other: bool },
    OpenDirInTab { other: bool },
    CycleTab(bool),
    MoveTab(bool),
    CloseTab,
    CloseAllTabs,
    CloseDuplicateTabs,
    TabMenu,
    RenameTab,
    ToggleLock(Lock),
    SetLock { lock: Lock, all: bool },
    ExchangeTabs,
    GoToLockedDir,
    // Custom columns / on-demand fields
    LoadOnDemand { selected: bool },
    StopOnDemand,
}

/// Commands that have no macOS counterpart, with the reason shown to the user.
pub const NOT_APPLICABLE: &[(&str, &str)] = &[
    ("cm_DirectCableConnect", "Parallelle-/USB-kabelverbinding tussen pc's bestaat niet op macOS; gebruik Netwerk → Verbinden (SMB) of FTP/SFTP."),
    ("cm_NTinstallDriver", "Windows-parallellepoortdriver; niet van toepassing op macOS."),
    ("cm_NTremoveDriver", "Windows-parallellepoortdriver; niet van toepassing op macOS."),
    ("cm_EditAuditInfo", "NTFS-auditing per bestand bestaat niet op macOS (OpenBSM-audit is systeembreed)."),
    ("cm_SwitchX64Redirection", "64-bit Windows system32-omleiding bestaat niet op macOS."),
    ("cm_Switch83Names", "macOS kent geen 8.3-korte namen."),
    ("cm_SwitchLongNames", "macOS kent geen 8.3-korte namen; namen zijn altijd lang."),
    ("cm_VisXPthemeBackground", "Windows XP-themaachtergrond; niet van toepassing."),
    ("cm_ShowRemoteMenu", "Windows Media Center-afstandsbediening; niet van toepassing op macOS."),
];

fn number(text: &str) -> Option<usize> {
    text.parse().ok()
}

fn side_op(base: &str) -> Option<SideOp> {
    use SideOp::*;
    Some(match base {
        "comments" => Comments,
        "short" => View(crate::panel::View::Brief),
        "long" => View(crate::panel::View::Full),
        "tree" => View(crate::panel::View::Tree),
        "quickview" | "quickinternalonly" => View(crate::panel::View::QuickView),
        "thumbs" => View(crate::panel::View::Thumbs),
        "hidequickview" => HideQuickView,
        "execs" => Execs,
        "allfiles" => AllFiles,
        "userspec" => UserSpec,
        "userdef" => UserDef,
        "byname" => Sort(crate::panel::Sort::Name),
        "byext" => Sort(crate::panel::Sort::Extension),
        "bysize" => Sort(crate::panel::Sort::Size),
        "bydatetime" => Sort(crate::panel::Sort::Date),
        "unsorted" => Sort(crate::panel::Sort::Unsorted),
        "negorder" => NegOrder,
        "opendrives" => OpenDrives,
        "customviewmenu" => CustomViewMenu,
        "pathfocus" => PathFocus,
        "viewmodelist" => ViewModeList,
        "dirbranch" => DirBranch(false),
        "dirbranchsel" => DirBranch(true),
        "nextcustomview" => NextCustomView(true),
        "prevcustomview" => NextCustomView(false),
        "switchtothiscustomview" => CustomView(0),
        "tabslist" => TabsList,
        _ => {
            if let Some(n) = base.strip_prefix("activatetab").and_then(number) {
                ActivateTab(n)
            } else if let Some(n) = base.strip_prefix("sortbycol").and_then(number) {
                SortByCol(n)
            } else if let Some(n) = base.strip_prefix("customview").and_then(number) {
                CustomView(n)
            } else if let Some(n) = base.strip_prefix("viewmode").and_then(number) {
                ViewMode(n)
            } else {
                return None;
            }
        }
    })
}

/// Resolve a `cm_*` name (case-insensitive, with or without `cm_`).
pub fn parse(name: &str) -> Option<Op> {
    let lower = name.trim().to_ascii_lowercase();
    let base = lower.strip_prefix("cm_").unwrap_or(&lower);
    for (prefix, side) in [
        ("src", self::Side::Source),
        ("trg", self::Side::Target),
        ("left", self::Side::Left),
        ("right", self::Side::Right),
    ] {
        if let Some(rest) = base.strip_prefix(prefix)
            && let Some(op) = side_op(rest)
        {
            return Some(Op::Side(side, op));
        }
    }
    use Op::*;
    Some(match base {
        "list" | "listinternalonly" | "listonly" => List { multi: false, plugins: base != "listinternalonly" },
        "listinternalmulti" | "listmulti" => List { multi: true, plugins: base == "listmulti" },
        "listexternal" => ListExternal,
        "edit" | "editexistingfile" => Edit,
        "editnewfile" => EditNewFile,
        "editfilemenu" => EditFileMenu,
        "copy" | "copyotherpanel" => Copy,
        "copysamepanel" => CopySamePanel,
        "renmov" | "moveonly" => RenMov,
        "mkdir" => MkDir { other: false },
        "mkdirother" => MkDir { other: true },
        "delete" => Delete,
        "testarchive" => TestArchive,
        "packfiles" | "copytoarchive" => PackFiles { moving: false },
        "movetoarchive" => PackFiles { moving: true },
        "unpackfiles" => UnpackFiles,
        "renameonly" | "renamesinglefile" => RenameOnly,
        "properties" => Properties,
        "modernshare" => ModernShare,
        "createshortcut" => CreateShortcut,
        "return" => Return,
        "openasuser" => OpenAsUser,
        "split" => Split,
        "combine" => Combine,
        "encode" => Encode,
        "decode" => Decode,
        "crccreate" => CrcCreate,
        "crccheck" => CrcCheck,
        "setattrib" => SetAttrib,
        "config" | "layoutconfig" => Config(Page::Layout),
        "displayconfig" => Config(Page::Display),
        "iconconfig" => Config(Page::Icons),
        "fontconfig" => Config(Page::Font),
        "colorconfig" => Config(Page::Colors),
        "conftabchange" | "dirtabsconfig" => Config(Page::Tabs),
        "customcolumnconfig" | "customcolumndlg" => Config(Page::Columns),
        "configviewmodes" | "configviewmodeswitch" => Config(Page::ViewModes),
        "languageconfig" => Config(Page::Language),
        "config2" => Config(Page::Operation),
        "editconfig" | "configlister" => Config(Page::Viewer),
        "copyconfig" => Config(Page::Copy),
        "refreshconfig" => Config(Page::Refresh),
        "quicksearchconfig" => Config(Page::QuickSearch),
        "ftpconfig" => Config(Page::Ftp),
        "pluginsconfig" => Config(Page::Plugins),
        "thumbnailsconfig" => Config(Page::Thumbnails),
        "logconfig" => Config(Page::Log),
        "ignoreconfig" => Config(Page::Ignore),
        "historyconfig" => Config(Page::History),
        "packerconfig" | "zippackerconfig" | "7zippackerconfig" => Config(Page::Packer),
        "confirmation" => Config(Page::Confirmation),
        "configsavepos" => Config(Page::SavePos),
        "buttonconfig" | "buttonconfig2" => Config(Page::Buttons),
        "changestartmenu" => Config(Page::UserMenu),
        "configsavesettings" => SaveSettings,
        "configchangeinifiles" => EditIni,
        "configsavedirhistory" => SaveDirHistory,
        "netconnect" => NetConnect,
        "netdisconnect" => NetDisconnect,
        "netsharedir" => NetShare(true),
        "netunsharedir" => NetShare(false),
        "administerserver" => AdministerServer,
        "showfileuser" => ShowFileUser,
        "getfilespace" => GetFileSpace,
        "volumeid" => VolumeId,
        "versioninfo" => VersionInfo,
        "executedos" => ExecuteDos,
        "comparedirs" | "dirmatch" => CompareDirs { subdirs: false },
        "comparedirswithsubdirs" => CompareDirs { subdirs: true },
        "contextmenu" => ContextMenu,
        "drivecontextmenu" => DriveContextMenu,
        "contextmenuinternal" | "contextmenuinternalcursor" => ContextMenuInternal,
        "syncchangedir" => Toggle(Flag::SyncChangeDir),
        "editcomment" => EditComment,
        "focusleft" => Focus(self::Focus::Left),
        "focusright" => Focus(self::Focus::Right),
        "focussrc" => Focus(self::Focus::Source),
        "focustrg" => Focus(self::Focus::Target),
        "focuscmdline" => Focus(self::Focus::CmdLine),
        "focusbuttonbar" | "focusbuttonbarvertical" => Focus(self::Focus::ButtonBar),
        "focuslefttree" => Focus(self::Focus::Tree(self::Side::Left)),
        "focusrighttree" => Focus(self::Focus::Tree(self::Side::Right)),
        "focussrctree" => Focus(self::Focus::Tree(self::Side::Source)),
        "focustrgtree" => Focus(self::Focus::Tree(self::Side::Target)),
        "focusmainmenu" => Focus(self::Focus::MainMenu),
        "countdircontent" => CountDirContent,
        "unloadplugins" => UnloadPlugins,
        "exchange" => Exchange,
        "matchsrc" => MatchSrc,
        "reloadselthumbs" => ReloadThumbs { selected: true },
        "reloadbaricons" | "reloadfileicons" => ReloadIcons,
        "printdir" => PrintDir { sub: false },
        "printdirsub" => PrintDir { sub: true },
        "printfile" => PrintFile,
        "spreadselection" => SelectGroup { mark: true, what: What::Configured, preload_ext: false },
        "spreadselectioncurrentext" => SelectGroup { mark: true, what: What::Configured, preload_ext: true },
        "selectboth" => SelectGroup { mark: true, what: What::Both, preload_ext: false },
        "selectfiles" => SelectGroup { mark: true, what: What::Files, preload_ext: false },
        "selectfolders" => SelectGroup { mark: true, what: What::Folders, preload_ext: false },
        "shrinkselection" => SelectGroup { mark: false, what: What::Both, preload_ext: false },
        "shrinkselectioncurrentext" => SelectGroup { mark: false, what: What::Both, preload_ext: true },
        "clearfiles" => SelectGroup { mark: false, what: What::Files, preload_ext: false },
        "clearfolders" => SelectGroup { mark: false, what: What::Folders, preload_ext: false },
        "clearselcfg" => SelectGroup { mark: false, what: What::Configured, preload_ext: false },
        "selectall" => SelectAll { mark: true, what: What::Configured },
        "selectallboth" => SelectAll { mark: true, what: What::Both },
        "selectallfiles" => SelectAll { mark: true, what: What::Files },
        "selectallfolders" => SelectAll { mark: true, what: What::Folders },
        "clearall" => SelectAll { mark: false, what: What::Both },
        "clearallfiles" => SelectAll { mark: false, what: What::Files },
        "clearallfolders" => SelectAll { mark: false, what: What::Folders },
        "clearallcfg" => SelectAll { mark: false, what: What::Configured },
        "exchangeselection" => Invert(What::Configured),
        "exchangeselboth" => Invert(What::Both),
        "exchangeselfiles" => Invert(What::Files),
        "exchangeselfolders" => Invert(What::Folders),
        "selectcurrentextension" => SelectSame { mark: true, same: Same::Ext },
        "unselectcurrentextension" => SelectSame { mark: false, same: Same::Ext },
        "selectcurrentname" => SelectSame { mark: true, same: Same::Name },
        "unselectcurrentname" => SelectSame { mark: false, same: Same::Name },
        "selectcurrentnameext" => SelectSame { mark: true, same: Same::NameExt },
        "unselectcurrentnameext" => SelectSame { mark: false, same: Same::NameExt },
        "selectcurrentpath" => SelectSame { mark: true, same: Same::Path },
        "unselectcurrentpath" => SelectSame { mark: false, same: Same::Path },
        "restoreselection" => RestoreSelection,
        "saveselection" => SaveSelection,
        "saveselectiontofile" | "saveselectiontofilea" => SaveSelectionToFile { utf16: false },
        "saveselectiontofilew" => SaveSelectionToFile { utf16: true },
        "savedetailstofile" | "savedetailstofilea" => SaveDetailsToFile { header: false, utf16: false },
        "savedetailstofilew" => SaveDetailsToFile { header: false, utf16: true },
        "savehdrdetailstofile" | "savehdrdetailstofilea" => SaveDetailsToFile { header: true, utf16: false },
        "savehdrdetailstofilew" => SaveDetailsToFile { header: true, utf16: true },
        "loadselectionfromfile" => LoadSelectionFromFile,
        "loadselectionfromclip" => LoadSelectionFromClip,
        "select" => MarkCursor(Some(true)),
        "unselect" => MarkCursor(Some(false)),
        "reverse" => MarkCursor(None),
        "editpermissioninfo" => Permissions,
        "editownerinfo" => Owner,
        "cuttoclipboard" => CutToClipboard,
        "copytoclipboard" => CopyToClipboard,
        "pastefromclipboard" => Paste,
        "copynamestoclip" => CopyNames(Names::Name),
        "copyfullnamestoclip" => CopyNames(Names::Full),
        "copynetnamestoclip" => CopyNames(Names::Net),
        "copypathoffilestoclip" => CopyNames(Names::PathOnly),
        "copysrcpathtoclip" => CopyPathOf(self::Side::Source),
        "copytrgpathtoclip" => CopyPathOf(self::Side::Target),
        "copyfiledetailstoclip" => CopyDetails { header: false, names: Names::Name },
        "copyfpfiledetailstoclip" => CopyDetails { header: false, names: Names::Full },
        "copynetfiledetailstoclip" => CopyDetails { header: false, names: Names::Net },
        "copyhdrfiledetailstoclip" => CopyDetails { header: true, names: Names::Name },
        "copyhdrfpfiledetailstoclip" => CopyDetails { header: true, names: Names::Full },
        "copyhdrnetfiledetailstoclip" => CopyDetails { header: true, names: Names::Net },
        "ftpconnect" => FtpConnect,
        "ftpnew" => FtpNew,
        "ftpdisconnect" => FtpDisconnect,
        "ftphiddenfiles" => FtpHidden,
        "ftpabort" => FtpAbort,
        "ftpresumedownload" => FtpResume,
        "ftpselecttransfermode" => FtpMode,
        "ftpaddtolist" => FtpAddToList,
        "ftpdownloadlist" => FtpDownloadList,
        "gotopreviousdir" | "gotopreviouslocaldir" => Back,
        "gotonextdir" | "gotonextlocaldir" => Forward,
        "directoryhistory" => History { thin: true },
        "directoryhistorynothinning" => History { thin: false },
        "directoryhotlist" => Hotlist,
        "gotoroot" => Root,
        "gotoparent" => Parent,
        "gotodir" => GoToDir,
        "opendesktop" => Open(Special::Desktop),
        "opendrives" => Open(Special::Computer),
        "opencontrols" => Open(Special::Settings),
        "openfonts" => Open(Special::Fonts),
        "opennetwork" => Open(Special::Network),
        "openprinters" => Open(Special::Printers),
        "openrecycled" => Open(Special::Trash),
        "cdtree" => CdTree,
        "transferleft" => TransferDir(self::Side::Left),
        "transferright" => TransferDir(self::Side::Right),
        "editpath" => EditPath,
        "gotofirstentry" => GoTo("first"),
        "gotofirstfile" => GoTo("first_file"),
        "gotolast" => GoTo("last"),
        "gotonext" => GoTo("next"),
        "gotoprev" => GoTo("prev"),
        "gotonextselected" => GoTo("next_selected"),
        "gotoprevselected" => GoTo("prev_selected"),
        "gotonextdrive" => NextDrive(true),
        "gotopreviousdrive" => NextDrive(false),
        "opendrivebyindex" => DriveByIndex,
        "helpindex" => HelpIndex,
        "keyboard" => Keyboard,
        "register" => Register,
        "visithomepage" => Homepage,
        "checkforupdates" => CheckUpdates,
        "about" => About,
        "exit" => Exit,
        "minimize" => Minimize,
        "maximize" => Maximize,
        "restore" => RestoreWindow,
        "clearcmdline" => ClearCmd,
        "nextcommand" => NextCmd,
        "prevcommand" => PrevCmd,
        "addpathtocmdline" => AddToCmd { path: true, name: false },
        "addfilenametocmdline" => AddToCmd { path: false, name: true },
        "addpathandfilenametocmdline" => AddToCmd { path: true, name: true },
        "showcmdlinehistory" => CmdHistory,
        "multirenamefiles" => MultiRename,
        "sysinfo" => SysInfo,
        "opentransfermanager" => TransferManager,
        "searchfor" => Search { cursor_dir: false },
        "searchforincurdir" => Search { cursor_dir: true },
        "searchstandalone" => SearchStandalone,
        "filesync" => FileSync,
        "associate" => Associate,
        "internalassociate" => InternalAssociate,
        "comparefilesbycontent" => CompareFiles { internal: false },
        "intcomparefilesbycontent" => CompareFiles { internal: true },
        "commandbrowser" => CommandBrowser,
        "separatequickview" | "separatequickinternalonly" => SeparateQuickView,
        "updatequickview" => UpdateQuickView,
        "visbuttonbar" => Toggle(Flag::ButtonBar),
        "visbuttonbar2" => Toggle(Flag::ButtonBar2),
        "visdrivebuttons" => Toggle(Flag::DriveButtons),
        "vistwodrivebuttons" => Toggle(Flag::TwoDriveButtons),
        "visflatdrivebuttons" => Toggle(Flag::FlatDriveButtons),
        "visflatinterface" => Toggle(Flag::FlatInterface),
        "visdrivecombo" => Toggle(Flag::DriveCombo),
        "viscurdir" => Toggle(Flag::CurDir),
        "visbreadcrumbs" => Toggle(Flag::BreadCrumbs),
        "vistabheader" => Toggle(Flag::TabHeader),
        "visstatusbar" => Toggle(Flag::StatusBar),
        "viscmdline" => Toggle(Flag::CmdLine),
        "viskeybuttons" => Toggle(Flag::KeyButtons),
        "visdirtabs" => Toggle(Flag::DirTabs),
        "vishisthotbuttons" => Toggle(Flag::HistHotButtons),
        "switchoverlayicons" => Toggle(Flag::OverlayIcons),
        "switchwatchdirs" => Toggle(Flag::WatchDirs),
        "switchignorelist" => Toggle(Flag::IgnoreList),
        "switchcolorsbyfiletype" => Toggle(Flag::ColorsByType),
        "switchfiletipwindows" => Toggle(Flag::FileTips),
        "verticalpanels" => Toggle(Flag::Vertical),
        "toggleautoviewmodeswitch" => Toggle(Flag::AutoViewModes),
        "showhint" => ShowHint,
        "showquicksearch" => QuickSearch(None),
        "quicksearch" => QuickSearch(Some(false)),
        "quickfilter" => QuickSearch(Some(true)),
        "rereadsource" => RereadSource,
        "showonlyselected" => ShowOnlySelected,
        "switchhidsys" => SwitchHidden { dot: true, system: true },
        "switchhid" => SwitchHidden { dot: true, system: false },
        "switchsys" => SwitchHidden { dot: false, system: true },
        "switchdirsort" => SwitchDirSort,
        "dirbranch" => Side(self::Side::Source, SideOp::DirBranch(false)),
        "dirbranchsel" => Side(self::Side::Source, SideOp::DirBranch(true)),
        "50percent" => Separator(50),
        "100percent" => Separator(100),
        "separatetreeoff" => SeparateTree(Some(0)),
        "separatetree1" => SeparateTree(Some(1)),
        "separatetree2" => SeparateTree(Some(2)),
        "switchseparatetree" => SeparateTree(None),
        "toggleseparatetree1" => ToggleSeparateTree(1),
        "toggleseparatetree2" => ToggleSeparateTree(2),
        "changearchiveencoding" => ArchiveEncoding,
        "switchdarkmode" => DarkMode(None),
        "enabledarkmode" => DarkMode(Some(true)),
        "disabledarkmode" => DarkMode(Some(false)),
        "zoomin" => Zoom(true),
        "zoomout" => Zoom(false),
        "opennewtab" => NewTab { background: false, other: false },
        "opennewtabbg" => NewTab { background: true, other: false },
        "opennewtabother" => NewTab { background: false, other: true },
        "opennewtabbgother" => NewTab { background: true, other: true },
        "opendirinnewtab" => OpenDirInTab { other: false },
        "opendirinnewtabother" => OpenDirInTab { other: true },
        "switchtonexttab" => CycleTab(true),
        "switchtoprevioustab" => CycleTab(false),
        "movetableft" => MoveTab(false),
        "movetabright" => MoveTab(true),
        "closecurrenttab" => CloseTab,
        "closealltabs" => CloseAllTabs,
        "closeduplicatetabs" => CloseDuplicateTabs,
        "dirtabsshowmenu" => TabMenu,
        "renametab" => RenameTab,
        "togglelockcurrenttab" => ToggleLock(Lock::Locked),
        "togglelockdcacurrenttab" => ToggleLock(Lock::Resets),
        "settaboptionnormal" => SetLock { lock: Lock::None, all: false },
        "settaboptionpathlocked" => SetLock { lock: Lock::Locked, all: false },
        "settaboptionpathresets" => SetLock { lock: Lock::Resets, all: false },
        "setalltabsoptionnormal" => SetLock { lock: Lock::None, all: true },
        "setalltabsoptionpathlocked" => SetLock { lock: Lock::Locked, all: true },
        "setalltabsoptionpathresets" => SetLock { lock: Lock::Resets, all: true },
        "exchangewithtabs" => ExchangeTabs,
        "gotolockeddir" => GoToLockedDir,
        "loadallondemandfields" => LoadOnDemand { selected: false },
        "loadselondemandfields" => LoadOnDemand { selected: true },
        "contentstoploadfields" => StopOnDemand,
        _ => {
            if let Some(letter) = base.strip_prefix("gotodrive")
                && letter.len() == 1
                && letter.chars().all(|c| c.is_ascii_alphabetic())
            {
                Drive(letter.chars().next()?.to_ascii_uppercase())
            } else if let Some(n) = base.strip_prefix("usermenu").and_then(number) {
                UserMenu(n)
            } else {
                return None;
            }
        }
    })
}

/// Parameter commands from TOTALCMD.INC ("Commands with Parameters").
#[derive(Clone, PartialEq, Debug)]
pub enum Param {
    Cd(String),
    OpenTabs { file: String, append: bool, side: Option<Side> },
    FtpOpen(String),
    SyncOpen(String),
    LoadSearch(String),
    OpenBar { file: String, which: u8, menu: bool },
    MultiRename(String),
    OpenCustomView { name: String, side: Side },
    SelectFiles { masks: String, side: Side, unselect: bool },
    Wait(u64),
    SaveTabs { file: String, which: &'static str },
    Language(String),
    SaveSelection { file: String, utf16: bool, details: bool, header: bool },
    LoadSelection(String),
    LoadList(String),
    ZipFromList { archive: String, list: String, moving: bool },
    Attributes(String),
}

pub const PARAM_COMMANDS: &[&str] = &[
    "CD", "OPENTABS", "APPENDTABS", "FTPOPEN", "SYNCOPEN", "LOADSEARCH", "OPENBAR", "MULTIRENAME",
    "OPENCUSTOMVIEW", "SELECTFILES", "CM_WAIT", "SAVETABS", "SAVETABSL", "SAVETABSR", "SAVETABS2",
    "SAVETABS2L", "SAVETABS2R", "OPENLANGUAGEFILE", "OPENBAR1", "OPENBAR2", "SAVESELECTION",
    "SAVEDETAILS", "LOADSELECTION", "LOADLIST", "ZIPFROMLIST", "OPENATTRIBUTES", "OPENBARMENU",
];

/// TC modifiers like `/L` `/R` `/S` `/T` (side) and `/U` (unselect) prefixed to the argument.
fn modifiers(arg: &str) -> (Vec<char>, String) {
    let mut flags = Vec::new();
    let mut rest = arg.trim();
    while let Some(after) = rest.strip_prefix('/') {
        let mut chars = after.chars();
        match chars.next() {
            Some(c) if c.is_ascii_alphanumeric() && chars.clone().next().is_none_or(|n| n == ' ') => {
                flags.push(c.to_ascii_uppercase());
                rest = chars.as_str().trim_start();
            }
            _ => break,
        }
    }
    (flags, rest.trim_matches('"').to_string())
}

fn side_of(flags: &[char]) -> Side {
    if flags.contains(&'L') {
        Side::Left
    } else if flags.contains(&'R') {
        Side::Right
    } else if flags.contains(&'T') {
        Side::Target
    } else {
        Side::Source
    }
}

pub fn parse_param(line: &str) -> Option<Param> {
    let line = line.trim();
    let (word, arg) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let (flags, value) = modifiers(arg);
    let side = side_of(&flags);
    let opt_side = (flags.contains(&'L') || flags.contains(&'R')).then_some(side);
    Some(match word.to_ascii_uppercase().as_str() {
        "CD" => Param::Cd(value),
        "OPENTABS" => Param::OpenTabs { file: value, append: false, side: opt_side },
        "APPENDTABS" => Param::OpenTabs { file: value, append: true, side: opt_side },
        "FTPOPEN" => Param::FtpOpen(value),
        "SYNCOPEN" => Param::SyncOpen(value),
        "LOADSEARCH" => Param::LoadSearch(value),
        "OPENBAR" | "OPENBAR1" => Param::OpenBar { file: value, which: 1, menu: false },
        "OPENBAR2" => Param::OpenBar { file: value, which: 2, menu: false },
        "OPENBARMENU" => Param::OpenBar { file: value, which: 1, menu: true },
        "MULTIRENAME" => Param::MultiRename(value),
        "OPENCUSTOMVIEW" => Param::OpenCustomView { name: value, side },
        "SELECTFILES" => Param::SelectFiles { masks: value, side, unselect: flags.contains(&'U') },
        "CM_WAIT" => Param::Wait(value.parse().ok()?),
        "SAVETABS" => Param::SaveTabs { file: value, which: "active" },
        "SAVETABSL" => Param::SaveTabs { file: value, which: "left" },
        "SAVETABSR" => Param::SaveTabs { file: value, which: "right" },
        "SAVETABS2" => Param::SaveTabs { file: value, which: "both-active" },
        "SAVETABS2L" => Param::SaveTabs { file: value, which: "both-left" },
        "SAVETABS2R" => Param::SaveTabs { file: value, which: "both-right" },
        "OPENLANGUAGEFILE" => Param::Language(value),
        "SAVESELECTION" => Param::SaveSelection { file: value, utf16: flags.contains(&'W'), details: false, header: false },
        "SAVEDETAILS" => Param::SaveSelection { file: value, utf16: flags.contains(&'W'), details: true, header: flags.contains(&'H') },
        "LOADSELECTION" => Param::LoadSelection(value),
        "LOADLIST" => Param::LoadList(value),
        "ZIPFROMLIST" => {
            let moving = arg.contains("-m");
            let parts: Vec<&str> = value.split_whitespace().filter(|p| !p.starts_with('-')).collect();
            if parts.len() < 2 {
                return None;
            }
            Param::ZipFromList { archive: parts[0].into(), list: parts[1].into(), moving }
        }
        "OPENATTRIBUTES" => Param::Attributes(arg.trim().into()),
        _ => return None,
    })
}

/// Key names as written in hotkey settings: `Ctrl+Shift+F5`, `Cmd+Alt+Left`, `F2`.
pub fn parse_key(text: &str) -> Option<(eframe::egui::Modifiers, eframe::egui::Key)> {
    use eframe::egui::{Key, Modifiers};
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers.ctrl = true,
            "cmd" | "command" => {
                modifiers.mac_cmd = true;
                modifiers.command = true;
            }
            "alt" | "option" | "opt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            other => {
                key = Key::from_name(part).or_else(|| {
                    let mut chars = other.chars();
                    match (chars.next(), chars.next()) {
                        (Some(c), None) => Key::from_name(&c.to_ascii_uppercase().to_string()),
                        _ => None,
                    }
                });
            }
        }
    }
    key.map(|k| (modifiers, k))
}

/// Default keyboard map, adapted from Total Commander (Ctrl stays the physical Control key).
pub const DEFAULT_KEYS: &[(&str, &str)] = &[
    ("F1", "cm_HelpIndex"),
    ("F2", "cm_RereadSource"),
    ("Shift+F2", "cm_CompareFilesByContent"),
    ("Alt+F1", "cm_LeftOpenDrives"),
    ("Alt+F2", "cm_RightOpenDrives"),
    ("Shift+F1", "cm_SrcCustomViewMenu"),
    ("Alt+F3", "cm_ListExternal"),
    ("Alt+F4", "cm_Exit"),
    ("Shift+F3", "cm_ListInternalOnly"),
    ("Shift+F5", "cm_CopySamePanel"),
    ("Alt+F5", "cm_PackFiles"),
    ("Alt+Shift+F5", "cm_MoveToArchive"),
    ("Alt+F6", "cm_UnpackFiles"),
    ("Alt+F9", "cm_UnpackFiles"),
    ("Alt+Shift+F9", "cm_TestArchive"),
    ("Alt+F7", "cm_SearchFor"),
    ("Alt+F8", "cm_ShowCmdLineHistory"),
    ("Shift+F7", "cm_MkDirOther"),
    ("F9", "cm_CommandBrowser"),
    ("F10", "cm_FocusMainMenu"),
    ("Shift+F10", "cm_ContextMenu"),
    ("Ctrl+F1", "cm_SrcShort"),
    ("Ctrl+F2", "cm_SrcLong"),
    ("Ctrl+F3", "cm_SrcByName"),
    ("Ctrl+F4", "cm_SrcByExt"),
    ("Ctrl+F5", "cm_SrcByDateTime"),
    ("Ctrl+F6", "cm_SrcBySize"),
    ("Ctrl+F7", "cm_SrcUnsorted"),
    ("Ctrl+F8", "cm_SrcTree"),
    ("Ctrl+F9", "cm_PrintFile"),
    ("Ctrl+F10", "cm_SrcAllFiles"),
    ("Ctrl+F11", "cm_SrcExecs"),
    ("Ctrl+F12", "cm_SrcUserDef"),
    ("Ctrl+Shift+F1", "cm_SrcThumbs"),
    ("Ctrl+Shift+F2", "cm_SrcComments"),
    ("Ctrl+Shift+F8", "cm_SwitchSeparateTree"),
    ("Ctrl+B", "cm_DirBranch"),
    ("Ctrl+Shift+B", "cm_DirBranchSel"),
    ("Ctrl+C", "cm_CopyToClipboard"),
    ("Ctrl+X", "cm_CutToClipboard"),
    ("Ctrl+V", "cm_PasteFromClipboard"),
    ("Cmd+C", "cm_CopyToClipboard"),
    ("Cmd+X", "cm_CutToClipboard"),
    ("Cmd+V", "cm_PasteFromClipboard"),
    ("Ctrl+D", "cm_DirectoryHotlist"),
    ("Ctrl+E", "cm_PrevCommand"),
    ("Ctrl+Shift+E", "cm_NextCommand"),
    ("Ctrl+F", "cm_FtpConnect"),
    ("Ctrl+N", "cm_FtpNew"),
    ("Ctrl+Shift+F", "cm_FtpDisconnect"),
    ("Ctrl+L", "cm_GetFileSpace"),
    ("Ctrl+M", "cm_MultiRenameFiles"),
    ("Ctrl+P", "cm_AddPathToCmdline"),
    ("Ctrl+Enter", "cm_AddFileNameToCmdline"),
    ("Ctrl+Shift+Enter", "cm_AddPathAndFileNameToCmdline"),
    ("Ctrl+Q", "cm_SrcQuickView"),
    ("Ctrl+S", "cm_QuickFilter"),
    ("Ctrl+T", "cm_OpenNewTab"),
    ("Ctrl+Shift+T", "cm_OpenNewTabBg"),
    ("Ctrl+W", "cm_CloseCurrentTab"),
    ("Ctrl+Shift+W", "cm_CloseAllTabs"),
    ("Ctrl+Tab", "cm_SwitchToNextTab"),
    ("Ctrl+Shift+Tab", "cm_SwitchToPreviousTab"),
    ("Ctrl+U", "cm_Exchange"),
    ("Ctrl+Shift+U", "cm_ExchangeWithTabs"),
    ("Ctrl+Z", "cm_EditComment"),
    ("Ctrl+Left", "cm_TransferLeft"),
    ("Ctrl+Right", "cm_TransferRight"),
    ("Ctrl+Up", "cm_OpenDirInNewTab"),
    ("Ctrl+Shift+Up", "cm_OpenDirInNewTabOther"),
    ("Ctrl+PageUp", "cm_GoToParent"),
    ("Ctrl+PageDown", "cm_GoToDir"),
    ("Ctrl+Backslash", "cm_GoToRoot"),
    ("Ctrl+Slash", "cm_GoToRoot"),
    ("Alt+Left", "cm_GoToPreviousDir"),
    ("Alt+Right", "cm_GoToNextDir"),
    ("Alt+Down", "cm_DirectoryHistory"),
    ("Alt+Enter", "cm_Properties"),
    ("Alt+Shift+Enter", "cm_CountDirContent"),
    ("Home", "cm_GoToFirstEntry"),
    ("End", "cm_GoToLast"),
    ("Insert", "cm_Select"),
    ("Cmd+Shift+Period", "cm_SwitchHidSys"),
    ("Cmd+Equals", "cm_ZoomIn"),
    ("Cmd+Plus", "cm_ZoomIn"),
    ("Cmd+Minus", "cm_ZoomOut"),
    ("Cmd+Comma", "cm_Config"),
    ("Cmd+M", "cm_Minimize"),
    ("Cmd+Q", "cm_Exit"),
    ("Cmd+F", "cm_SearchFor"),
    ("Cmd+I", "cm_Properties"),
    ("Ctrl+Shift+C", "cm_CopyFullNamesToClip"),
    ("Ctrl+Shift+N", "cm_CopyNamesToClip"),
    ("Ctrl+Shift+S", "cm_SaveSelection"),
    ("Ctrl+Shift+R", "cm_RestoreSelection"),
    ("Ctrl+Shift+D", "cm_CompareDirs"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The stop condition of the TC-parity work: every command shipped with TC 11.58 is either
    /// handled or explicitly not applicable on macOS — nothing is silently missing.
    #[test]
    fn every_tc_11_58_command_is_handled_or_explicitly_not_applicable() {
        let catalog = catalog();
        assert!(catalog.len() >= 590, "TOTALCMD.INC incompleet: {}", catalog.len());
        let mut missing = Vec::new();
        for (name, _, _) in &catalog {
            let na = NOT_APPLICABLE.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
            let handled = parse(name).is_some();
            assert!(!(na && handled), "{name} staat dubbel: afgehandeld én n.v.t.");
            if !na && !handled {
                missing.push(*name);
            }
        }
        assert!(missing.is_empty(), "Niet afgehandelde TC-commando's: {missing:?}");
        for (name, _) in NOT_APPLICABLE {
            assert!(catalog.iter().any(|(n, _, _)| n == name), "{name} staat niet in TOTALCMD.INC");
        }
    }

    #[test]
    fn every_parameter_command_parses_and_keys_resolve() {
        let commented: Vec<_> = INC
            .lines()
            .skip_while(|l| !l.contains("Commands with Parameters"))
            .filter_map(|l| l.split_whitespace().next())
            .filter(|w| w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && w.len() > 1)
            .collect();
        assert_eq!(commented.len(), PARAM_COMMANDS.len());
        for word in commented {
            assert!(PARAM_COMMANDS.contains(&word), "{word}");
            let sample = if word == "CM_WAIT" {
                "CM_WAIT 10".to_string()
            } else if word == "ZIPFROMLIST" {
                "ZIPFROMLIST a.zip list.txt".to_string()
            } else {
                format!("{word} /L x")
            };
            assert!(parse_param(&sample).is_some(), "{sample}");
        }
        assert_eq!(
            parse_param("SELECTFILES /U /R *.txt"),
            Some(Param::SelectFiles { masks: "*.txt".into(), side: Side::Right, unselect: true })
        );
        for (key, command) in DEFAULT_KEYS {
            assert!(parse_key(key).is_some(), "toets {key}");
            assert!(parse(command).is_some(), "commando {command}");
        }
        assert_eq!(parse("CM_REREADSOURCE"), Some(Op::RereadSource));
        assert_eq!(parse("cm_LeftByDateTime"), Some(Op::Side(Side::Left, SideOp::Sort(Sort::Date))));
        assert_eq!(parse("cm_TrgActivateTab7"), Some(Op::Side(Side::Target, SideOp::ActivateTab(7))));
        assert_eq!(parse("cm_GoToDriveZ"), Some(Op::Drive('Z')));
    }
}
