//! Total Commander-style chrome: main menu, button bars, command line, keyboard map, quick search,
//! panel layout (split/vertical/separate trees), quick view and the dialogs of `dispatch.rs`.
use crate::{
    App,
    commands::{self, Page},
    config::{self, Button},
    dispatch::{AttrForm, Input, MenuAction, Quick, Win},
    jobs::SysJob,
    panel::View,
    system,
};
use crate::form;
use eframe::egui;
use std::{path::PathBuf, sync::OnceLock};

/// Top-level menus and the TOTALCMD.INC sections they contain.
const MENUS: &[(&str, &str, &[&str])] = &[
    ("Bestanden", "Files", &["File Operations", "Print", "Clipboard", "Security"]),
    ("Markeren", "Mark", &["Mark"]),
    ("Opdrachten", "Commands", &["Tools", "Misc", "Command Line", "Navigation"]),
    ("Net", "Net", &["Network", "FTP"]),
    ("Weergave", "Show", &["Source", "Left", "Right", "View", "Sorting", "Custom Column Views", "View Modes", "Tabs"]),
    ("Configuratie", "Configuration", &["Configuration", "User"]),
    ("Help", "Help", &["Help", "Window"]),
];

type Section = (String, Vec<(&'static str, &'static str)>);

/// TOTALCMD.INC grouped by its `[____Section____]` headers.
/// System font (SF Pro) when present, then egui's defaults, plus the Phosphor icon glyphs.
pub fn install_fonts(context: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, file, family) in [
        ("sf", "/System/Library/Fonts/SFNS.ttf", egui::FontFamily::Proportional),
        ("sf-mono", "/System/Library/Fonts/SFNSMono.ttf", egui::FontFamily::Monospace),
    ] {
        if let Ok(bytes) = std::fs::read(file) {
            fonts.font_data.insert(name.into(), egui::FontData::from_owned(bytes).into());
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    context.set_fonts(fonts);
}

/// Icon for a button-bar command; unknown commands keep their text label.
fn command_icon(command: &str) -> Option<&'static str> {
    use egui_phosphor::regular as ph;
    Some(match command.to_ascii_lowercase().trim_start_matches("cm_") {
        "copy" | "copyothertarget" => ph::COPY,
        "renmov" => ph::ARROW_RIGHT,
        "mkdir" => ph::FOLDER_PLUS,
        "delete" => ph::TRASH,
        "packfiles" => ph::FILE_ZIP,
        "unpackfiles" => ph::ARCHIVE,
        "searchfor" => ph::MAGNIFYING_GLASS,
        "multirenamefiles" => ph::TEXTBOX,
        "filesync" => ph::ARROWS_LEFT_RIGHT,
        "ftpconnect" | "ftpnew" => ph::GLOBE,
        "executedos" => ph::TERMINAL_WINDOW,
        "srcshort" => ph::LIST_DASHES,
        "srclong" => ph::ROWS,
        "srcthumbs" => ph::SQUARES_FOUR,
        "switchseparatetree" => ph::TREE_STRUCTURE,
        "rereadsource" => ph::ARROW_CLOCKWISE,
        "list" => ph::EYE,
        "edit" => ph::NOTE_PENCIL,
        "dirbranch" => ph::GIT_BRANCH,
        "exchangeselection" => ph::SELECTION_INVERSE,
        "gotopreviousdir" => ph::ARROW_LEFT,
        "gotonextdir" => ph::ARROW_RIGHT,
        "copyfullnamestoclip" | "copynamestoclip" => ph::CLIPBOARD_TEXT,
        "copytoclipboard" => ph::COPY_SIMPLE,
        "cuttoclipboard" => ph::SCISSORS,
        "pastefromclipboard" => ph::CLIPBOARD,
        "selectall" => ph::CHECK_SQUARE,
        "clearall" => ph::SQUARE,
        "spreadselection" => ph::PLUS_SQUARE,
        "shrinkselection" => ph::MINUS_SQUARE,
        "editnewfile" => ph::FILE_PLUS,
        "properties" | "setattrib" => ph::INFO,
        "comparefilesbycontent" | "comparedirs" => ph::GIT_DIFF,
        "netconnect" => ph::PLUGS_CONNECTED,
        "netdisconnect" | "ftpdisconnect" => ph::PLUGS,
        "opennewtab" => ph::PLUS,
        "closecurrenttab" => ph::X,
        "directoryhotlist" => ph::STAR,
        "switchhidsys" => ph::EYE_SLASH,
        "config" => ph::GEAR,
        "configsavesettings" => ph::FLOPPY_DISK,
        "helpindex" => ph::QUESTION,
        "about" => ph::INFO,
        "exit" => ph::SIGN_OUT,
        _ => return None,
    })
}

/// Fixed-width icon slot for menu rows, so labels line up whether or not a row has an icon.
fn menu_glyph(name: &str) -> egui::Atom<'static> {
    use egui::AtomExt;
    use egui_phosphor::regular as ph;
    let glyph = match name {
        "Files" | "File Operations" => ph::FILES,
        "Mark" => ph::CHECK_SQUARE_OFFSET,
        "Commands" | "Tools" => ph::WRENCH,
        "Net" | "Network" => ph::NETWORK,
        "Show" | "View" => ph::EYE,
        "Configuration" => ph::GEAR,
        "Help" => ph::QUESTION,
        "Print" => ph::PRINTER,
        "Clipboard" => ph::CLIPBOARD,
        "Security" => ph::SHIELD_CHECK,
        "Misc" => ph::DOTS_THREE,
        "Command Line" => ph::TERMINAL,
        "Navigation" => ph::COMPASS,
        "FTP" => ph::GLOBE,
        "Source" => ph::SIDEBAR,
        "Left" => ph::ARROW_LINE_LEFT,
        "Right" => ph::ARROW_LINE_RIGHT,
        "Sorting" => ph::SORT_ASCENDING,
        "Custom Column Views" => ph::COLUMNS,
        "View Modes" => ph::SQUARES_FOUR,
        "Tabs" => ph::TABS,
        "User" => ph::USER,
        "Window" => ph::APP_WINDOW,
        other => other,
    };
    egui::RichText::new(glyph).size(14.0).atom_size(egui::vec2(18.0, 14.0))
}

/// Frameless icon button with a tooltip and an accessible name.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, label: &str) -> egui::Response {
    let response = ui.add(egui::Button::new(egui::RichText::new(glyph).size(15.0)).frame(false).min_size(egui::vec2(24.0, 22.0))).on_hover_text(label);
    let enabled = ui.is_enabled();
    let label = label.to_string();
    response.widget_info(move || egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &label));
    response
}

/// The macOS-like look: all colours live here; panels read them back from `ui.visuals()`.
pub fn apply_theme(context: &egui::Context, dark: bool, flat: bool) {
    use egui::{Color32 as C, CornerRadius, Stroke};
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let (ground, card, stripe, control, hover, line, text) = if dark {
        (C::from_rgb(20, 20, 22), C::from_rgb(28, 28, 30), C::from_rgb(33, 33, 36), C::from_rgb(52, 52, 56), C::from_rgb(66, 66, 72), C::from_rgb(48, 48, 52), C::from_rgb(232, 232, 236))
    } else {
        (C::from_rgb(236, 236, 238), C::from_rgb(255, 255, 255), C::from_rgb(245, 245, 247), C::from_rgb(228, 228, 232), C::from_rgb(214, 214, 220), C::from_rgb(218, 218, 222), C::from_rgb(28, 28, 30))
    };
    let accent = if dark { C::from_rgb(10, 132, 255) } else { C::from_rgb(0, 122, 255) };
    v.panel_fill = ground;
    v.window_fill = card;
    // Text fields: a step lighter than the card in dark mode, a step darker in light mode.
    v.extreme_bg_color = if dark { C::from_rgb(40, 40, 44) } else { C::from_rgb(242, 242, 244) };
    v.faint_bg_color = stripe;
    v.code_bg_color = control;
    v.override_text_color = Some(text);
    v.hyperlink_color = if dark { C::from_rgb(74, 163, 255) } else { C::from_rgb(0, 110, 230) };
    // Marked files: red text, as in Total Commander.
    v.error_fg_color = if dark { C::from_rgb(255, 107, 94) } else { C::from_rgb(215, 0, 21) };
    v.selection.bg_fill = if dark { C::from_rgb(10, 74, 143) } else { C::from_rgb(179, 215, 255) };
    v.selection.stroke = Stroke::new(1.0_f32, accent);
    v.window_stroke = Stroke::new(1.0_f32, line);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    for (w, fill) in [
        (&mut v.widgets.noninteractive, card),
        (&mut v.widgets.inactive, control),
        (&mut v.widgets.hovered, hover),
        (&mut v.widgets.active, hover),
        (&mut v.widgets.open, control),
    ] {
        w.corner_radius = CornerRadius::same(6);
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.expansion = 0.0;
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke.color = text;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, line);
    v.widgets.noninteractive.fg_stroke.color = text;
    if !flat {
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, line);
    }
    context.set_visuals(v);
    context.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark { egui::SystemTheme::Dark } else { egui::SystemTheme::Light }));
    context.all_styles_mut(|s| {
        use egui::{FontFamily::Proportional as P, FontId, TextStyle as T};
        s.text_styles.insert(T::Body, FontId::new(13.0, P));
        s.text_styles.insert(T::Button, FontId::new(13.0, P));
        s.text_styles.insert(T::Small, FontId::new(11.0, P));
        s.text_styles.insert(T::Heading, FontId::new(17.0, P));
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
        s.spacing.menu_margin = egui::Margin::same(6);
    });
}

