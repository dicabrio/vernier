//! Explicit sync plans; no timestamp guesses and no permanent deletion.
use crate::{
    files,
    operations::{self as ops, Conflict, Control, error},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Update,
    Mirror,
    Both,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Update => "Bron → doel, extra doelitems behouden",
            Self::Mirror => "Spiegelen: bron → doel, extra doelitems naar prullenmand",
            Self::Both => "Twee richtingen: ontbrekende items aanvullen, conflicten zelf kiezen",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Forward,
    Back,
    Trash,
    Conflict,
    TypeConflict,
    Retain,
}
impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::Forward => "Bron → doel",
            Self::Back => "Doel → bron",
            Self::Trash => "Doelitem naar prullenmand (hele map indien van toepassing)",
            Self::Conflict => "Verschillende bestanden: kies richting of vink uit",
            Self::TypeConflict => {
                "Bestand/map-conflict: hele subboom overslaan; eerst handmatig oplossen"
            }
            Self::Retain => "Alleen in doel: blijft behouden",
        }
    }
}
#[derive(Clone)]
pub struct Item {
    pub relative: PathBuf,
    pub change: Change,
    pub selected: bool,
    pub choose_direction: bool,
}
#[derive(Clone)]
pub struct Plan {
    pub mode: Mode,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub entries: Vec<Item>,
    before_source: BTreeMap<PathBuf, String>,
    before_target: BTreeMap<PathBuf, String>,
}

pub fn compare(
    source: &Path,
    destination: &Path,
    mode: Mode,
    c: &Control,
) -> io::Result<(String, Plan)> {
    let source = source.canonicalize()?;
    let destination = destination.canonicalize()?;
    if !source.is_dir()
        || !destination.is_dir()
        || source.starts_with(&destination)
        || destination.starts_with(&source)
    {
        return Err(error(
            "Vergelijk twee afzonderlijke, niet-overlappende mappen",
        ));
    }
    let a = ops::manifest(&source, c)?;
    let b = ops::manifest(&destination, c)?;
    let paths: BTreeSet<_> = a.keys().chain(b.keys()).cloned().collect();
    let mut entries: Vec<Item> = Vec::new();
    let mut blocked = Vec::new();
    let mut trash_roots = Vec::new();
    for relative in paths {
        c.check()?;
        if blocked
            .iter()
            .chain(trash_roots.iter())
            .any(|parent: &PathBuf| relative.starts_with(parent))
        {
            continue;
        }
        let left = a.get(&relative);
        let right = b.get(&relative);
        if left == right {
            continue;
        }
        let type_conflict = left
            .zip(right)
            .is_some_and(|(l, r)| (l == "directory") != (r == "directory"));
        let change = if type_conflict {
            blocked.push(relative.clone());
            Change::TypeConflict
        } else {
            match (left, right, mode) {
                (Some(_), None, _) => Change::Forward,
                (None, Some(_), Mode::Both) => Change::Back,
                (None, Some(_), Mode::Mirror) => {
                    trash_roots.push(relative.clone());
                    Change::Trash
                }
                (None, Some(_), Mode::Update) => Change::Retain,
                (Some(_), Some(_), Mode::Both) => Change::Conflict,
                (Some(_), Some(_), _) => Change::Forward,
                _ => continue,
            }
        };
        entries.push(Item {
            relative,
            change,
            selected: !matches!(change, Change::Retain | Change::TypeConflict),
            choose_direction: change == Change::Conflict,
        });
    }
    let mut report = format!(
        "{}\nSHA-256-vergelijking; vink wijzigingen uit die je niet wilt uitvoeren.\nTypeconflicten en hun subbomen worden niet automatisch opgelost. Geen globale rollback.\n",
        mode.label()
    );
    for item in &entries {
        report.push_str(&format!(
            "{}: {}\n",
            item.change.label(),
            item.relative.display()
        ));
    }
    if entries.is_empty() {
        report.push_str("Geen verschillen.\n");
    }
    Ok((
        report,
        Plan {
            mode,
            source,
            destination,
            entries,
            before_source: a,
            before_target: b,
        },
    ))
}

