//! Shared look for tool and settings windows: grouped cards, label/field rows, notes,
//! warning callouts, segmented controls and a right-aligned action row.
use eframe::egui::{self, Align, Color32, Layout, Margin, RichText, Stroke, Ui};
use egui_phosphor::regular as ph;
use std::path::Path;

const LABEL_WIDTH: f32 = 130.0;

/// A tool window: rounded card with roomy margins, no collapse arrow.
pub fn window<'a>(context: &egui::Context, title: &'a str) -> egui::Window<'a> {
    let style = context.style();
    egui::Window::new(title)
        .collapsible(false)
        .frame(egui::Frame::window(&style).inner_margin(Margin::same(16)).corner_radius(12))
}

/// `~` instead of the home directory, as the window title does.
pub fn short_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() && rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) if !home.as_os_str().is_empty() => Path::new("~").join(rest).display().to_string(),
        _ => path.display().to_string(),
    }
}

/// Small heading plus a rounded card that holds related rows.
pub fn section<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let v = ui.visuals().clone();
    ui.add_space(6.0);
    // An empty title: the card needs no heading of its own (e.g. the page title already says it).
    if !title.is_empty() {
        ui.label(RichText::new(title).small().strong().color(v.weak_text_color()));
        ui.add_space(2.0);
    }
    egui::Frame::new()
        .fill(v.faint_bg_color)
        .stroke(Stroke::new(1.0_f32, v.window_stroke.color))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .inner
}

/// A label in a fixed left column, the control(s) to its right.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        // 30pt: the height of a padded field or a segmented control, so the label centres on it.
        ui.allocate_ui_with_layout(egui::vec2(LABEL_WIDTH, 30.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.add(egui::Label::new(label).truncate());
        });
        add(ui)
    })
    .inner
}

/// A labelled single-line text field filling the row; the hint shows while it is empty.
pub fn text_row(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> egui::Response {
    row(ui, label, |ui| ui.add(field(text, hint)))
}

/// The house text field: full width, a little inner padding.
pub fn field<'t>(text: &'t mut String, hint: &str) -> egui::TextEdit<'t> {
    egui::TextEdit::singleline(text).hint_text(self::hint(hint)).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 4))
}

/// Placeholder text for a field. Explicit colour, because the theme's text override would
/// otherwise paint hints like real input; mid-grey reads as a hint in dark and light mode.
pub fn hint(text: &str) -> RichText {
    RichText::new(text).color(Color32::from_rgb(128, 128, 134))
}

/// Secondary explanation: small, dim, wrapping.
pub fn note(ui: &mut Ui, text: &str) {
    let color = ui.visuals().weak_text_color();
    ui.add(egui::Label::new(RichText::new(text).small().color(color)).wrap());
}

/// Something the user must know before running: tinted box with an icon.
pub fn callout(ui: &mut Ui, text: &str) {
    let color = ui.visuals().warn_fg_color;
    boxed(ui, ph::WARNING, color, text);
}

/// An error from the last attempt.
pub fn error(ui: &mut Ui, text: &str) {
    let color = ui.visuals().error_fg_color;
    boxed(ui, ph::WARNING_CIRCLE, color, text);
}

fn boxed(ui: &mut Ui, icon: &str, color: Color32, text: &str) {
    let text_color = ui.visuals().text_color();
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.4)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(icon).color(color));
                ui.add(egui::Label::new(RichText::new(text).small().color(text_color)).wrap());
            });
        });
}

/// Pill-style choice between a few options; true when the user picked another one.
/// The buttons go straight into the caller's row (no nested frame), so they centre on its label.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    if !ui.layout().main_dir().is_horizontal() {
        return ui.horizontal(|ui| segmented(ui, value, options)).inner;
    }
    let v = ui.visuals().clone();
    let mut changed = false;
    let background = ui.painter().add(egui::Shape::Noop);
    let spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 2.0;
    let mut rect = egui::Rect::NOTHING;
    ui.add_space(3.0);
    for (option, label) in options {
        let on = *value == *option;
        let text = RichText::new(*label).color(if on { Color32::WHITE } else { v.text_color() });
        let button = egui::Button::new(text)
            .fill(if on { v.selection.stroke.color } else { Color32::TRANSPARENT })
            .stroke(Stroke::NONE)
            .corner_radius(6)
            .min_size(egui::vec2(0.0, 24.0));
        let response = ui.add(button);
        rect = rect.union(response.rect);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, *label));
        if response.clicked() && !on {
            *value = *option;
            changed = true;
        }
    }
    ui.add_space(3.0);
    ui.spacing_mut().item_spacing.x = spacing;
    ui.painter().set(background, egui::epaint::RectShape::filled(rect.expand(3.0), 8, v.extreme_bg_color));
    changed
}

/// Right-aligned row of buttons with a fixed height; add the primary button first.
pub fn actions<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), add).inner
}

/// The blue (or red, when destructive) main button.
pub fn primary(ui: &mut Ui, text: &str, enabled: bool, danger: bool) -> egui::Response {
    let v = ui.visuals();
    let fill = if danger { v.error_fg_color } else { v.selection.stroke.color };
    let button = egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(fill).min_size(egui::vec2(100.0, 28.0));
    ui.add_enabled(enabled, button)
}

/// A plain secondary button with the same size as `primary`.
pub fn secondary(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(egui::vec2(100.0, 28.0)))
}
