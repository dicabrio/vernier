use crate::{
    files,
    operations::{Control, error},
    remote_browser::{Browser, Entry},
    tools::{self, Remote, RemoteAction},
};
use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
};
const ITEMS: usize = 10_000;
const MEMBER: u64 = 512 * 1024 * 1024;
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
#[derive(Clone)]
pub struct Plan {
    remote: Remote,
    folders: Vec<(PathBuf, Vec<Entry>)>,
    bytes: u64,
    files: usize,
    selection: Option<Vec<Entry>>,
}
fn child(remote: &Remote, relative: &Path) -> Remote {
    let mut result = remote.clone();
    result.path.push_str(&relative.to_string_lossy());
    if !result.path.ends_with('/') {
        result.path.push('/');
    }
    result.action = RemoteAction::Browse;
    result
}
fn new_destination(remote: &Remote, protected: &[PathBuf]) -> io::Result<()> {
    files::writable(&remote.local, protected)?;
    match fs::symlink_metadata(&remote.local) {
        Ok(_) => Err(error(
            "Mapdownload vereist een nieuwe lokale doelmap; geen samenvoegen/overschrijven",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
impl Plan {
    pub fn summary(&self) -> String {
        format!(
            "{}\nRecursieve download van {}:{} naar NIEUWE map {}. {} mappen, {} bestanden, {} bytes. Geen overschrijven; gemelde links en onbekende types worden geweigerd. Metadata wordt opnieuw gecontroleerd, maar is geen inhoudssnapshot of remote checksum. Limieten: 10.000 items, 64 niveaus, 512 MiB/bestand, 4 GiB totaal. Bij fouten wordt de nieuwe doelmap niet gepubliceerd.",
            self.selection.as_ref().map_or_else(
                || "Volledige externe map".into(),
                |entries| format!(
                    "ALLEEN {} geselecteerde hoofditems (mappen recursief): {}",
                    entries.len(),
                    entries
                        .iter()
                        .take(10)
                        .map(|e| crate::clipped(&e.name, 180))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            ),
            self.remote.server,
            self.remote.path,
            self.remote.local.display(),
            self.folders.len(),
            self.files,
            self.bytes
        )
    }
}
pub fn plan(remote: Remote, protected: &[PathBuf], control: &Control) -> io::Result<Plan> {
    plan_inner(remote, None, protected, control)
}
pub fn plan_selection(
    remote: Remote,
    selection: Vec<Entry>,
    protected: &[PathBuf],
    control: &Control,
) -> io::Result<Plan> {
    if selection.is_empty() || selection.len() > ITEMS {
        return Err(error("Selecteer 1–10.000 externe items"));
    }
    plan_inner(remote, Some(selection), protected, control)
}
fn selected_entries(mut entries: Vec<Entry>, expected: &[Entry]) -> io::Result<Vec<Entry>> {
    let wanted: std::collections::BTreeMap<_, _> = expected.iter().map(|e| (&e.name, e)).collect();
    entries.retain(|e| wanted.contains_key(&e.name));
    if wanted.len() != expected.len()
        || entries.len() != expected.len()
        || entries
            .iter()
            .any(|e| wanted.get(&e.name).copied() != Some(e))
    {
        return Err(error(
            "Externe selectie gewijzigd of ontbreekt; vernieuw de browser en maak een nieuw plan",
        ));
    }
    Ok(entries)
}
fn plan_inner(
    remote: Remote,
    selection: Option<Vec<Entry>>,
    protected: &[PathBuf],
    control: &Control,
) -> io::Result<Plan> {
    control.check()?;
    tools::validate_remote(&remote)?;
    if remote.action != RemoteAction::Browse || !remote.path.ends_with('/') {
        return Err(error("Mapplan vereist een extern mappad"));
    }
    if remote.protocol == tools::Protocol::Sftp {
        tools::quote_sftp(&remote.path)?;
    }
    new_destination(&remote, protected)?;
    let mut queue = VecDeque::from([PathBuf::new()]);
    let mut folders = Vec::new();
    let mut count = 0;
    let mut names = 0;
    let mut bytes = 0u64;
    let mut files = 0;
    while let Some(relative) = queue.pop_front() {
        control.check()?;
        control.status(format!("Mapplan: {}{}", remote.path, relative.display()));
        let mut entries = Browser::load(child(&remote, &relative), control)?.entries;
        if relative.as_os_str().is_empty()
            && let Some(expected) = &selection
        {
            entries = selected_entries(entries, expected)?;
        }
        for entry in &entries {
            count += 1;
            let path = relative.join(&entry.name);
            names += path.as_os_str().len();
            if count > ITEMS || names > 8 * 1024 * 1024 || path.components().count() > 64 {
                return Err(error(
                    "Externe boom te groot (10.000 items / 8 MiB namen / 64 niveaus)",
                ));
            }
            if remote.protocol == tools::Protocol::Sftp {
                tools::quote_sftp(&entry.name)?;
            }
            match entry.directory {
                Some(true) => queue.push_back(path),
                Some(false) => {
                    let size = entry.size.ok_or_else(|| {
                        error("Bestandsgrootte ontbreekt; geen onbegrensde mapdownload")
                    })?;
                    if size > MEMBER || size > TOTAL - bytes {
                        return Err(error(
                            "Mapdownload te groot (512 MiB/bestand, 4 GiB totaal)",
                        ));
                    }
                    bytes += size;
                    files += 1;
                }
                None => {
                    return Err(error(
                        "Externe boom bevat een link/speciaal of onbekend type; niets gedownload",
                    ));
                }
            }
        }
        folders.push((relative, entries));
    }
    Ok(Plan {
        remote,
        folders,
        bytes,
        files,
        selection,
    })
}
fn revalidate(plan: &Plan, control: &Control) -> io::Result<()> {
    for (relative, expected) in &plan.folders {
        control.check()?;
        let mut entries = Browser::load(child(&plan.remote, relative), control)?.entries;
        if relative.as_os_str().is_empty()
            && let Some(selection) = &plan.selection
        {
            entries = selected_entries(entries, selection)?;
        }
        if entries != *expected {
            return Err(error(format!(
                "Externe map gewijzigd; maak een nieuw plan: {}{}",
                plan.remote.path,
                relative.display()
            )));
        }
    }
    Ok(())
}
pub fn download(plan: &Plan, protected: &[PathBuf], control: &Control) -> io::Result<String> {
    control.check()?;
    new_destination(&plan.remote, protected)?;
    revalidate(plan, control)?;
    let parent = plan
        .remote
        .local
        .parent()
        .ok_or_else(|| error("Geen lokale doelmap"))?;
    let stage = tempfile::tempdir_in(parent)?;
    for (relative, entries) in &plan.folders {
        let mut directory = child(&plan.remote, relative);
        for entry in entries {
            control.check()?;
            let path = stage.path().join(relative).join(&entry.name);
            if entry.directory == Some(true) {
                fs::create_dir(&path)?;
            } else {
                directory.action = RemoteAction::Download;
                directory.local = path;
                let mut transfer = directory.clone();
                transfer.path.push_str(&entry.name);
                let size = entry
                    .size
                    .ok_or_else(|| error("Bestandsgrootte ontbreekt"))?;
                control.status(format!("Mapdownload: {}", transfer.path));
                tools::download_exact(&transfer, size, protected, control)?;
                control
                    .bytes
                    .fetch_add(size, std::sync::atomic::Ordering::Relaxed);
                control
                    .items
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                control.record(format!(
                    "Mapstaging gereed, nog niet gepubliceerd: {}",
                    transfer.path
                ));
            }
        }
    }
    revalidate(plan, control)?;
    control.check()?;
    files::move_file(stage.path(), &plan.remote.local, protected)?;
    control.record(format!(
        "Mapdownload gepubliceerd: {}",
        plan.remote.local.display()
    ));
    Ok(format!(
        "Mapdownload voltooid: {} · {} bestanden · {} bytes",
        plan.remote.local.display(),
        plan.files,
        plan.bytes
    ))
}
