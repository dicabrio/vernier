use crate::{
    operations::{self as ops, Control, error},
    remote_browser::Browser,
    tools::{self, Protocol, Remote, RemoteAction},
};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
const TOTAL: u64 = 4 * 1024 * 1024 * 1024;
const MEMBER: u64 = 512 * 1024 * 1024;
#[derive(Clone, PartialEq, Eq)]
struct Node {
    path: PathBuf,
    source: Option<PathBuf>,
    version: ops::FileVersion,
    size: u64,
    hash: Option<String>,
}
#[derive(Clone)]
pub struct Plan {
    remote: Remote,
    nodes: Vec<Node>,
    bytes: u64,
    selection: Option<Vec<PathBuf>>,
}
impl Plan {
    pub fn summary(&self) -> String {
        format!(
            "Mapupload: {} → NIEUWE externe map {}:{}. {} items, {} bytes. Eerst lokale bron/hercontrole en private snapshot, daarna exclusieve mapaanmaak. Bestaande externe map geweigerd; geen samenvoegen. LET OP: de nieuwe map is tijdens upload zichtbaar en kan bij fouten gedeeltelijk gevuld achterblijven, inclusief .part-bestanden. Geen rollback, automatische verwijdering of hervatting. Server bepaalt rechten/renamegedrag; geen remote checksum. Limieten: 10.000 items, 64 niveaus, 512 MiB/bestand, 4 GiB inhoud; extra lokale schijfruimte nodig.",
            self.selection.as_ref().map_or_else(
                || self.remote.local.display().to_string(),
                |paths| format!(
                    "{} geselecteerde bronnen: {}",
                    paths.len(),
                    paths
                        .iter()
                        .take(10)
                        .map(|p| crate::clipped(&p.display().to_string(), 180))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            ),
            self.remote.server,
            self.remote.path,
            self.nodes.len(),
            self.bytes
        )
    }
}
fn local_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}
fn inventory(remote: &Remote, selection: Option<&[PathBuf]>, c: &Control) -> io::Result<Vec<Node>> {
    c.check()?;
    if selection.is_none() && !fs::symlink_metadata(&remote.local)?.is_dir() {
        return Err(error("Selecteer één gewone lokale map; geen link"));
    }
    let roots = selection.unwrap_or_else(|| std::slice::from_ref(&remote.local));
    if roots.is_empty() || roots.len() > 10_000 {
        return Err(error("Selecteer 1–10.000 uploadbronnen"));
    }
    let mut nodes = Vec::new();
    if selection.is_some() {
        // A synthetic destination root must not track unrelated changes in the local parent.
        nodes.push(Node {
            path: PathBuf::new(),
            source: None,
            version: Default::default(),
            size: 0,
            hash: None,
        });
    }
    let mut bytes = 0;
    let mut names = 0;
    let mut seen = std::collections::BTreeSet::new();
    let mut sources = std::collections::BTreeSet::new();
    for root in roots {
        let meta = fs::symlink_metadata(root)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(error("Upload weigert links/speciale bronnen"));
        }
        let canonical = root.canonicalize()?;
        for path in ops::walk(&canonical, c)? {
            c.check()?;
            if !sources.insert(path.clone()) {
                return Err(error("Dubbele of overlappende uploadbronnen"));
            }
            let suffix = path.strip_prefix(&canonical).map_err(io::Error::other)?;
            let relative: PathBuf = if selection.is_some() {
                PathBuf::from(root.file_name().ok_or_else(|| error("Geen bronnaam"))?)
                    .join(suffix)
                    .components()
                    .collect()
            } else {
                suffix.to_path_buf()
            };
            let name = relative
                .to_str()
                .ok_or_else(|| error("Mapupload vereist UTF-8-namen"))?;
            names += name.len();
            if !seen.insert(name.to_lowercase()) {
                return Err(error("Ambigue hoofdlettergevoelige uploadnamen"));
            }
            if nodes.len() >= 10_000
                || names > 8 * 1024 * 1024
                || relative.components().count() > 64
                || name.contains(['\\', ':'])
                || name.chars().any(char::is_control)
            {
                return Err(error(
                    "Onveilige/te grote uploadboom: 10.000 items, 8 MiB namen, 64 niveaus",
                ));
            }
            if remote.protocol == Protocol::Sftp {
                tools::quote_sftp(name)?;
            }
            let meta = fs::symlink_metadata(&path)?;
            let version = ops::file_version(&meta);
            let (size, hash) = if meta.is_dir() {
                (0, None)
            } else if meta.is_file() {
                if meta.len() > MEMBER || meta.len() > TOTAL - bytes {
                    return Err(error("Mapupload te groot: 512 MiB/bestand, 4 GiB totaal"));
                }
                let file = local_file(&path)?;
                if ops::file_version(&file.metadata()?) != version {
                    return Err(error("Uploadbron gewijzigd"));
                }
                let hash = ops::checksum_file_bounded(file, c, meta.len())?;
                if ops::file_version(&fs::symlink_metadata(&path)?) != version {
                    return Err(error("Uploadbron gewijzigd tijdens inventariseren"));
                }
                bytes += meta.len();
                (meta.len(), Some(hash))
            } else {
                return Err(error("Mapupload weigert links/speciale bestanden"));
            };
            nodes.push(Node {
                path: relative,
                source: Some(path),
                version,
                size,
                hash,
            });
        }
    }
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(nodes)
}
pub(crate) fn new_remote(remote: &Remote, c: &Control) -> io::Result<()> {
    tools::validate_remote(remote)?;
    if remote.action != RemoteAction::Browse
        || !remote.path.ends_with('/')
        || remote.path == "/"
        || remote.path.split('/').any(|p| p == "." || p == "..")
    {
        return Err(error("Mapupload vereist een nieuwe absolute externe map"));
    }
    if remote.protocol == Protocol::Sftp {
        tools::quote_sftp(&remote.path)?;
    }
    let path = remote.path.trim_end_matches('/');
    let index = path
        .rfind('/')
        .ok_or_else(|| error("Geen externe bovenliggende map"))?;
    let mut parent = remote.clone();
    parent.path = path[..=index].into();
    let name = &path[index + 1..];
    if name.is_empty() || name.contains(['\\', ':']) {
        return Err(error("Ongeldige externe mapnaam"));
    }
    if Browser::load(parent, c)?
        .entries
        .iter()
        .any(|item| item.name == name)
    {
        return Err(error("Externe doelmap bestaat al; kies een nieuwe naam"));
    }
    Ok(())
}
pub fn plan(remote: Remote, c: &Control) -> io::Result<Plan> {
    plan_inner(remote, None, c)
}
pub fn plan_selection(remote: Remote, selection: Vec<PathBuf>, c: &Control) -> io::Result<Plan> {
    plan_inner(remote, Some(selection), c)
}
fn plan_inner(remote: Remote, selection: Option<Vec<PathBuf>>, c: &Control) -> io::Result<Plan> {
    c.check()?;
    new_remote(&remote, c)?;
    let nodes = inventory(&remote, selection.as_deref(), c)?;
    let bytes = nodes.iter().map(|node| node.size).sum();
    Ok(Plan {
        remote,
        nodes,
        bytes,
        selection,
    })
}
pub fn upload(plan: &Plan, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    c.check()?;
    if inventory(&plan.remote, plan.selection.as_deref(), c)? != plan.nodes {
        return Err(error("Uploadbron gewijzigd; maak een nieuw plan"));
    }
    new_remote(&plan.remote, c)?;
    let snapshot = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    for node in &plan.nodes {
        c.check()?;
        let path = snapshot.path().join(&node.path);
        let Some(expected) = &node.hash else {
            if !node.path.as_os_str().is_empty() {
                fs::create_dir(&path)?;
            }
            continue;
        };
        let source = node
            .source
            .as_ref()
            .ok_or_else(|| error("Ontbrekende uploadbron"))?;
        let mut input = local_file(source)?;
        if ops::file_version(&input.metadata()?) != node.version {
            return Err(error("Uploadbron gewijzigd voor snapshot"));
        }
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let mut remaining = node.size;
        let mut buffer = vec![0; 256 * 1024];
        while remaining > 0 {
            c.check()?;
            let length = buffer.len().min(remaining as usize);
            let n = input.read(&mut buffer[..length])?;
            if n == 0 {
                return Err(error("Uploadbron ingekort"));
            }
            output.write_all(&buffer[..n])?;
            remaining -= n as u64;
            c.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        output.sync_all()?;
        if ops::file_version(&input.metadata()?) != node.version
            || ops::file_version(&fs::symlink_metadata(source)?) != node.version
            || ops::checksum_file_bounded(local_file(&path)?, c, node.size)? != *expected
        {
            return Err(error("Uploadbron/snapshot gewijzigd"));
        }
    }
    if inventory(&plan.remote, plan.selection.as_deref(), c)? != plan.nodes {
        return Err(error(
            "Uploadbron gewijzigd tijdens snapshot; niets geüpload",
        ));
    }
    new_remote(&plan.remote, c)?;
    let result = (|| -> io::Result<()> {
        for node in &plan.nodes {
            c.check()?;
            let mut remote = plan.remote.clone();
            remote.transfer.mode = tools::TransferMode::Binary; // Final size check is byte-exact.
            remote.path.push_str(node.path.to_str().unwrap());
            remote.local = snapshot.path().join(&node.path);
            if node.hash.is_none() {
                if !remote.path.ends_with('/') {
                    remote.path.push('/');
                }
                remote.action = RemoteAction::Mkdir;
                c.record(format!("Externe mapaanmaak gestart: {}", remote.path));
            } else {
                remote.action = RemoteAction::Upload;
                c.status(format!("Mapupload: {}", remote.path));
            }
            tools::remote(&remote, protected, c)?;
            c.record(format!("Server bevestigde mapuploaditem: {}", remote.path));
        }
        let mut expected =
            std::collections::BTreeMap::<&Path, std::collections::BTreeMap<&str, &Node>>::new();
        for node in &plan.nodes {
            if node.hash.is_none() {
                expected.entry(&node.path).or_default();
            }
            if let Some(parent) = node.path.parent() {
                expected
                    .entry(parent)
                    .or_default()
                    .insert(node.path.file_name().unwrap().to_str().unwrap(), node);
            }
        }
        for (path, children) in expected {
            let mut remote = plan.remote.clone();
            remote.path.push_str(path.to_str().unwrap());
            if !remote.path.ends_with('/') {
                remote.path.push('/');
            }
            let listing = Browser::load(remote, c)?;
            if listing.entries.len() != children.len()
                || listing.entries.iter().any(|entry| {
                    children.get(entry.name.as_str()).is_none_or(|node| {
                        entry.directory != Some(node.hash.is_none())
                            || (node.hash.is_some() && entry.size != Some(node.size))
                    })
                })
            {
                return Err(error(
                    "Serverinhoud wijkt af van het uploadplan; geen volledige uploadbevestiging",
                ));
            }
        }
        Ok(())
    })();
    result.map_err(|e| error(format!("{e}\nMapupload onvolledig of uitkomst onzeker: {}:{}. De nieuwe map en voltooide/.part-bestanden kunnen achterblijven. Controleer de server; geen automatische verwijdering, hervatting of rollback.", plan.remote.server, plan.remote.path)))?;
    Ok(format!(
        "Mapupload door server bevestigd: {}:{} · {} bytes. Geen remote inhoudschecksum.",
        plan.remote.server, plan.remote.path, plan.bytes
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_inventory_is_bounded_hashed_and_ignores_unselected_siblings() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let c = Control::default();
        let tree = temp.path().join("tree");
        fs::create_dir_all(tree.join("empty"))?;
        fs::write(tree.join("é.txt"), "tree data")?;
        let file = temp.path().join("file");
        fs::write(&file, "file data")?;
        let mut remote = Remote {
            protocol: Protocol::Ftp,
            server: "fixture.invalid".into(),
            port: None,
            use_netrc: false,
            ca_file: None,
            path: "/new/".into(),
            action: RemoteAction::Browse,
            local: temp.path().into(),
            transfer: Default::default(),
        };
        let roots = vec![tree.clone(), file.clone()];
        let before = inventory(&remote, Some(&roots), &c)?;
        assert_eq!(before.len(), 5);
        assert!(before[0].source.is_none());
        assert!(before[0].path.as_os_str().is_empty());
        assert!(
            before
                .iter()
                .any(|n| n.path == Path::new("tree/empty") && n.hash.is_none())
        );
        assert!(
            before
                .iter()
                .any(|n| n.path == Path::new("file") && n.hash.is_some())
        );
        fs::write(temp.path().join("unrelated"), "ignore")?;
        assert!(inventory(&remote, Some(&roots), &c)? == before);
        fs::write(&file, "different")?;
        assert!(inventory(&remote, Some(&roots), &c)? != before);
        assert!(inventory(&remote, Some(&[]), &c).is_err());
        assert!(inventory(&remote, Some(&vec![file.clone(); 10_001]), &c).is_err());
        assert!(inventory(&remote, Some(&[tree.clone(), tree.join("é.txt")]), &c).is_err());
        let second = temp.path().join("second");
        fs::create_dir(&second)?;
        fs::write(second.join("file"), [])?;
        assert!(inventory(&remote, Some(&[file.clone(), second.join("file")]), &c).is_err());
        let link = tree.join("link");
        std::os::unix::fs::symlink(&file, &link)?;
        assert!(inventory(&remote, Some(&roots), &c).is_err());
        fs::remove_file(link)?;
        let huge = tree.join("huge");
        fs::File::create(&huge)?.set_len(MEMBER + 1)?;
        assert!(inventory(&remote, Some(&roots), &c).is_err());
        fs::remove_file(huge)?;
        let wildcard = temp.path().join("wild*.txt");
        fs::write(&wildcard, [])?;
        remote.protocol = Protocol::Sftp;
        assert!(inventory(&remote, Some(&[wildcard]), &c).is_err());
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(inventory(&remote, Some(&roots), &c).is_err());
        Ok(())
    }

    #[test]
    fn local_inventory_rejects_unbounded_unsafe_and_changed_sources() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        let file = source.join("file");
        fs::write(&file, "first")?;
        let mut remote = Remote {
            protocol: Protocol::Ftp,
            server: "example.invalid".into(),
            port: None,
            use_netrc: false,
            ca_file: None,
            path: "/new/".into(),
            action: RemoteAction::Browse,
            local: source.clone(),
            transfer: Default::default(),
        };
        let c = Control::default();
        let before = inventory(&remote, None, &c)?;
        fs::write(&file, "other")?;
        assert!(inventory(&remote, None, &c)? != before);
        assert!(ops::checksum_file_bounded(local_file(&file)?, &c, 4).is_err());
        for name in ["link", "bad:name", "bad\nname"] {
            let path = source.join(name);
            if name == "link" {
                std::os::unix::fs::symlink("file", &path)?;
            } else {
                fs::write(&path, [])?;
            }
            assert!(inventory(&remote, None, &c).is_err());
            fs::remove_file(path)?;
        }
        let fifo = source.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(inventory(&remote, None, &c).is_err());
        fs::remove_file(fifo)?;
        let huge = source.join("huge");
        fs::File::create(&huge)?.set_len(MEMBER + 1)?;
        assert!(inventory(&remote, None, &c).is_err());
        fs::remove_file(huge)?;
        remote.protocol = Protocol::Sftp;
        let wildcard = source.join("wild*.txt");
        fs::write(&wildcard, [])?;
        assert!(inventory(&remote, None, &c).is_err());
        fs::remove_file(wildcard)?;
        remote.local = file.clone();
        assert!(inventory(&remote, None, &c).is_err());
        remote.local = source;
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(inventory(&remote, None, &c).is_err());
        assert_eq!(fs::read_to_string(file)?, "other");
        Ok(())
    }
}
