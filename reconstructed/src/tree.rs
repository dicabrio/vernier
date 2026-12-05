//! Lazily expanded directory tree (cm_SrcTree, separate tree panels, cm_CDtree popup).
use eframe::egui;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct DirTree {
    expanded: BTreeSet<PathBuf>,
    children: BTreeMap<PathBuf, Vec<PathBuf>>,
    pub filter: String,
}

/// Subdirectories only (no symlinks), sorted case-insensitively, capped so a huge folder cannot stall the UI.
pub fn subdirectories(path: &Path, hidden: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(path)
        .map(|items| {
            items
                .filter_map(Result::ok)
                .take(20_000)
                .filter(|item| item.file_type().is_ok_and(|t| t.is_dir()))
                .filter(|item| hidden || !item.file_name().to_string_lossy().starts_with('.'))
                .map(|item| item.path())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    dirs
}

impl DirTree {
    /// Expand every ancestor of `path`, so the current folder is visible.
    pub fn reveal(&mut self, path: &Path) {
        for ancestor in path.ancestors().skip(1) {
            self.expanded.insert(ancestor.to_path_buf());
        }
    }

    pub fn refresh(&mut self) {
        self.children.clear();
    }

    /// Renders the tree; returns a folder the user clicked.
    pub fn show(&mut self, ui: &mut egui::Ui, current: &Path, hidden: bool) -> Option<PathBuf> {
        let mut clicked = None;
        ui.horizontal(|ui| {
            ui.label("Zoek map:");
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(140.0));
        });
        egui::ScrollArea::both()
            .id_salt("dir-tree")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.node(ui, Path::new("/"), 0, current, hidden, &mut clicked, 0);
            });
        clicked
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        depth: usize,
        current: &Path,
        hidden: bool,
        clicked: &mut Option<PathBuf>,
        mut shown: usize,
    ) -> usize {
        if depth > 64 || shown > 5_000 {
            return shown;
        }
        let name = if path == Path::new("/") {
            "/".to_string()
        } else {
            path.file_name().unwrap_or_default().to_string_lossy().into_owned()
        };
        let open = self.expanded.contains(path);
        let filter = self.filter.to_lowercase();
        let visible = filter.is_empty() || name.to_lowercase().contains(&filter) || open;
        if visible {
            shown += 1;
            ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 14.0);
                if ui.small_button(if open { "▾" } else { "▸" }).clicked() {
                    if open {
                        self.expanded.remove(path);
                    } else {
                        self.expanded.insert(path.to_path_buf());
                    }
                }
                if ui.selectable_label(path == current, format!("📁 {name}")).clicked() {
                    *clicked = Some(path.to_path_buf());
                }
            });
        }
        if open {
            let children = self
                .children
                .entry(path.to_path_buf())
                .or_insert_with(|| subdirectories(path, hidden))
                .clone();
            for child in children {
                shown = self.node(ui, &child, depth + 1, current, hidden, clicked, shown);
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subdirectories_skip_files_links_and_hidden() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("B")).unwrap();
        fs::create_dir(temp.path().join("a")).unwrap();
        fs::create_dir(temp.path().join(".h")).unwrap();
        fs::write(temp.path().join("f"), "").unwrap();
        std::os::unix::fs::symlink(temp.path().join("a"), temp.path().join("link")).unwrap();
        let names: Vec<_> = subdirectories(temp.path(), false)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a", "B"]);
        assert_eq!(subdirectories(temp.path(), true).len(), 3);
        let mut tree = DirTree::default();
        tree.reveal(&temp.path().join("a"));
        assert!(tree.expanded.contains(temp.path()));
    }
}
