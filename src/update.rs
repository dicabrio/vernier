//! Update notice: asks GitHub for the newest release. Never downloads or installs anything.
use crate::{App, form, operations, system, tools};
use eframe::egui;
use std::{io, process::Command, sync::mpsc, time::SystemTime};

const API: &str = "https://api.github.com/repos/dicabrio/vernier/releases/latest";
const PAGE: &str = "https://github.com/dicabrio/vernier/releases/latest";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 24 * 60 * 60;

#[derive(Default)]
pub struct Update {
    /// Set at normal startup only, so tests and the smoke test never use the network.
    pub automatic: bool,
    manual: bool,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
    available: Option<String>,
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let parts: Option<Vec<u64>> = version.strip_prefix('v').unwrap_or(version).split('.').map(|p| p.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The version from GitHub's answer; anything but a plain x.y.z tag is refused.
fn release_version(json: &str) -> io::Result<String> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let [a, b, c] = value["tag_name"].as_str().and_then(parse).ok_or_else(|| operations::error("onverwacht antwoord van GitHub"))?;
    Ok(format!("{a}.{b}.{c}"))
}

fn latest() -> io::Result<String> {
    let mut command = Command::new("/usr/bin/curl");
    command.args(["--disable", "--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--connect-timeout", "10", "--max-time", "20", "--url", API]);
    release_version(&tools::command(command, b"", &operations::Control::default())?)
}

fn due(now: u64, last: u64) -> bool {
    // abs_diff: a clock that once ran ahead must not switch the check off.
    now.abs_diff(last) >= DAY
}

impl App {
    pub fn check_updates(&mut self, context: &egui::Context) {
        self.tc.update.manual = true;
        self.status = "Controleren op updates…".into();
        self.start_update_check(context);
    }

    fn start_update_check(&mut self, context: &egui::Context) {
        if self.tc.update.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.tc.update.rx = Some(rx);
        let context = context.clone();
        std::thread::spawn(move || {
            let _ = tx.send(latest().map_err(|e| e.to_string()));
            context.request_repaint();
        });
    }

    pub fn update_tick(&mut self, context: &egui::Context) {
        if self.tc.update.automatic && self.tc.config.check_updates {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            if due(now, self.tc.config.update_checked) {
                // Counted before the answer, so being offline does not cause a retry every frame.
                self.tc.config.update_checked = now;
                self.start_update_check(context);
            }
        }
        if let Some(result) = self.tc.update.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.tc.update.rx = None;
            self.update_result(result);
        }
    }

    fn update_result(&mut self, result: Result<String, String>) {
        let manual = std::mem::take(&mut self.tc.update.manual);
        let message = match result {
            Ok(version) if parse(&version) > parse(CURRENT) => {
                let message = format!("Vernier {version} is beschikbaar");
                self.tc.update.available = Some(version);
                message
            }
            Ok(_) => format!("Vernier {CURRENT} is de nieuwste versie"),
            Err(error) => format!("Controleren op updates mislukt: {error}"),
        };
        if manual {
            self.status = message;
        }
    }

    pub fn update_bar(&mut self, context: &egui::Context) {
        let Some(version) = self.tc.update.available.clone() else { return };
        let fill = context.style().visuals.window_fill;
        egui::TopBottomPanel::top("update").frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(10, 5))).show(context, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Vernier {version} is beschikbaar (je gebruikt {CURRENT})"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if form::primary(ui, "Naar download", true, false).on_hover_text(PAGE).clicked() {
                        match system::open_url(PAGE) {
                            Ok(()) => self.tc.update.available = None,
                            Err(error) => self.status = error.to_string(),
                        }
                    }
                    if form::secondary(ui, "Later").clicked() {
                        self.tc.update.available = None;
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers_and_odd_answers_are_refused() {
        assert!(parse("v0.100.0") > parse("0.44.0"));
        assert!(parse("v1.0.0") > parse("0.99.9"));
        assert_eq!(parse("v0.44.0"), parse("0.44.0"));
        assert_eq!(release_version(r#"{"tag_name":"v0.45.0"}"#).unwrap(), "0.45.0");
        for bad in ["", "{}", "<html>", r#"{"tag_name":"v1.2"}"#, r#"{"tag_name":"v1.2.3-beta"}"#, r#"{"tag_name":7}"#] {
            assert!(release_version(bad).is_err(), "{bad}");
        }
        assert!(due(DAY * 10, 0) && due(DAY * 10, DAY * 9) && due(DAY * 10, DAY * 20));
        assert!(!due(DAY * 10, DAY * 10 - 1));
    }

    #[test]
    fn newer_release_shows_a_bar_and_only_a_manual_check_reports_the_rest() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = App::new(temp.path().into(), false);
        let context = egui::Context::default();
        let shown = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 750.0))), ..Default::default() };
            let output = context.run(input, |ctx| app.draw(ctx));
            output.shapes.iter().any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text().contains("99.0.0 is beschikbaar")))
        };
        app.update_result(Err("geen internet".into()));
        app.update_result(Ok(CURRENT.into()));
        assert!(app.status.is_empty(), "the automatic check stays silent");
        assert!(!shown(&mut app));
        assert!(app.tc.update.rx.is_none(), "no network use outside a normal start");
        app.tc.update.manual = true;
        app.update_result(Err("geen internet".into()));
        assert!(app.status.contains("geen internet"));
        app.update_result(Ok("99.0.0".into()));
        shown(&mut app);
        assert!(shown(&mut app));
    }

    #[test]
    #[ignore = "Uses the network: asks GitHub for the newest published release"]
    fn live_release_check() {
        assert!(parse(&latest().unwrap()).is_some());
    }
}
