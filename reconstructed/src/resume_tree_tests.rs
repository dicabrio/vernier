use super::*;
use std::os::unix::fs::{MetadataExt, symlink};
fn interrupted(root: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let source = root.join("source");
    let destination = root.join("destination");
    fs::create_dir(&source)?;
    fs::write(source.join("a.bin"), b"finished first")?;
    fs::write(
        source.join("b.bin"),
        (0..3 * 1024 * 1024)
            .map(|i| (i % 251) as u8)
            .collect::<Vec<_>>(),
    )?;
    fs::create_dir(source.join("empty"))?;
    fs::create_dir(source.join("é folder"))?;
    fs::write(source.join("é folder/zero"), [])?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "resume_tree::tests::tree_resume_after_process_exit_reuses_complete_and_partial_files",
            "--nocapture",
        ])
        .env("VERNIER_TREE_RESUME_TESTROOT", root)
        .output()?;
    assert!(
        child.status.success(),
        "{} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(!destination.exists());
    Ok((source, destination))
}
#[test]
fn tree_resume_after_process_exit_reuses_complete_and_partial_files() -> io::Result<()> {
    if let Some(root) = std::env::var_os("VERNIER_TREE_RESUME_TESTROOT") {
        let root = PathBuf::from(root);
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(1024 * 1024);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        let result = copy(
            &root.join("source"),
            &root.join("destination"),
            &[],
            &Control::default(),
        );
        assert!(result.is_err());
        std::process::exit(0);
    }
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let root = location(&file::normalized(&destination)?);
    let state = read_state(&root, &file::normalized(&destination)?)?;
    let index = state
        .nodes
        .iter()
        .position(|n| n.path == Path::new("b.bin"))
        .unwrap();
    let partial = file::location(&root.join("jobs").join(format!("{index:08}")).join("out"))
        .join("data.part");
    assert_eq!(fs::metadata(&partial)?.len(), 1024 * 1024);
    let first = fs::metadata(root.join("payload/a.bin"))?.ino();
    let second = fs::metadata(&partial)?.ino();
    let c = Control::default();
    copy(&source, &destination, &[], &c)?;
    assert_eq!(fs::read(destination.join("a.bin"))?, b"finished first");
    assert_eq!(
        fs::read(source.join("b.bin"))?,
        fs::read(destination.join("b.bin"))?
    );
    assert_eq!(fs::metadata(destination.join("a.bin"))?.ino(), first);
    assert_eq!(fs::metadata(destination.join("b.bin"))?.ino(), second);
    assert!(destination.join("empty").is_dir());
    assert_eq!(fs::metadata(destination.join("é folder/zero"))?.len(), 0);
    assert!(
        c.events
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains("Hervat vanaf 1048576"))
    );
    assert!(!root.join("payload").exists());
    assert!(root.join("jobs").exists());
    assert!(copy(&source, &destination, &[], &Control::default()).is_err());
    let empty = temp.path().join("empty-source");
    fs::create_dir(&empty)?;
    copy(
        &empty,
        &temp.path().join("empty-copy"),
        &[],
        &Control::default(),
    )?;
    assert_eq!(fs::read_dir(temp.path().join("empty-copy"))?.count(), 0);
    Ok(())
}
#[test]
fn tree_resume_refuses_changed_sources_targets_and_untrusted_state() -> io::Result<()> {
    for scenario in [
        "source",
        "added",
        "payload",
        "foreign",
        "state",
        "symlink",
        "duplicate",
    ] {
        let temp = tempfile::tempdir()?;
        let (source, destination) = interrupted(temp.path())?;
        let root = location(&file::normalized(&destination)?);
        match scenario {
            "duplicate" => {
                fs::copy(root.join("payload/a.bin"), root.join("jobs/00000001/out"))?;
            }
            "source" => fs::write(source.join("a.bin"), b"changed")?,
            "added" => fs::write(source.join("new"), b"added")?,
            "payload" => fs::write(root.join("payload/a.bin"), b"wrong")?,
            "foreign" => fs::write(root.join("payload/foreign"), b"keep")?,
            "state" => fs::write(root.join("state.json"), b"broken")?,
            "symlink" => {
                fs::remove_file(root.join("payload/a.bin"))?;
                symlink(source.join("a.bin"), root.join("payload/a.bin"))?;
            }
            _ => unreachable!(),
        }
        let before = fs::read(source.join("a.bin"))?;
        assert!(
            copy(&source, &destination, &[], &Control::default()).is_err(),
            "{scenario}"
        );
        assert!(!destination.exists());
        assert_eq!(fs::read(source.join("a.bin"))?, before);
    }
    Ok(())
}
#[test]
fn tree_resume_lock_bounds_manifest_and_containment() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    fs::create_dir(&source)?;
    fs::write(source.join("file"), b"data")?;
    let dest = temp.path().join("out");
    let root = location(&file::normalized(&dest)?);
    let held = file::lock_directory(&root, true)?;
    assert!(copy(&source, &dest, &[], &Control::default()).is_err());
    assert!(forget(&dest, &[], &Control::default()).is_err());
    drop(held);
    assert!(copy(&source, &source.join("inside"), &[], &Control::default()).is_err());
    assert!(!source.join("inside").exists());
    assert!(
        copy(
            &source,
            &dest,
            &[temp.path().canonicalize()?],
            &Control::default()
        )
        .is_err()
    );
    let c = Control::default();
    c.cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(copy(&source, &dest, &[], &c).is_err());
    symlink(source.join("file"), source.join("link"))?;
    assert!(copy(&source, &dest, &[], &Control::default()).is_err());
    fs::remove_file(source.join("link"))?;
    fs::File::create(source.join("huge"))?.set_len(TOTAL + 1)?;
    assert!(copy(&source, &dest, &[], &Control::default()).is_err());
    fs::remove_file(source.join("huge"))?;
    let mut nodes = inventory(&source, &Control::default())?;
    nodes[1].path = "../escape".into();
    assert!(validate(&nodes).is_err());
    nodes[1].path = "missing/file".into();
    assert!(validate(&nodes).is_err());
    let many: Vec<_> = std::iter::once(Node {
        path: PathBuf::new(),
        version: Default::default(),
        hash: None,
    })
    .chain((0..10_000).map(|i| Node {
        path: format!("d{i:05}").into(),
        version: Default::default(),
        hash: None,
    }))
    .collect();
    assert!(validate(&many).is_err());
    fs::write(root.join("foreign"), b"keep")?;
    assert!(copy(&source, &dest, &[], &Control::default()).is_err());
    assert!(forget(&dest, &[], &Control::default()).is_err());
    assert!(!root.join("state.json").exists());
    assert_eq!(fs::read(root.join("foreign"))?, b"keep");
    assert!(!dest.exists());
    Ok(())
}
#[test]
#[ignore = "Uses native Trash for owned map-resume fixtures"]
fn tree_resume_cleanup_preserves_source_and_published_destination() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let before = fs::read(source.join("b.bin"))?;
    forget(&destination, &[], &Control::default())?;
    assert!(!location(&file::normalized(&destination)?).exists());
    assert!(!destination.exists());
    copy(&source, &destination, &[], &Control::default())?;
    forget(&destination, &[], &Control::default())?;
    assert_eq!(fs::read(source.join("b.bin"))?, before);
    assert_eq!(fs::read(destination.join("b.bin"))?, before);
    let initial = temp.path().join("initial");
    let root = location(&file::normalized(&initial)?);
    drop(file::lock_directory(&root, true)?);
    let mut broken = file::open_private(&root.join("state.new"), true, true, STATE)?;
    broken.write_all(b"partial manifest")?;
    drop(broken);
    forget(&initial, &[], &Control::default())?;
    assert!(!root.exists());
    assert!(!initial.exists());
    Ok(())
}