fn sections() -> &'static [Section] {
    static SECTIONS: OnceLock<Vec<Section>> = OnceLock::new();
    SECTIONS.get_or_init(|| {
        let mut out: Vec<Section> = vec![];
        for line in commands::INC.lines().map(|l| l.trim_end_matches('\r')) {
            if line.starts_with('[') {
                let name = line.split(']').next().unwrap_or("").trim_matches(|c| c == '[' || c == '_').to_string();
                out.push((name, vec![]));
            } else if let Some((name, rest)) = line.split_once('=')
                && name.starts_with("cm_")
                && let Some(section) = out.last_mut()
            {
                section.1.push((name, rest.split_once(';').map_or("", |(_, h)| h)));
            }
        }
        out
    })
}

fn not_applicable(name: &str) -> Option<&'static str> {
    commands::NOT_APPLICABLE.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, r)| *r)
}

const PAGES: &[(Page, &str, &str)] = &[
    (Page::Layout, egui_phosphor::regular::LAYOUT, "Indeling"),
    (Page::Display, egui_phosphor::regular::EYE, "Weergave"),
    (Page::Icons, egui_phosphor::regular::IMAGE, "Pictogrammen"),
    (Page::Font, egui_phosphor::regular::TEXT_AA, "Lettertype/zoom"),
    (Page::Colors, egui_phosphor::regular::PALETTE, "Kleuren"),
    (Page::Tabs, egui_phosphor::regular::TABS, "Tabs"),
    (Page::Columns, egui_phosphor::regular::COLUMNS, "Kolomweergaven"),
    (Page::ViewModes, egui_phosphor::regular::SQUARES_FOUR, "Weergavemodi"),
    (Page::Language, egui_phosphor::regular::TRANSLATE, "Taal"),
    (Page::Operation, egui_phosphor::regular::CURSOR_CLICK, "Bediening"),
    (Page::Viewer, egui_phosphor::regular::NOTEPAD, "Viewer/editor"),
    (Page::Copy, egui_phosphor::regular::COPY, "Kopiëren/verwijderen"),
    (Page::Refresh, egui_phosphor::regular::ARROWS_CLOCKWISE, "Vernieuwen"),
    (Page::QuickSearch, egui_phosphor::regular::MAGNIFYING_GLASS, "Snel zoeken"),
    (Page::Ftp, egui_phosphor::regular::GLOBE, "FTP"),
    (Page::Plugins, egui_phosphor::regular::PUZZLE_PIECE, "Plugins"),
    (Page::Thumbnails, egui_phosphor::regular::IMAGES, "Miniaturen"),
    (Page::Log, egui_phosphor::regular::NOTEPAD, "Logbestand"),
    (Page::Ignore, egui_phosphor::regular::PROHIBIT, "Negeerlijst"),
    (Page::History, egui_phosphor::regular::CLOCK_COUNTER_CLOCKWISE, "Geschiedenis"),
    (Page::Packer, egui_phosphor::regular::ARCHIVE, "Inpakker"),
    (Page::Confirmation, egui_phosphor::regular::CHECK_CIRCLE, "Bevestigingen"),
    (Page::SavePos, egui_phosphor::regular::FRAME_CORNERS, "Positie bewaren"),
    (Page::Buttons, egui_phosphor::regular::TOOLBOX, "Knoppenbalken"),
    (Page::Hotkeys, egui_phosphor::regular::KEYBOARD, "Sneltoetsen"),
    (Page::UserMenu, egui_phosphor::regular::PLAY, "Startmenu"),
    (Page::Associations, egui_phosphor::regular::LINK, "Koppelingen"),
];

/// Editable list rows with move up/down and delete; returns true when something changed.
fn edit_list<T: Default>(ui: &mut egui::Ui, id: &str, items: &mut Vec<T>, mut row: impl FnMut(&mut egui::Ui, &mut T)) {
    let mut action = None;
    egui::ScrollArea::vertical().id_salt(id).max_height(320.0).show(ui, |ui| {
        for (i, item) in items.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    row(ui, item);
                    if icon_button(ui, egui_phosphor::regular::ARROW_UP, "Omhoog").clicked() {
                        action = Some((i, 0));
                    }
                    if icon_button(ui, egui_phosphor::regular::ARROW_DOWN, "Omlaag").clicked() {
                        action = Some((i, 1));
                    }
                    if icon_button(ui, egui_phosphor::regular::TRASH, "Verwijderen").clicked() {
                        action = Some((i, 2));
                    }
                });
            });
        }
    });
    match action {
        Some((i, 0)) if i > 0 => items.swap(i, i - 1),
        Some((i, 1)) if i + 1 < items.len() => items.swap(i, i + 1),
        Some((i, 2)) => {
            items.remove(i);
        }
        _ => {}
    }
    if ui.button((egui::RichText::new(egui_phosphor::regular::PLUS), "Toevoegen")).clicked() {
        items.push(T::default());
    }
}

fn button_row(ui: &mut egui::Ui, b: &mut Button) {
    ui.add(form::field(&mut b.label, "Tekst").desired_width(170.0));
    ui.add(egui::TextEdit::multiline(&mut b.command).hint_text(form::hint("cm_… of programma (meerdere regels = reeks, CM_WAIT ms)")).desired_rows(1).desired_width(200.0));
    ui.add(form::field(&mut b.params, "Parameters (%P %N %D %2)").desired_width(160.0));
}

