//! Whole-directory resume with a frozen manifest and per-file resume jobs outside the payload.
use crate::{
    files,
    operations::{self as ops, Control, FileVersion, error, file_version},
    resume_copy as file,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const STATE: u64 = 4 * 1024 * 1024;
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Node {
    path: PathBuf,
    version: FileVersion,
    hash: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u8,
    source: PathBuf,
    destination: PathBuf,
    nodes: Vec<Node>,
}
fn location(destination: &Path) -> PathBuf {
    destination.parent().unwrap().join(format!(
        ".vernier-resume-tree-{:x}",
        Sha256::digest(destination.as_os_str().as_encoded_bytes())
    ))
}
fn validate(nodes: &[Node]) -> io::Result<()> {
    if nodes.is_empty()
        || nodes.len() > 10_000
        || !nodes[0].path.as_os_str().is_empty()
        || nodes[0].hash.is_some()
    {
        return Err(error(
            "Mapmanifest vereist wortel en maximaal 10.000 knopen",
        ));
    }
    let mut seen = BTreeMap::new();
    let mut bytes = 0u64;
    let mut names = 0;
    for (index, node) in nodes.iter().enumerate() {
        let name = node
            .path
            .to_str()
            .ok_or_else(|| error("Mappaden moeten UTF-8 zijn"))?;
        names += name.len();
        if name.len() > 4096
            || names > 8 * 1024 * 1024
            || node.path.components().count() > 64
            || node
                .path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            || (index > 0 && nodes[index - 1].path >= node.path)
        {
            return Err(error("Onveilig, dubbel of te groot mappad/manifest"));
        }
        if index > 0 && seen.get(node.path.parent().unwrap_or(Path::new(""))) != Some(&true) {
            return Err(error("Ouder ontbreekt of is geen map"));
        }
        if let Some(hash) = &node.hash {
            bytes = bytes.saturating_add(node.version.2);
            if hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                || node.version.2 > TOTAL
                || bytes > TOTAL
            {
                return Err(error("Ongeldige SHA-256 of meer dan 4 GiB inhoud"));
            }
        }
        seen.insert(node.path.clone(), node.hash.is_none());
    }
    Ok(())
}
fn inventory(source: &Path, c: &Control) -> io::Result<Vec<Node>> {
    c.check()?;
    if !fs::symlink_metadata(source)?.is_dir() {
        return Err(error("Selecteer één gewone map, geen link"));
    }
    let paths = ops::walk(source, c)?;
    if paths.len() > 10_000 {
        return Err(error("Hervatbare map bevat meer dan 10.000 knopen"));
    }
    let mut nodes = Vec::new();
    let mut bytes = 0u64;
    for path in paths {
        c.check()?;
        let m = fs::symlink_metadata(&path)?;
        let version = file_version(&m);
        let hash = if m.is_dir() {
            None
        } else if m.is_file() {
            bytes = bytes.saturating_add(m.len());
            if bytes > TOTAL {
                return Err(error("Map groter dan 4 GiB"));
            }
            let input = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)?;
            if file_version(&input.metadata()?) != version {
                return Err(error("Bron vervangen tijdens inventariseren"));
            }
            let hash = ops::checksum_file_bounded(input, c, TOTAL)?;
            if file_version(&fs::symlink_metadata(&path)?) != version {
                return Err(error("Bron gewijzigd tijdens inventariseren"));
            }
            Some(hash)
        } else {
            return Err(error("Hervatbare map weigert links en speciale bestanden"));
        };
        nodes.push(Node {
            path: path.strip_prefix(source).map_err(io::Error::other)?.into(),
            version,
            hash,
        });
    }
    validate(&nodes)?;
    Ok(nodes)
}
fn private_dir(path: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    file::owned(&fs::symlink_metadata(path)?, true, 0)
}
fn path_in(root: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        root.into()
    } else {
        root.join(relative)
    }
}
fn verify(path: &Path, node: &Node, c: &Control) -> io::Result<()> {
    c.check()?;
    if let Some(expected) = &node.hash {
        let input = file::open_private(path, false, false, node.version.2)?;
        let version = file_version(&input.metadata()?);
        if version.2 != node.version.2
            || ops::checksum_file_bounded(input, c, TOTAL)? != *expected
            || file_version(&fs::symlink_metadata(path)?) != version
        {
            return Err(error(
                "Bewaard doelbestand gewijzigd of onjuist; geen overschrijven",
            ));
        }
    } else {
        file::owned(&fs::symlink_metadata(path)?, true, 0)?;
    }
    Ok(())
}
fn read_state(root: &Path, destination: &Path) -> io::Result<State> {
    let state: State = serde_json::from_reader(io::BufReader::new(
        file::open_private(&root.join("state.json"), false, false, STATE)?.take(STATE + 1),
    ))
    .map_err(|e| error(format!("Ongeldig mapmanifest: {e}")))?;
    if state.schema != 1
        || state.destination != destination
        || !state.source.is_absolute()
        || state.source.to_str().is_none_or(|s| s.len() > 4096)
    {
        return Err(error("Mapmanifest past niet bij bestemming"));
    }
    validate(&state.nodes)?;
    Ok(state)
}
// Check the allowed layout even for cleanup; never follow links or accept unrelated payload names.
fn root_layout(root: &Path, c: &Control) -> io::Result<()> {
    file::owned(&fs::symlink_metadata(root)?, true, 0)?;
    for item in fs::read_dir(root)? {
        c.check()?;
        let item = item?;
        match item.file_name().to_str() {
            Some("lock") => file::owned(&fs::symlink_metadata(item.path())?, false, 0)?,
            Some("state.json" | "state.new") => {
                file::owned(&fs::symlink_metadata(item.path())?, false, STATE)?
            }
            Some("jobs" | "payload") => file::owned(&fs::symlink_metadata(item.path())?, true, 0)?,
            _ => return Err(error("Vreemde inhoud in hervatmap; handmatig inspecteren")),
        }
    }
    Ok(())
}
fn layout(root: &Path, state: &State, complete: bool, c: &Control) -> io::Result<()> {
    root_layout(root, c)?;
    let payload = root.join("payload");
    match fs::symlink_metadata(&payload) {
        Ok(_) => {
            let expected: BTreeMap<_, _> =
                state.nodes.iter().map(|n| (n.path.clone(), n)).collect();
            let paths = ops::walk(&payload, c)?;
            if complete && paths.len() != state.nodes.len() {
                return Err(error("Onvolledige doelboom"));
            }
            for path in paths {
                let relative = path.strip_prefix(&payload).map_err(io::Error::other)?;
                let node = expected
                    .get(relative)
                    .ok_or_else(|| error("Vreemd pad in bewaarde doelboom"))?;
                file::owned(
                    &fs::symlink_metadata(&path)?,
                    node.hash.is_none(),
                    node.version.2,
                )?;
                if complete {
                    verify(&path, node, c)?;
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && !complete => {}
        Err(e) => return Err(e),
    }
    let jobs = root.join("jobs");
    match fs::read_dir(&jobs) {
        Ok(items) => {
            for item in items {
                c.check()?;
                let item = item?;
                let name = item.file_name();
                let text = name.to_str().ok_or_else(|| error("Ongeldige taaknaam"))?;
                let index: usize = text.parse().map_err(|_| error("Ongeldige taakindex"))?;
                if text != format!("{index:08}")
                    || state.nodes.get(index).is_none_or(|n| n.hash.is_none())
                {
                    return Err(error("Onbekende bestandsjob"));
                }
                file::owned(&fs::symlink_metadata(item.path())?, true, 0)?;
                let out = item.path().join("out");
                let resume = file::location(&out);
                let mut copies = 0;
                for path in [
                    &out,
                    &resume.join("data.part"),
                    &path_in(&payload, &state.nodes[index].path),
                ] {
                    match fs::symlink_metadata(path) {
                        Ok(_) => copies += 1,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e),
                    }
                }
                if copies > 1 {
                    return Err(error(
                        "Dubbele bewaarde bestandsinhoud; handmatig inspecteren",
                    ));
                }
                for child in fs::read_dir(item.path())? {
                    let child = child?;
                    if child.path() == out {
                        file::owned(
                            &fs::symlink_metadata(&out)?,
                            false,
                            state.nodes[index].version.2,
                        )?;
                    } else if child.path() == resume {
                        file::owned(&fs::symlink_metadata(&resume)?, true, 0)?;
                        for entry in fs::read_dir(&resume)? {
                            let entry = entry?;
                            let limit = match entry.file_name().to_str() {
                                Some("lock") => 0,
                                Some("state.json" | "state.new") => 16 * 1024,
                                Some("data.part") => state.nodes[index].version.2,
                                _ => return Err(error("Vreemde inhoud in bestandsjob")),
                            };
                            file::owned(&fs::symlink_metadata(entry.path())?, false, limit)?;
                        }
                    } else {
                        return Err(error("Vreemde inhoud in bestandsjob"));
                    }
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && !complete => {}
        Err(e) => return Err(e),
    }
    Ok(())
}
fn versions(root: &Path, c: &Control) -> io::Result<Vec<(PathBuf, FileVersion)>> {
    ops::walk(root, c)?
        .into_iter()
        .map(|p| {
            c.check()?;
            let version = file_version(&fs::symlink_metadata(&p)?);
            Ok((p, version))
        })
        .collect()
}
pub fn copy(
    source: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    let destination = file::normalized(destination)?;
    files::writable(&destination, protected)?;
    file::absent(&destination)?;
    if !fs::symlink_metadata(source)?.is_dir() {
        return Err(error("Mapresume vereist een gewone map; geen link"));
    }
    let source = source.canonicalize()?;
    if source.to_str().is_none_or(|s| s.len() > 4096) || destination.starts_with(&source) {
        return Err(error("Ongeldig bronpad of doel binnen bronmap"));
    }
    let root = location(&destination);
    let _lock = file::lock_directory(&root, true)?;
    let result = copy_inner(&source, &destination, &root, protected, c);
    result.map_err(|e|error(format!("{e}\nMapvoortgang behouden in {}. Kies opnieuw dezelfde bron/doelmap of ruim de mapvoortgang afzonderlijk op via de prullenmand.",root.display())))
}
fn copy_inner(
    source: &Path,
    destination: &Path,
    root: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    file::absent(destination)?;
    c.status("Mapresume: volledige broninventaris en SHA-256 controleren");
    root_layout(root, c)?;
    let current = inventory(source, c)?;
    let state = match read_state(root, destination) {
        Ok(state) => {
            if state.source != source || state.nodes != current {
                return Err(error(
                    "Bronboom gewijzigd sinds de eerste poging; geen automatische herplanning",
                ));
            }
            state
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // No data is created until the initial manifest has been published.
            for name in ["jobs", "payload", "state.new"] {
                file::absent(&root.join(name))?;
            }
            let state = State {
                schema: 1,
                source: source.into(),
                destination: destination.into(),
                nodes: current,
            };
            let data = serde_json::to_vec(&state).map_err(|e| error(e.to_string()))?;
            if data.len() as u64 > STATE {
                return Err(error("Mapmanifest groter dan 4 MiB"));
            }
            let mut output = file::open_private(&root.join("state.new"), true, true, STATE)?;
            output.write_all(&data)?;
            output.sync_all()?;
            files::move_file(&root.join("state.new"), &root.join("state.json"), protected)?;
            state
        }
        Err(e) => return Err(e),
    };
    layout(root, &state, false, c)?;
    let payload = root.join("payload");
    let jobs = root.join("jobs");
    private_dir(&payload)?;
    private_dir(&jobs)?;
    for (index, node) in state.nodes.iter().enumerate() {
        c.check()?;
        let target = path_in(&payload, &node.path);
        if node.hash.is_none() {
            private_dir(&target)?;
            continue;
        }
        match fs::symlink_metadata(&target) {
            Ok(_) => {
                verify(&target, node, c)?;
                c.record(format!("Bewaard en gecontroleerd: {}", node.path.display()));
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let job = jobs.join(format!("{index:08}"));
        private_dir(&job)?;
        let out = job.join("out");
        match fs::symlink_metadata(&out) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                c.record(file::copy(&source.join(&node.path), &out, protected, c)?);
            }
            Err(e) => return Err(e),
        }
        verify(&out, node, c)?;
        files::move_file(&out, &target, protected)?;
    }
    c.status("Mapresume: volledige doelboom en bron opnieuw controleren vóór publicatie");
    let sealed = versions(&payload, c)?;
    layout(root, &state, true, c)?;
    if inventory(source, c)? != state.nodes {
        return Err(error(
            "Bronboom gewijzigd tijdens kopiëren; geen publicatie",
        ));
    }
    if versions(&payload, c)? != sealed {
        return Err(error(
            "Doelboom gewijzigd tijdens eindcontrole; geen publicatie",
        ));
    }
    c.check()?;
    files::move_file(&payload, destination, protected)?;
    c.items.store(
        state.nodes.len() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    Ok(format!(
        "Hervatbare mapkopie voltooid: {}. {} knopen gecontroleerd; bron behouden, geen overschrijven/metadata-backup. Bestanden 0600, mappen 0700. Status/bestandsreceipts blijven staan in {}; afzonderlijk opruimen via prullenmand.",
        destination.display(),
        state.nodes.len(),
        root.display()
    ))
}
pub fn forget(destination: &Path, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    c.check()?;
    let destination = file::normalized(destination)?;
    files::writable(&destination, protected)?;
    let root = location(&destination);
    let _lock = file::lock_directory(&root, false)?;
    match read_state(&root, &destination) {
        Ok(state) => layout(&root, &state, false, c)?,
        Err(original) => {
            // Interrupted initialization has only a lock and bounded manifest files, never data.
            root_layout(&root, c)?;
            if file::absent(&root.join("payload")).is_err()
                || file::absent(&root.join("jobs")).is_err()
            {
                return Err(original);
            }
        }
    }
    ops::trash_items(std::slice::from_ref(&root), protected, c)?;
    Ok(
        "Alleen mapvoortgang/status naar prullenmand; bron en uiteindelijke doelmap behouden"
            .into(),
    )
}
#[cfg(test)]
#[path = "resume_tree_tests.rs"]
mod tests;