fn ensure_directories(
    source: &Path,
    target: &Path,
    relative: &Path,
    created: &mut Vec<(PathBuf, PathBuf)>,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<()> {
    let mut prefix = PathBuf::new();
    for component in relative.components() {
        c.check()?;
        prefix.push(component);
        let directory = target.join(&prefix);
        match fs::symlink_metadata(&directory) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(error("Bovenliggende bestemming is geen gewone map")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                files::writable(&directory, protected)?;
                fs::create_dir(&directory)?;
                created.push((source.join(&prefix), directory));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn synchronize(plan: &Plan, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    c.check()?;
    if ops::manifest(&plan.source, c)? != plan.before_source
        || ops::manifest(&plan.destination, c)? != plan.before_target
    {
        return Err(error(
            "Mappen zijn gewijzigd sinds de vergelijking. Vergelijk opnieuw.",
        ));
    }
    let selected: Vec<_> = plan.entries.iter().filter(|item| item.selected).collect();
    for item in &selected {
        if item.relative.as_os_str().is_empty()
            || item
                .relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(error("Onveilig synchronisatiepad"));
        }
        if matches!(
            item.change,
            Change::Conflict | Change::TypeConflict | Change::Retain
        ) {
            return Err(error(
                "Kies een richting voor alle geselecteerde conflicten, of vink ze uit",
            ));
        }
        if item.change == Change::Trash {
            files::mutable(&plan.destination.join(&item.relative), protected)?;
        }
    }
    let mut created = Vec::new();
    for item in selected.iter().filter(|item| item.change != Change::Trash) {
        c.check()?;
        let (source, target) = if item.change == Change::Back {
            (&plan.destination, &plan.source)
        } else {
            (&plan.source, &plan.destination)
        };
        let from = source.join(&item.relative);
        let to = target.join(&item.relative);
        let meta = fs::symlink_metadata(&from)?;
        if meta.is_dir() {
            ensure_directories(source, target, &item.relative, &mut created, protected, c)?;
        } else {
            if !meta.is_file() {
                return Err(error(
                    "Symlink/speciaal bestand tijdens synchronisatie geweigerd",
                ));
            }
            ensure_directories(
                source,
                target,
                item.relative.parent().unwrap(),
                &mut created,
                protected,
                c,
            )?;
            ops::copy_one(&from, &to, Conflict::Replace, protected, c)?;
        }
    }
    for (source, target) in created.into_iter().rev() {
        c.check()?;
        ops::metadata(&source, &target)?;
    }
    for item in selected.iter().filter(|item| item.change == Change::Trash) {
        c.check()?;
        let target = plan.destination.join(&item.relative);
        files::mutable(&target, protected)?;
        let expected: BTreeMap<_, _> = plan
            .before_target
            .iter()
            .filter_map(|(path, value)| {
                path.strip_prefix(&item.relative)
                    .ok()
                    .map(|relative| (relative.to_path_buf(), value.clone()))
            })
            .collect();
        if ops::manifest(&target, c)? != expected {
            return Err(error(
                "Prullenmanditem is inmiddels gewijzigd; niet verwijderd. Eerdere kopieën blijven behouden.",
            ));
        }
        c.status(format!(
            "Synchronisatie naar prullenmand: {}",
            target.display()
        ));
        ops::recycle(&target)?;
        c.record(format!(
            "Synchronisatie naar prullenmand: {}",
            target.display()
        ));
    }
    Ok(format!(
        "Synchronisatie gereed: {} geselecteerde wijzigingen verwerkt, waarvan {} naar prullenmand. {} vermeldingen overgeslagen (inclusief geblokkeerde subbomen). Geen permanente verwijdering.",
        selected.len(),
        selected
            .iter()
            .filter(|i| i.change == Change::Trash)
            .count(),
        plan.entries.len() - selected.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Native macOS Trash integration; only a uniquely named own fixture"]
    fn mirror_trash_integration() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        fs::create_dir(&left)?;
        fs::create_dir(&right)?;
        fs::write(left.join("keep"), "source data")?;
        let extra = tempfile::Builder::new()
            .prefix("vernier-sync-trash-")
            .tempdir_in(&right)?;
        fs::write(extra.path().join("marker"), "vernier-mirror-fixture")?;
        let c = Control::default();
        let (_, plan) = compare(&left, &right, Mode::Mirror, &c)?;
        assert!(synchronize(&plan, &[extra.path().canonicalize()?], &c).is_err());
        assert!(extra.path().exists());
        assert!(!right.join("keep").exists());
        synchronize(&plan, &[], &c)?;
        assert!(!extra.path().exists());
        assert_eq!(fs::read_to_string(right.join("keep"))?, "source data");
        assert_eq!(fs::read_to_string(left.join("keep"))?, "source data");
        let recycled = PathBuf::from(std::env::var_os("HOME").unwrap())
            .join(".Trash")
            .join(extra.path().file_name().unwrap());
        if fs::read_to_string(recycled.join("marker")).ok().as_deref()
            == Some("vernier-mirror-fixture")
        {
            fs::remove_dir_all(recycled)?;
        }
        Ok(())
    }

    #[test]
    fn both_directions_selection_conflicts_and_stale_plans() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        fs::create_dir(&left)?;
        fs::create_dir(&right)?;
        fs::create_dir(left.join("new"))?;
        fs::write(left.join("new/file"), "left")?;
        fs::write(right.join("right-only"), "right")?;
        fs::write(left.join("conflict"), "A")?;
        fs::write(right.join("conflict"), "B")?;
        let c = Control::default();
        let (_, mut plan) = compare(&left, &right, Mode::Both, &c)?;
        assert!(synchronize(&plan, &[], &c).is_err());
        assert!(!right.join("new").exists());
        for item in &mut plan.entries {
            if item.change == Change::Conflict {
                item.change = Change::Back;
            }
            if item.relative == Path::new("new") {
                item.selected = false;
            } // Necessary parent is still created for selected child.
        }
        synchronize(&plan, &[], &c)?;
        assert_eq!(fs::read_to_string(left.join("conflict"))?, "B");
        assert_eq!(fs::read_to_string(left.join("right-only"))?, "right");
        assert_eq!(fs::read_to_string(right.join("new/file"))?, "left");
        assert!(synchronize(&plan, &[], &c).is_err());
        fs::create_dir(right.join("extra"))?;
        fs::write(right.join("extra/child"), "keep until confirmed")?;
        let (_, plan) = compare(&left, &right, Mode::Mirror, &c)?;
        let trash: Vec<_> = plan
            .entries
            .iter()
            .filter(|i| i.change == Change::Trash)
            .collect();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].relative, Path::new("extra"));
        fs::write(left.join("extra"), "type conflict")?;
        let (_, plan) = compare(&left, &right, Mode::Both, &c)?;
        assert!(
            plan.entries
                .iter()
                .any(|i| i.change == Change::TypeConflict && !i.selected)
        );
        assert!(
            !plan
                .entries
                .iter()
                .any(|i| i.relative == Path::new("extra/child"))
        );
        Ok(())
    }
}