impl App {
    /// Main menu, button bars and the shared separate tree. Call before the other panels.
    pub fn tc_top(&mut self, context: &egui::Context) {
        let mut run: Option<String> = None;
        let en = self.tc.config.language_en;
        use egui_phosphor::regular as ph;
        let bar = context.style().visuals.window_fill;
        egui::TopBottomPanel::top("tc-menu")
            .show_separator_line(true)
            .frame(egui::Frame::new().fill(bar).inner_margin(egui::Margin::symmetric(8, 5)))
            .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let menu = egui::containers::menu::MenuButton::from_button(egui::Button::new(egui::RichText::new(ph::LIST).size(17.0)).frame(false).min_size(egui::vec2(28.0, 24.0))).ui(ui, |ui| {
                    for (nl, english, wanted) in MENUS {
                        ui.menu_button((menu_glyph(english), if en { *english } else { *nl }), |ui| {
                            egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                                for (section, items) in sections().iter().filter(|(s, _)| wanted.contains(&s.as_str())) {
                                    ui.menu_button((menu_glyph(section), section.as_str()), |ui| {
                                        egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                                            for (name, help) in items {
                                                let label = if help.is_empty() { *name } else { *help };
                                                let reason = not_applicable(name);
                                                let response = ui.add_enabled(reason.is_none(), egui::Button::new((menu_glyph(command_icon(name).unwrap_or("")), label)));
                                                let response = response.on_hover_text(match reason {
                                                    Some(r) => format!("{name}: {r}"),
                                                    None => name.to_string(),
                                                });
                                                if response.clicked() {
                                                    run = Some(name.to_string());
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                }
                            });
                        });
                    }
                    ui.menu_button((menu_glyph(ph::PLAY), "Start"), |ui| {
                        for (i, b) in self.tc.config.user_menu.iter().enumerate() {
                            if ui.button(&b.label).clicked() {
                                run = Some(format!("cm_UserMenu{}", i + 1));
                                ui.close();
                            }
                        }
                        ui.separator();
                        let c = &self.tc.config;
                        let stored: Vec<(&str, String, String)> = c.searches.iter().map(|x| (ph::MAGNIFYING_GLASS, x.name.clone(), format!("LOADSEARCH {}", x.name)))
                            .chain(c.renames.iter().map(|x| (ph::TEXTBOX, x.name.clone(), format!("MULTIRENAME {}", x.name))))
                            .chain(c.syncs.iter().map(|x| (ph::ARROWS_LEFT_RIGHT, x.name.clone(), format!("SYNCOPEN {}", x.name))))
                            .collect();
                        for (glyph, label, line) in stored {
                            if ui.add(egui::Button::new((menu_glyph(glyph), label))).clicked() {
                                run = Some(line);
                                ui.close();
                            }
                        }
                        for (label, line) in [("Zoekopdracht opslaan…", "SAVESEARCH"), ("Hernoeming opslaan…", "SAVERENAME"), ("Mappen als synchronisatie opslaan…", "SAVESYNC"), ("Lijst als paneel laden…", "LISTDIALOG")] {
                            if ui.button(label).clicked() {
                                run = Some(line.into());
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("Startmenu wijzigen…").clicked() {
                            run = Some("cm_StartMenu".into());
                            ui.close();
                        }
                    });
                    ui.separator();
                    let browsing = self.browsing();
                    ui.add_enabled_ui(browsing, |ui| {
                        ui.menu_button((menu_glyph(ph::STAR), "Favorieten"), |ui| {
                            if ui.button("Huidige map toevoegen").clicked() {
                                let path = self.panels[self.active].directory.clone();
                                if !self.favorites.contains(&path) {
                                    self.favorites.push(path);
                                }
                            }
                            let mut go = None;
                            let mut remove = None;
                            for (index, path) in self.favorites.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.button(path.display().to_string()).clicked() {
                                        go = Some(path.clone());
                                    }
                                    if ui.small_button("×").on_hover_text("Verwijderen").clicked() {
                                        remove = Some(index);
                                    }
                                });
                            }
                            if let Some(path) = go {
                                self.panels[self.active].navigate(path);
                                ui.close();
                            }
                            if let Some(index) = remove {
                                self.favorites.remove(index);
                            }
                        });
                        ui.menu_button((menu_glyph(ph::CLOCK_COUNTER_CLOCKWISE), "Herstelkopieën"), |ui| {
                            ui.label("Optionele editorherstelkopieën; kunnen ouder zijn dan je laatste wijzigingen. Openen maakt een nieuw concept, zonder oorspronkelijke bestanden te overschrijven.");
                            if ui.button("Herstelmap openen").clicked() {
                                if let Some(path) = crate::recovery::directory() {
                                    self.panels[self.active].navigate(path);
                                }
                                ui.close();
                            }
                            let sources = self.panels[self.active].selected_paths();
                            if ui.add_enabled(self.idle() && self.queue.is_empty() && self.panels[self.active].ready() && sources.len() == 1, egui::Button::new("Geselecteerd herstelbestand als concept openen")).clicked() {
                                self.start(crate::Job::Restore(sources[0].clone()), context.clone());
                                ui.close();
                            }
                        });
                        if ui.add(egui::Button::new((menu_glyph(ph::FLOPPY_DISK), "Instellingen bewaren"))).clicked() {
                            self.persist();
                            ui.close();
                        }
                    });
                });
                menu.0.on_hover_text("Menu").widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Menu"));
                ui.add_space(6.0);
                let c = &self.tc.config;
                if c.button_bar {
                    for b in &c.buttons {
                        if b.command.is_empty() {
                            ui.add_space(4.0);
                            ui.separator();
                            ui.add_space(4.0);
                            continue;
                        }
                        let key = commands::DEFAULT_KEYS.iter().chain(c.hotkeys.iter().map(|h| (h.key.as_str(), h.command.as_str())).collect::<Vec<_>>().iter())
                            .find(|(_, command)| command.eq_ignore_ascii_case(&b.command))
                            .map(|(key, _)| format!(" · {key}"))
                            .unwrap_or_default();
                        let hint = format!("{}{key}", b.label);
                        let response = match command_icon(&b.command) {
                            Some(glyph) => icon_button(ui, glyph, &hint),
                            None => ui.add(egui::Button::new(&b.label).frame(!c.flat_buttons)).on_hover_text(format!("{} {}", b.command, b.params)),
                        };
                        if response.clicked() {
                            run = Some(format!("\u{1}{}", serde_json::to_string(b).unwrap_or_default()));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, ph::COMMAND, "Opdrachten · F9").clicked() {
                        run = Some("cm_CommandBrowser".into());
                    }
                    let queued = self.queue.len();
                    let tasks = if queued == 0 { "Taken en geschiedenis".to_string() } else { format!("Taken · {queued} in wachtrij") };
                    if icon_button(ui, ph::LIST_CHECKS, &tasks).clicked() {
                        self.tasks_open = true;
                    }
                    if queued > 0 {
                        ui.label(egui::RichText::new(queued.to_string()).small().color(ui.visuals().hyperlink_color));
                    }
                });
            });
        });
        let c = &self.tc.config;
        if c.button_bar2 && !c.buttons2.is_empty() {
            egui::SidePanel::right("tc-buttons2").resizable(false).show(context, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for b in &c.buttons2 {
                        if b.command.is_empty() {
                            ui.separator();
                        } else if ui.add(egui::Button::new(&b.label).frame(!c.flat_buttons)).on_hover_text(format!("{} {}", b.command, b.params)).clicked() {
                            run = Some(format!("\u{1}{}", serde_json::to_string(b).unwrap_or_default()));
                        }
                    }
                });
            });
        }
        if c.separate_tree == 1 {
            let a = self.active;
            let dir = self.panels[a].directory.clone();
            let hidden = self.panels[a].hidden().0;
            egui::SidePanel::left("tc-tree").default_width(220.0).show(context, |ui| {
                ui.small("Mappenboom (actief paneel)");
                if let Some(path) = self.tc.trees[0].show(ui, &dir, hidden) {
                    self.panels[a].navigate(path);
                }
            });
        }
        match run {
            Some(json) if json.starts_with('\u{1}') => {
                if let Ok(button) = serde_json::from_str::<Button>(&json[1..]) {
                    self.run_button(&button, context);
                }
            }
            Some(line) => self.menu_action(MenuAction::Run(line), context),
            None => {}
        }
    }

    /// Command line above the status bar.
    pub fn tc_bottom(&mut self, context: &egui::Context) {
        if !self.tc.config.command_line {
            self.tc.cmd_focused = false;
            return;
        }
        let mut submit = None;
        let fill = context.style().visuals.panel_fill;
        // Own id: sharing "tc-cmdline" with the text field made the whole panel area an I-beam.
        egui::TopBottomPanel::bottom("tc-cmdline-panel").show_separator_line(false).frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(6, 2))).show(context, |ui| {
            let v = ui.visuals();
            egui::Frame::new().fill(v.window_fill).stroke(v.widgets.noninteractive.bg_stroke).corner_radius(6).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("{} ›", self.panels[self.active].directory.display())).monospace().color(ui.visuals().weak_text_color()));
                let id = egui::Id::new("tc-cmdline");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.tc.cmdline)
                        .id(id)
                        .desired_width(f32::INFINITY)
                        .frame(false)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(form::hint("Opdracht, cm_… of cd")),
                )
                .on_hover_text("Enter uitvoeren · ⇧Enter in Terminal · ↑/↓ geschiedenis");
                if std::mem::take(&mut self.tc.focus_cmdline) {
                    response.request_focus();
                }
                self.tc.cmd_focused = response.has_focus();
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = Some(ui.input(|i| i.modifiers.shift));
                }
                if response.has_focus() {
                    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                        submit = None;
                        self.tc.focus_cmdline = true;
                        self.execute(commands::Op::PrevCmd, context);
                    } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                        self.tc.focus_cmdline = true;
                        self.execute(commands::Op::NextCmd, context);
                    }
                }
            }));
        });
        if let Some(shift) = submit {
            let line = std::mem::take(&mut self.tc.cmdline);
            let trimmed = line.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let history = &mut self.tc.config.cmd_history;
            history.retain(|h| *h != trimmed);
            history.insert(0, trimmed.clone());
            history.truncate(100);
            self.tc.cmd_pos = None;
            if shift {
                let dir = self.panels[self.active].directory.clone();
                if let Err(e) = system::run_in_terminal(&trimmed, &dir) {
                    self.status = e.to_string();
                }
            } else {
                self.run_line(&trimmed, context);
            }
            self.tc.focus_cmdline = true;
        }
    }

    /// Configured keyboard map and quick search; true when the input was used.
    pub fn tc_keys(&mut self, context: &egui::Context) -> bool {
        let hotkeys = self.tc.hotkeys.clone();
        for (modifiers, key, command) in hotkeys {
            if context.input_mut(|i| i.consume_key(modifiers, key)) {
                self.run_line(&command, context);
                return true;
            }
        }
        let modifiers = context.input(|i| i.modifiers);
        if modifiers.command || modifiers.ctrl || modifiers.alt {
            return false;
        }
        let a = self.active;
        if self.panels[a].quick.is_some() {
            if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
                if let Some(q) = &mut self.panels[a].quick {
                    q.pop();
                }
                return true;
            }
            for (key, backwards) in [(egui::Key::ArrowDown, false), (egui::Key::ArrowUp, true)] {
                if context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
                    let q = self.panels[a].quick.clone().unwrap_or_default();
                    self.panels[a].quick_search(&q, true, backwards);
                    return true;
                }
            }
            if context.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.panels[a].quick = None;
            }
        }
        let texts: Vec<String> = context.input(|i| {
            i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None }).collect()
        });
        let mut used = false;
        for text in texts {
            if let Some(q) = &mut self.panels[a].quick {
                q.push_str(&text);
                let q = q.clone();
                self.panels[a].quick_search(&q, false, false);
                used = true;
                continue;
            }
            match text.as_str() {
                "+" => self.run_command("cm_SelectFiles", context),
                "-" => self.run_command("cm_UnselectFiles", context),
                "*" => self.run_command("cm_ExchangeSelFiles", context),
                "/" => self.run_command("cm_RestoreSelection", context),
                t if t.trim().is_empty() => continue,
                t if self.tc.config.quick_search_letters => {
                    self.panels[a].quick = Some(t.to_string());
                    self.panels[a].quick_filter = self.tc.config.quick_filter;
                    self.panels[a].quick_search(t, false, false);
                }
                t if self.tc.config.command_line => {
                    self.tc.cmdline.push_str(t);
                    self.tc.focus_cmdline = true;
                }
                _ => continue,
            }
            used = true;
        }
        used
    }

    /// Child UIs for the two file panels honouring split ratio, vertical layout and per-panel trees.
    pub fn pane_uis(&mut self, ui: &mut egui::Ui) -> Vec<egui::Ui> {
        let full = ui.available_rect_before_wrap();
        let c = &self.tc.config;
        let ratio = c.split.clamp(0.0, 1.0);
        let gap = 6.0;
        let (first, second) = if c.vertical {
            let h = (full.height() - gap) * ratio;
            (
                egui::Rect::from_min_size(full.min, egui::vec2(full.width(), h)),
                egui::Rect::from_min_max(egui::pos2(full.min.x, full.min.y + h + gap), full.max),
            )
        } else {
            let w = (full.width() - gap) * ratio;
            (
                egui::Rect::from_min_size(full.min, egui::vec2(w, full.height())),
                egui::Rect::from_min_max(egui::pos2(full.min.x + w + gap, full.min.y), full.max),
            )
        };
        let mut rects = [first, second];
        if c.separate_tree == 2 {
            for (index, rect) in rects.iter_mut().enumerate() {
                if rect.width() < 200.0 {
                    continue;
                }
                let tree_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * 0.35, rect.height()));
                *rect = egui::Rect::from_min_max(egui::pos2(tree_rect.max.x + gap, rect.min.y), rect.max);
                let dir = self.panels[index].directory.clone();
                let hidden = self.panels[index].hidden().0;
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tree_rect).id_salt(("tc-tree", index)));
                if let Some(path) = self.tc.trees[index].show(&mut child, &dir, hidden) {
                    self.panels[index].navigate(path);
                    self.active = index;
                }
            }
        }
        ui.allocate_rect(full, egui::Sense::hover());
        rects
            .iter()
            .enumerate()
            .map(|(i, r)| ui.new_child(egui::UiBuilder::new().max_rect(*r).id_salt(("tc-pane", i)).layout(egui::Layout::top_down(egui::Align::Min))))
            .collect()
    }

    /// The quick-view panel shown instead of a file list.
    pub fn show_quick_panel(&mut self, ui: &mut egui::Ui, index: usize) {
        ui.horizontal(|ui| {
            ui.heading(if index == 0 { "Links · snelweergave" } else { "Rechts · snelweergave" });
            if ui.button("Sluiten").clicked() {
                self.panels[index].view = View::Full;
            }
        });
        self.quick_content(ui);
    }

    fn quick_content(&mut self, ui: &mut egui::Ui) {
        match &self.tc.quick {
            Some((path, quick)) => {
                ui.small(path.display().to_string());
                egui::ScrollArea::both().id_salt("quick").auto_shrink([false, false]).show(ui, |ui| match quick {
                    Quick::Text(text) => {
                        ui.add(egui::Label::new(egui::RichText::new(text.as_str()).monospace()).extend());
                    }
                    Quick::Image(texture) => {
                        ui.add(egui::Image::new(texture).max_width(ui.available_width()).shrink_to_fit());
                    }
                    Quick::Message(m) => {
                        ui.label(m.as_str());
                    }
                });
            }
            None => {
                ui.label("Zet de cursor in het andere paneel op een bestand.");
            }
        }
    }

    /// Panel events other than preview: context-menu commands, tree clicks, drag and drop.
    pub fn panel_events(&mut self, index: usize, command: Option<String>, other: Option<PathBuf>, drop: Option<(Vec<PathBuf>, PathBuf)>, context: &egui::Context) {
        if let Some(command) = command {
            self.active = index;
            self.menu_action(MenuAction::Run(command), context);
        }
        if (other.is_some() || drop.is_some()) && !self.need_local() {
            return;
        }
        if let Some(path) = other {
            self.panels[1 - index].navigate(path);
        }
        if let Some((sources, destination)) = drop {
            let moving = context.input(|i| i.modifiers.shift);
            if self.pending.is_none() && !sources.is_empty() && !sources.iter().any(|s| destination.starts_with(s)) {
                self.dialog = Some(crate::Dialog::Transfer { sources, destination, moving, conflict: crate::operations::Conflict::Stop });
            } else {
                self.status = "Slepen niet mogelijk (taak bezig of map in zichzelf)".into();
            }
        }
    }

    /// Files dropped from Finder copy into the active panel (after confirmation).
    pub fn external_drops(&mut self, context: &egui::Context) {
        let dropped: Vec<PathBuf> = context.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if dropped.is_empty() || !self.panels_unblocked() || self.has_browser() {
            return;
        }
        let destination = self.panels[self.active].directory.clone();
        self.dialog = Some(crate::Dialog::Transfer { sources: dropped, destination, moving: false, conflict: crate::operations::Conflict::Stop });
    }

    /// All TC windows: dialogs, settings, command browser, separate quick view.
    pub fn tc_windows(&mut self, context: &egui::Context) {
        self.show_win(context);
        self.show_settings(context);
        self.show_command_browser(context);
        if self.tc.quick_window {
            let mut open = true;
            egui::Window::new("Snelweergave").open(&mut open).default_size([500.0, 400.0]).show(context, |ui| self.quick_content(ui));
            self.tc.quick_window = open;
        }
        if let Some(filter) = self.tc.palette.clone() {
            let mut filter = filter;
            let mut open = true;
            let mut run = None;
            egui::Window::new("Hoofdmenu (F10) — typ om te zoeken").open(&mut open).anchor(egui::Align2::CENTER_TOP, [0.0, 40.0]).show(context, |ui| {
                let r = ui.text_edit_singleline(&mut filter);
                r.request_focus();
                let f = filter.to_lowercase();
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    for (name, _, help) in commands::catalog().into_iter().filter(|(n, _, h)| not_applicable(n).is_none() && (n.to_lowercase().contains(&f) || h.to_lowercase().contains(&f))).take(60) {
                        if ui.button(format!("{help}  ({name})")).clicked() {
                            run = Some(name.to_string());
                        }
                    }
                });
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    run = commands::catalog().into_iter().find(|(n, _, h)| n.to_lowercase().contains(&f) || h.to_lowercase().contains(&f)).map(|(n, _, _)| n.to_string());
                }
            });
            self.tc.palette = (open && run.is_none()).then_some(filter);
            if let Some(name) = run {
                self.run_command(&name, context);
            }
        }
    }

    fn show_win(&mut self, context: &egui::Context) {
        let Some(mut win) = self.tc.win.take() else { return };
        let mut open = true;
        let mut done = false;
        let mut action: Option<MenuAction> = None;
        let mut input_done: Option<(Input, String)> = None;
        let mut job: Option<SysJob> = None;
        let mut sys_now: Option<SysJob> = None;
        let title = match &win {
            Win::SelectGroup { mark: true, .. } => "Groep selecteren".to_string(),
            Win::SelectGroup { .. } => "Groep deselecteren".to_string(),
            Win::Input { title, .. } | Win::Text { title, .. } | Win::Menu { title, .. } => title.clone(),
            Win::Attributes(_) => "Attributen wijzigen".into(),
            Win::CdTree => "Map kiezen (boom)".into(),
            Win::Split { .. } => "Bestand splitsen".into(),
            Win::Crc { .. } => "Controlesommen maken".into(),
            Win::Encode { .. } => "Coderen (MIME/UUE/XXE)".into(),
            Win::Share { .. } => "Delen".into(),
            Win::Encoding => "Codering (viewer en ZIP-namen)".into(),
        };
        let enter = context.input(|i| i.key_pressed(egui::Key::Enter));
        let active = self.active;
        let other_dir = self.panels[1 - active].directory.clone();
        form::window(context, &title).id(egui::Id::new("tc-win")).open(&mut open).default_width(520.0).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(context, |ui| match &mut win {
            Win::SelectGroup { side, mark, what, text } => {
                let r = form::text_row(ui, "Masker(s)", text, "*.txt *.md | ~*");
                r.request_focus();
                form::note(ui, &format!("Gescheiden door spatie of ; — uitsluiten na |. Geldt voor: {what:?}"));
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "OK", true, false)).clicked() || (enter && r.lost_focus()) {
                    let (s, m, w, t) = (*side, *mark, *what, text.clone());
                    action = Some(MenuAction::Run(format!("\u{2}{s}{}{:?}\u{3}{t}", m as u8, w)));
                    done = true;
                }
            }
            Win::Input { label, value, action: a, .. } => {
                ui.label(label.as_str());
                let r = ui.add(form::field(value, ""));
                r.request_focus();
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "OK", true, false)).clicked() || (enter && r.lost_focus()) {
                    input_done = Some((a.clone(), value.clone()));
                    done = true;
                }
            }
            Win::Text { title, text, print } => {
                egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    egui::ScrollArea::both().max_height(440.0).show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut text.as_str()).code_editor().frame(false).desired_width(f32::INFINITY));
                    });
                });
                ui.add_space(6.0);
                form::actions(ui, |ui| {
                    if form::primary(ui, if *print { "Afdrukken" } else { "Afdrukken…" }, true, false).clicked() {
                        job = Some(SysJob::PrintText(title.clone(), text.clone()));
                        done = true;
                    }
                    if form::secondary(ui, "Kopiëren").clicked() {
                        ui.ctx().copy_text(text.clone());
                    }
                });
            }
            Win::Menu { items, .. } => {
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    for (label, a) in items.iter() {
                        let button = egui::Button::new((label.as_str(), egui::Atom::grow())).frame(false).min_size(egui::vec2(ui.available_width(), 26.0));
                        if ui.add(button).clicked() {
                            action = Some(a.clone());
                            done = true;
                        }
                    }
                });
            }
            Win::Attributes(form) => {
                let AttrForm { paths, mode, hidden, locked, date, owner, group, recursive, tc } = form.as_mut();
                form::note(ui, &format!("{} items · eerste: {}", paths.len(), form::short_path(&paths[0])));
                form::section(ui, "Eigenschappen", |ui| {
                    form::text_row(ui, "Rechten", mode, "octaal, bv. 644 — leeg = ongewijzigd");
                    for (label, value) in [("Verborgen (Finder)", &mut *hidden), ("Geschermd (uchg)", &mut *locked)] {
                        form::row(ui, label, |ui| form::segmented(ui, value, &[(None, "Ongewijzigd"), (Some(true), "Aan"), (Some(false), "Uit")]));
                    }
                    form::text_row(ui, "Wijzigingsdatum", date, "JJJJ-MM-DD UU:MM:SS — leeg = ongewijzigd");
                    form::row(ui, "Eigenaar / groep", |ui| {
                        let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                        ui.add(form::field(owner, "eigenaar").desired_width(half));
                        ui.add(form::field(group, "groep").desired_width(half));
                    });
                    ui.checkbox(recursive, "Ook inhoud van geselecteerde mappen");
                });
                form::section(ui, "Of TC-syntax", |ui| {
                    form::text_row(ui, "Parameters", tc, "cm_SetAttrib, bv. +h -l 2024-01-31");
                    form::note(ui, "Ingevuld gaat dit voor de velden hierboven.");
                });
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "Toepassen…", true, false)).clicked() {
                    let change = if tc.trim().is_empty() { Self::form_change(mode, *hidden, *locked, date, owner, group, *recursive) } else { crate::attributes::parse_tc(tc) };
                    match change {
                        Ok(change) => {
                            job = Some(SysJob::Attributes(paths.clone(), change));
                            done = true;
                        }
                        Err(e) => form::error(ui, &e.to_string()),
                    }
                }
            }
            Win::CdTree => {
                let dir = self.panels[active].directory.clone();
                let hidden = self.panels[active].hidden().0;
                if let Some(path) = self.tc.trees[active].show(ui, &dir, hidden) {
                    action = Some(MenuAction::Navigate(active, path));
                    done = true;
                }
            }
            Win::Split { path, size } => {
                form::section(ui, "Splitsen", |ui| {
                    form::row(ui, "Bestand", |ui| ui.label(form::short_path(path)));
                    form::row(ui, "Doel", |ui| ui.label(form::short_path(&other_dir)));
                    form::row(ui, "Deelgrootte", |ui| {
                        egui::ComboBox::from_id_salt("split-size").selected_text("Voorkeuze").show_ui(ui, |ui| {
                            for (preset, _) in crate::split::preset_sizes() {
                                ui.selectable_value(size, preset.to_string(), *preset);
                            }
                        });
                        ui.add(form::field(size, "bv. 1440k of 100M"));
                    });
                });
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "Splitsen…", true, false)).clicked() {
                    match crate::split::parse_size(size) {
                        Ok(bytes) => {
                            job = Some(SysJob::Split(path.clone(), other_dir.clone(), bytes));
                            done = true;
                        }
                        Err(e) => form::error(ui, &e.to_string()),
                    }
                }
            }
            Win::Crc { sources, algorithm, per_file, name } => {
                form::note(ui, &format!("{} bronnen · uitvoer in {}", sources.len(), form::short_path(&other_dir)));
                form::section(ui, "Controlesom", |ui| {
                    let options: Vec<(usize, &str)> = crate::checksums::Algorithm::ALL.iter().enumerate().map(|(i, a)| (i, a.label())).collect();
                    form::row(ui, "Algoritme", |ui| form::segmented(ui, algorithm, &options));
                    ui.checkbox(per_file, "Eén controlebestand per bestand");
                    if !*per_file {
                        form::text_row(ui, "Naam", name, "zonder extensie");
                    }
                });
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "Maken…", true, false)).clicked() {
                    let algorithm = crate::checksums::Algorithm::ALL[*algorithm];
                    let root = self.panels[active].directory.clone();
                    let destination = if *per_file { other_dir.clone() } else { other_dir.join(format!("{name}.{}", algorithm.extension())) };
                    job = Some(SysJob::CrcCreate { sources: sources.clone(), root, destination, algorithm, per_file: *per_file });
                    done = true;
                }
            }
            Win::Encode { paths, format } => {
                form::note(ui, &format!("{} bestanden → {}", paths.len(), form::short_path(&other_dir)));
                form::section(ui, "Codering", |ui| {
                    form::row(ui, "Formaat", |ui| form::segmented(ui, format, &[(0, "MIME (Base64)"), (1, "UUE"), (2, "XXE")]));
                });
                ui.add_space(6.0);
                if form::actions(ui, |ui| form::primary(ui, "Coderen…", true, false)).clicked() {
                    let f = [crate::codec::Format::Mime, crate::codec::Format::Uue, crate::codec::Format::Xxe][*format];
                    job = Some(SysJob::Encode(paths.clone(), other_dir.clone(), f));
                    done = true;
                }
            }
            Win::Share { paths } => {
                form::note(ui, &format!("{} items delen via:", paths.len()));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (service, icon, label) in [("airdrop", egui_phosphor::regular::BROADCAST, "AirDrop"), ("mail", egui_phosphor::regular::ENVELOPE_SIMPLE, "Mail"), ("messages", egui_phosphor::regular::CHAT_CIRCLE, "Berichten")] {
                        let button = egui::Button::new((egui::RichText::new(icon).size(18.0), label)).min_size(egui::vec2(120.0, 32.0));
                        if ui.add(button).clicked() {
                            sys_now = Some(SysJob::Share(paths.clone(), service.into()));
                            done = true;
                        }
                    }
                });
            }
            Win::Encoding => {
                form::section(ui, "Tekstviewer (F3)", |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for e in crate::encoding::ALL {
                    if ui.radio(self.tc.viewer_encoding == Some(*e), crate::encoding::label(*e)).clicked() {
                        self.tc.viewer_encoding = Some(*e);
                        self.reencode_preview();
                    }
                }
                if ui.radio(self.tc.viewer_encoding.is_none(), "Automatisch herkennen").clicked() {
                    self.tc.viewer_encoding = None;
                    self.reencode_preview();
                }
                });
                let changed = form::section(ui, "ZIP-namen zonder UTF-8-markering", |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let mut changed = false;
                    for (i, e) in crate::encoding::ZIP_NAME_CHOICES.iter().enumerate() {
                        changed |= ui.radio_value(&mut self.tc.config.zip_names, i, crate::encoding::label(*e)).clicked();
                    }
                    form::note(ui, "Geldige UTF-8 blijft UTF-8.");
                    changed
                });
                if changed {
                    crate::encoding::set_zip_names(self.tc.config.zip_names);
                    self.config_changed();
                    if self.archive.is_some() || self.other_archive.is_some() {
                        self.status = "Heropen het archief om de namen met de nieuwe codetabel te zien".into();
                    }
                }
            }
        });
        if open && !done {
            self.tc.win = Some(win);
        }
        if let Some(job) = job {
            self.confirm(crate::work::Work::System(job));
        }
        if let Some(job) = sys_now {
            self.sys(job, context);
        }
        if let Some((a, value)) = input_done {
            self.finish_input(a, value, context);
        }
        match action {
            Some(MenuAction::Run(line)) if line.starts_with('\u{2}') => {
                // Encoded select-group result: side, mark, what, mask.
                let body = &line[1..];
                let (head, mask) = body.split_once('\u{3}').unwrap_or((body, ""));
                let side = head[0..1].parse().unwrap_or(active);
                let mark = &head[1..2] == "1";
                let what = match &head[2..] {
                    "Files" => commands::What::Files,
                    "Folders" => commands::What::Folders,
                    "Configured" => commands::What::Configured,
                    _ => commands::What::Both,
                };
                self.select_with_mask(side, mark, what, mask);
            }
            Some(a) => self.menu_action(a, context),
            None => {}
        }
    }

    pub fn reencode_preview(&mut self) {
        let Some(preview) = &mut self.preview else { return };
        let Ok(bytes) = std::fs::read(&preview.path).map(|mut b| {
            b.truncate(4 << 20);
            b
        }) else {
            return;
        };
        let encoding = self.tc.viewer_encoding.unwrap_or_else(|| crate::encoding::detect(&bytes));
        preview.text = crate::encoding::decode(&bytes, encoding);
    }

    #[allow(clippy::too_many_arguments)]
    fn form_change(mode: &str, hidden: Option<bool>, locked: Option<bool>, date: &str, owner: &str, group: &str, recursive: bool) -> std::io::Result<crate::attributes::Change> {
        let mut change = crate::attributes::Change { hidden, locked, recursive, ..Default::default() };
        if !mode.trim().is_empty() {
            let bits = u32::from_str_radix(mode.trim(), 8).map_err(|_| std::io::Error::other("Rechten moeten octaal zijn, bv. 644"))?;
            if bits > 0o7777 {
                return Err(std::io::Error::other("Rechten maximaal 7777"));
            }
            change.mode = Some((bits, 0o7777));
        }
        if !date.trim().is_empty() {
            let text = date.trim().replacen(' ', " ", 1);
            let parsed = crate::attributes::parse_tc(&text)?;
            change.modified = parsed.modified;
        }
        if !owner.trim().is_empty() {
            change.owner = Some(owner.trim().into());
        }
        if !group.trim().is_empty() {
            change.group = Some(group.trim().into());
        }
        Ok(change)
    }

    fn show_settings(&mut self, context: &egui::Context) {
        let Some(mut page) = self.tc.settings else { return };
        let before = serde_json::to_string(&self.tc.config).unwrap_or_default();
        let mut open = true;
        let mut run: Option<String> = None;
        form::window(context, "Configuratie").id(egui::Id::new("settings")).open(&mut open).default_size([880.0, 600.0]).min_width(760.0).show(context, |ui| {
            let v = ui.visuals().clone();
            use egui::AtomExt;
            let body = (ui.ctx().content_rect().height() * 0.62).max(260.0);
            ui.horizontal_top(|ui| {
                // Sidebar: icon + label rows, the current page filled with the accent colour.
                egui::Frame::new().fill(v.faint_bg_color).corner_radius(8).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                    ui.set_width(180.0);
                    egui::ScrollArea::vertical().id_salt("settings-pages").max_height(body + 40.0).show(ui, |ui| ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        for (p, icon, label) in PAGES {
                            let on = page == *p;
                            let color = if on { egui::Color32::WHITE } else { v.text_color() };
                            let button = egui::Button::new((egui::RichText::new(*icon).color(if on { color } else { v.hyperlink_color }).atom_size(egui::vec2(18.0, 14.0)), egui::RichText::new(*label).color(color), egui::Atom::grow()))
                                .fill(if on { v.selection.stroke.color } else { egui::Color32::TRANSPARENT })
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(6)
                                .min_size(egui::vec2(168.0, 26.0));
                            if ui.add(button).clicked() {
                                page = *p;
                            }
                        }
                    }));
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    let title = PAGES.iter().find(|(p, _, _)| *p == page).map_or("", |(_, _, l)| *l);
                    ui.label(egui::RichText::new(title).size(18.0).strong());
                    egui::ScrollArea::vertical().id_salt(("settings-body", page as u8)).max_height(body).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let c = &mut self.tc.config;
                    match page {
                        Page::Layout => {
                            form::section(ui, "Balken", |ui| {
                                ui.checkbox(&mut c.button_bar, "Knoppenbalk");
                                ui.checkbox(&mut c.button_bar2, "Verticale knoppenbalk");
                                ui.checkbox(&mut c.drive_buttons, "Volumeknoppen");
                                ui.checkbox(&mut c.two_drive_bars, "Twee volumeknoppenbalken (per paneel)");
                                ui.checkbox(&mut c.flat_buttons, "Platte knoppen");
                                ui.checkbox(&mut c.command_line, "Opdrachtregel");
                                ui.checkbox(&mut c.key_buttons, "Functietoetsknoppen");
                            });
                            form::section(ui, "Paneel", |ui| {
                                ui.checkbox(&mut c.drive_combo, "Volumekeuzelijst");
                                ui.checkbox(&mut c.cur_dir, "Huidige map tonen");
                                ui.checkbox(&mut c.breadcrumbs, "Broodkruimelpad");
                                ui.checkbox(&mut c.hist_hot_buttons, "Geschiedenis-/favorietenknoppen");
                                ui.checkbox(&mut c.tab_header, "Kolomkoppen");
                                ui.checkbox(&mut c.status_bar, "Statusregel per paneel");
                                ui.checkbox(&mut c.flat_interface, "Platte interface");
                            });
                            form::section(ui, "Verdeling", |ui| {
                                ui.checkbox(&mut c.vertical, "Panelen boven elkaar");
                                form::row(ui, "Links/rechts", |ui| ui.add(egui::Slider::new(&mut c.split, 0.0..=1.0)));
                                form::row(ui, "Mappenboom", |ui| { form::segmented(ui, &mut c.separate_tree, &[(0, "Uit"), (1, "Eén"), (2, "Per paneel")]); });
                            });
                        }
                        Page::Display => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.dark, "Donkere modus");
                                ui.checkbox(&mut c.tooltips, "Tooltips met bestandsinfo");
                                ui.checkbox(&mut c.select_folders, "Selecteren met +/* ook voor mappen");
                                if ui.button("Verborgen bestanden aan/uit").clicked() {
                                    run = Some("cm_SwitchHidSys".into());
                                }
                            });
                        }
                        Page::Icons => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.icons, "Pictogrammen");
                                ui.checkbox(&mut c.overlay_icons, "Overlaypictogrammen (link/geschermd)");
                            });
                        }
                        Page::Font => {
                            form::section(ui, "Lettergrootte", |ui| {
                                form::row(ui, "Zoom", |ui| ui.add(egui::Slider::new(&mut c.zoom, 0.5..=3.0)));
                            });
                        }
                        Page::Colors => {
                            form::section(ui, "Kleuren per bestandstype", |ui| {
                                ui.checkbox(&mut c.colors_on, "Kleuren per bestandstype gebruiken");
                                edit_list(ui, "colors", &mut c.colors, |ui, r| {
                                    ui.add(form::field(&mut r.mask, "*.rs *.toml").desired_width(240.0));
                                    egui::color_picker::color_edit_button_srgb(ui, &mut r.color);
                                });
                            });
                        }
                        Page::Tabs => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.dir_tabs, "Maptabs tonen");
                            });
                        }
                        Page::Columns => {
                            form::section(ui, "Kolomsets", |ui| {
                                edit_list(ui, "columns", &mut c.column_sets, |ui, s| {
                                    ui.add(form::field(&mut s.name, "Naam").desired_width(110.0));
                                    for column in config::Column::ALL {
                                        let mut on = s.columns.contains(&column);
                                        if ui.checkbox(&mut on, column.label()).changed() {
                                            if on {
                                                s.columns.push(column);
                                            } else {
                                                s.columns.retain(|x| *x != column);
                                            }
                                        }
                                    }
                                });
                            });
                        }
                        Page::ViewModes => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.auto_view_modes, "Automatisch wisselen op padmasker");
                                let sets: Vec<String> = c.column_sets.iter().map(|s| s.name.clone()).collect();
                                edit_list(ui, "viewmodes", &mut c.view_modes, |ui, m| {
                                    ui.add(form::field(&mut m.name, "Naam").desired_width(100.0));
                                    egui::ComboBox::from_id_salt("vm-cols").selected_text(sets.get(m.columns).cloned().unwrap_or_else(|| "(ongewijzigd)".into())).show_ui(ui, |ui| {
                                        ui.selectable_value(&mut m.columns, usize::MAX, "(ongewijzigd)");
                                        for (i, n) in sets.iter().enumerate() {
                                            ui.selectable_value(&mut m.columns, i, n);
                                        }
                                    });
                                    ui.checkbox(&mut m.colors, "kleuren");
                                    ui.checkbox(&mut m.icons, "pictogrammen");
                                    ui.add(form::field(&mut m.auto_path, "padmasker, bv. */Foto*").desired_width(140.0));
                                });
                            });
                        }
                        Page::Language => {
                            form::section(ui, "Menutaal", |ui| {
                                form::segmented(ui, &mut c.language_en, &[(false, "Nederlands"), (true, "English")]);
                                form::note(ui, "Opdrachtomschrijvingen komen uit TOTALCMD.INC en zijn Engels.");
                            });
                        }
                        Page::Operation => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.quick_search_letters, "Letters typen start snel zoeken (anders: naar opdrachtregel)");
                                ui.checkbox(&mut c.sync_change_dir, "Synchroon van map wisselen");
                                ui.checkbox(&mut c.select_folders, "Groepselectie ook voor mappen");
                            });
                            form::section(ui, "Updates", |ui| {
                                ui.checkbox(&mut c.check_updates, "Dagelijks controleren op een nieuwe versie");
                                form::note(ui, "Vraagt bij GitHub het nieuwste versienummer op; GitHub ziet daarbij je IP-adres. Er wordt niets gedownload of geïnstalleerd.");
                                if ui.button("Nu controleren").clicked() {
                                    run = Some("cm_CheckForUpdates".into());
                                }
                            });
                        }
                        Page::Viewer => {
                            form::section(ui, "Externe programma's", |ui| {
                                ui.checkbox(&mut c.use_ext_viewer, "Externe viewer voor F3");
                                form::text_row(ui, "Viewer", &mut c.ext_viewer, "open -a Preview %P");
                                ui.checkbox(&mut c.use_ext_editor, "Externe editor voor F4");
                                form::text_row(ui, "Editor", &mut c.ext_editor, "open -a TextEdit %P");
                                ui.checkbox(&mut c.use_ext_diff, "Extern vergelijkprogramma");
                                form::text_row(ui, "Vergelijken", &mut c.ext_diff, "opendiff %1 %2");
                                form::note(ui, "%P = pad, %N = naam, %D = map, %1/%2 = twee bestanden. Voorbeeld: open -a TextEdit %P");
                            });
                            form::section(ui, "Tekst", |ui| {
                                form::text_row(ui, "Tekstextensies", &mut c.text_ext, "voor vergelijken");
                                if ui.button("Tekstcodering viewer…").clicked() {
                                    run = Some("cm_SwitchArchiveEncoding".into());
                                }
                            });
                        }
                        Page::Copy => {
                            form::section(ui, "Kopiëren en verwijderen", |ui| {
                                ui.label("Verwijderen gaat altijd naar de prullenmand; kopiëren vraagt per conflict wat te doen.");
                                form::note(ui, "Verplaatsen tussen volumes: kopie + SHA-256-verificatie, daarna bron naar prullenmand.");
                            });
                        }
                        Page::Refresh => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.watch, "Mappen bewaken en automatisch vernieuwen");
                            });
                        }
                        Page::QuickSearch => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.quick_search_contains, "Ook midden in de naam zoeken");
                                ui.checkbox(&mut c.quick_filter, "Snel zoeken filtert de lijst");
                            });
                        }
                        Page::Ftp => {
                            form::section(ui, "", |ui| {
                                form::text_row(ui, "ASCII-extensies", &mut c.ftp_ascii_ext, "voor ASCII-modus (auto)");
                                if ui.button("Verbindingen beheren…").clicked() {
                                    run = Some("cm_FtpConnect".into());
                                }
                            });
                        }
                        Page::Plugins => {
                            form::section(ui, "", |ui| {
                                form::note(ui, "Vernier-plugins zijn losse programma's (zie Gereedschappen → Plugins). Windows-WCX/WFX/WLX/WDX-DLL's kunnen op macOS niet laden.");
                                if ui.button("Pluginbeheer openen").clicked() {
                                    run = Some("\u{4}plugins".into());
                                }
                            });
                        }
                        Page::Thumbnails => {
                            form::section(ui, "", |ui| {
                                form::row(ui, "Grootte", |ui| ui.add(egui::Slider::new(&mut c.thumb_size, 24.0..=256.0)));
                            });
                        }
                        Page::Log => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.log, "Opdrachten loggen");
                                let mut text = c.log_file.display().to_string();
                                if form::text_row(ui, "Bestand", &mut text, "pad naar logbestand").changed() {
                                    c.log_file = PathBuf::from(text);
                                }
                            });
                        }
                        Page::Ignore => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.ignore_on, "Negeerlijst gebruiken");
                                let mut text = c.ignore.join("\n");
                                form::note(ui, "Eén masker per regel (bv. .DS_Store, *.tmp, node_modules\\)");
                                if ui.add(egui::TextEdit::multiline(&mut text).desired_rows(8).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace)).changed() {
                                    c.ignore = text.lines().map(str::to_string).collect();
                                }
                            });
                        }
                        Page::History => {
                            form::section(ui, "", |ui| {
                                form::row(ui, "Mapgeschiedenis", |ui| ui.add(egui::Slider::new(&mut c.history_limit, 5..=200)));
                                if ui.button("Opdrachtgeschiedenis wissen").clicked() {
                                    c.cmd_history.clear();
                                }
                            });
                        }
                        Page::Packer => {
                            form::section(ui, "", |ui| {
                                form::row(ui, "Standaardformaat", |ui| {
                                    let formats = ["zip", "tar", "tgz", "7z"];
                                    let mut chosen = formats.iter().position(|f| *f == c.packer).unwrap_or(usize::MAX);
                                    let options: Vec<(usize, &str)> = formats.iter().copied().enumerate().collect();
                                    if form::segmented(ui, &mut chosen, &options) {
                                        c.packer = formats[chosen].to_string();
                                    }
                                });
                            });
                        }
                        Page::Confirmation => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.confirm_exit, "Bevestigen bij afsluiten");
                                form::note(ui, "Bestandswijzigingen worden altijd bevestigd; dat is niet uit te zetten.");
                            });
                        }
                        Page::SavePos => {
                            form::section(ui, "", |ui| {
                                ui.checkbox(&mut c.save_window, "Vensterpositie bewaren");
                            });
                        }
                        Page::Buttons => {
                            ui.horizontal(|ui| {
                                if ui.button("Standaard herstellen").clicked() {
                                    c.buttons = config::default_buttons();
                                    c.buttons2 = config::default_buttons2();
                                }
                                if ui.button("Exporteren naar .BAR (klembord)").clicked() {
                                    ui.ctx().copy_text(config::write_bar(&c.buttons));
                                }
                            });
                            form::section(ui, "Knoppenbalk", |ui| {
                                form::note(ui, "Lege opdracht = scheidingslijn.");
                                edit_list(ui, "bar1", &mut c.buttons, button_row);
                            });
                            form::section(ui, "Verticale knoppenbalk", |ui| {
                                edit_list(ui, "bar2", &mut c.buttons2, button_row);
                            });
                        }
                        Page::Hotkeys => {
                            form::section(ui, "Eigen sneltoetsen", |ui| {
                                form::note(ui, "Toetsnotatie: Ctrl+Shift+F5, Cmd+K, Alt+F1 … Eigen toetsen gaan voor de standaardtoetsen.");
                                edit_list(ui, "hotkeys", &mut c.hotkeys, |ui, h| {
                                    ui.add(form::field(&mut h.key, "Ctrl+K").desired_width(110.0));
                                    ui.add(form::field(&mut h.command, "cm_…").desired_width(260.0));
                                    if !h.key.is_empty() && commands::parse_key(&h.key).is_none() {
                                        ui.label(egui::RichText::new(egui_phosphor::regular::WARNING_CIRCLE).color(ui.visuals().error_fg_color)).on_hover_text("Onbekende toetsnotatie");
                                    }
                                });
                            });
                        }
                        Page::UserMenu => {
                            form::section(ui, "", |ui| edit_list(ui, "usermenu", &mut c.user_menu, button_row));
                        }
                        Page::Associations => {
                            form::section(ui, "", |ui| {
                                form::note(ui, "Masker → opdrachten (met %P). Leeg = standaard-app/interne viewer/editor.");
                                edit_list(ui, "assoc", &mut c.associations, |ui, a| {
                                    ui.add(form::field(&mut a.mask, "*.md").desired_width(90.0));
                                    ui.add(form::field(&mut a.open, "Openen").desired_width(150.0));
                                    ui.add(form::field(&mut a.view, "Bekijken (F3)").desired_width(150.0));
                                    ui.add(form::field(&mut a.edit, "Bewerken (F4)").desired_width(150.0));
                                });
                            });
                        }
                    }
                    });
                    ui.add_space(10.0);
                    form::actions(ui, |ui| {
                        if form::primary(ui, "Opslaan", true, false).on_hover_text("Instellingen naar schijf schrijven").clicked() {
                            run = Some("cm_ConfigSaveSettings".into());
                        }
                        form::note(ui, "Wijzigingen gelden direct.");
                    });
                });
            });
        });
        self.tc.settings = open.then_some(page);
        if serde_json::to_string(&self.tc.config).unwrap_or_default() != before {
            self.config_changed();
        }
        if !open {
            self.persist();
        }
        match run.as_deref() {
            Some("\u{4}plugins") => {
                let mut toolbox = crate::toolbox::Toolbox::at("plugins");
                toolbox.connections = self.connections.clone();
                self.toolbox = Some(toolbox);
            }
            Some(name) => self.run_command(name, context),
            None => {}
        }
    }

    fn show_command_browser(&mut self, context: &egui::Context) {
        let Some(mut filter) = self.tc.browser.take() else { return };
        let mut open = true;
        let mut run = None;
        let mut add_button = None;
        let mut add_key = None;
        form::window(context, "Opdrachtenoverzicht").id(egui::Id::new("command-browser")).open(&mut open).default_size([760.0, 520.0]).show(context, |ui| {
            use egui_phosphor::regular as ph;
            ui.horizontal(|ui| {
                let key_width = 180.0;
                ui.add(form::field(&mut filter, &format!("{}  Zoek op naam of omschrijving", ph::MAGNIFYING_GLASS)).desired_width(ui.available_width() - key_width - 8.0));
                ui.add(form::field(&mut self.tc.browser_key, "Toets, bv. Ctrl+K").desired_width(key_width)).on_hover_text("Toets voor de knop ‘Toewijzen’ in de lijst");
            });
            let f = filter.to_lowercase();
            let rows: Vec<_> = commands::catalog().into_iter().filter(|(n, _, h)| n.to_lowercase().contains(&f) || h.to_lowercase().contains(&f)).collect();
            let params = format!("Met parameters (opdrachtregel/knoppen): {}", commands::PARAM_COMMANDS.join(" "));
            let summary = egui::RichText::new(format!("{} van {} opdrachten · {params}", rows.len(), commands::catalog().len())).small().color(ui.visuals().weak_text_color());
            ui.add(egui::Label::new(summary).truncate()).on_hover_text(params);
            ui.add_space(4.0);
            let weak = ui.visuals().weak_text_color();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 24.0, rows.len(), |ui, range| {
                for (name, id, help) in &rows[range] {
                    ui.horizontal(|ui| {
                        let reason = not_applicable(name);
                        if ui.add_enabled_ui(reason.is_none(), |ui| icon_button(ui, ph::PLAY, "Uitvoeren")).inner.clicked() {
                            run = Some(name.to_string());
                        }
                        if icon_button(ui, ph::PLUS_SQUARE, "Aan knoppenbalk toevoegen").clicked() {
                            add_button = Some((name.to_string(), help.to_string()));
                        }
                        if icon_button(ui, ph::KEYBOARD, "Toets hierboven toewijzen").clicked() {
                            add_key = Some(name.to_string());
                        }
                        ui.allocate_ui_with_layout(egui::vec2(230.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(230.0);
                            ui.add(egui::Label::new(egui::RichText::new(*name).monospace()).truncate()).on_hover_text(format!("{name} ({id})"));
                        });
                        if let Some(r) = reason {
                            ui.label(egui::RichText::new(r).small().color(weak));
                        }
                        ui.add(egui::Label::new(*help).truncate());
                    });
                }
            });
        });
        if open {
            self.tc.browser = Some(filter);
        }
        if let Some((command, help)) = add_button {
            let label = help.split(": ").last().unwrap_or(&help).chars().take(14).collect();
            self.tc.config.buttons.push(Button { label, command, params: String::new() });
            self.tc.config.button_bar = true;
            self.config_changed();
        }
        if let Some(command) = add_key {
            let key = self.tc.browser_key.trim().to_string();
            if commands::parse_key(&key).is_some() {
                self.tc.config.hotkeys.retain(|h| !h.key.eq_ignore_ascii_case(&key));
                self.tc.config.hotkeys.push(config::Hotkey { key: key.clone(), command: command.clone() });
                self.status = format!("{key} → {command}");
                self.config_changed();
            } else {
                self.status = "Vul eerst een geldige toets in, bv. Ctrl+K".into();
            }
        }
        if let Some(name) = run {
            self.run_command(&name, context);
        }
    }

    /// Search box for the text viewer; returns the char range of the next match after `from`.
    pub fn viewer_find(text: &str, needle: &str, from: usize) -> Option<(usize, usize)> {
        if needle.is_empty() {
            return None;
        }
        let lower = text.to_lowercase();
        let needle = needle.to_lowercase();
        let byte_from = lower.char_indices().nth(from).map_or(lower.len(), |(b, _)| b);
        let hit = lower[byte_from..].find(&needle).map(|b| b + byte_from).or_else(|| lower.find(&needle))?;
        let start = lower[..hit].chars().count();
        Some((start, start + needle.chars().count()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_sections_cover_every_applicable_command() {
        let in_menus: std::collections::HashSet<&str> = sections()
            .iter()
            .filter(|(s, _)| MENUS.iter().any(|(_, _, w)| w.contains(&s.as_str())))
            .flat_map(|(_, items)| items.iter().map(|(n, _)| *n))
            .collect();
        for (name, _, _) in commands::catalog() {
            assert!(in_menus.contains(name) || not_applicable(name).is_some(), "{name} ontbreekt in het hoofdmenu");
        }
        assert_eq!(App::viewer_find("aXb xb", "xB", 2), Some((4, 6)));
        assert_eq!(App::viewer_find("aXb", "x", 2), Some((1, 2)));
    }
}
