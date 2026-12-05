use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

fn interrupted(root: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let source = root.join("source.bin");
    let destination = root.join("copied.bin");
    let bytes: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    fs::write(&source, bytes)?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "resume_copy::tests::resume_survives_process_exit_after_partial_write",
            "--nocapture",
        ])
        .env("VERNIER_RESUME_TESTROOT", root)
        .output()?;
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!destination.exists());
    assert_eq!(
        fs::metadata(location(&normalized(&destination)?).join("data.part"))?.len(),
        1024 * 1024
    );
    Ok((source, destination))
}
#[test]
fn resume_survives_process_exit_after_partial_write() -> io::Result<()> {
    if let Some(root) = std::env::var_os("VERNIER_RESUME_TESTROOT") {
        let root = PathBuf::from(root);
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(1024 * 1024);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        assert!(
            copy(
                &root.join("source.bin"),
                &root.join("copied.bin"),
                &[],
                &Control::default()
            )
            .is_err()
        );
        std::process::exit(0);
    }
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let root = location(&normalized(&destination)?);
    assert_eq!(fs::metadata(&root)?.permissions().mode() & 0o777, 0o700);
    for name in ["lock", "state.json", "data.part"] {
        assert_eq!(
            fs::metadata(root.join(name))?.permissions().mode() & 0o777,
            0o600
        );
    }
    let report = copy(&source, &destination, &[], &Control::default())?;
    assert!(report.contains("Hervat vanaf 1048576"));
    assert_eq!(fs::read(&source)?, fs::read(&destination)?);
    assert!(!root.join("data.part").exists());
    assert!(root.join("state.json").exists());
    assert!(copy(&source, &destination, &[], &Control::default()).is_err());
    assert_eq!(fs::read(&source)?, fs::read(&destination)?);
    let empty = temp.path().join("empty");
    fs::write(&empty, [])?;
    copy(
        &empty,
        &temp.path().join("empty-copy"),
        &[],
        &Control::default(),
    )?;
    assert_eq!(fs::metadata(temp.path().join("empty-copy"))?.len(), 0);
    Ok(())
}
#[test]
fn resume_refuses_changed_source_corrupt_partial_and_unsafe_state() -> io::Result<()> {
    for scenario in [
        "source",
        "partial",
        "state",
        "identity",
        "symlink",
        "hardlink",
        "unknown",
        "permissions",
    ] {
        let temp = tempfile::tempdir()?;
        let (source, destination) = interrupted(temp.path())?;
        let root = location(&normalized(&destination)?);
        let part = root.join("data.part");
        match scenario {
            "source" => {
                let mut f = fs::OpenOptions::new().write(true).open(&source)?;
                f.write_all(b"changed")?;
            }
            "partial" => {
                let mut f = fs::OpenOptions::new().write(true).open(&part)?;
                f.write_all(b"changed")?;
            }
            "state" => fs::write(root.join("state.json"), b"broken")?,
            "identity" => {
                fs::rename(&part, temp.path().join("old-part"))?;
                fs::copy(temp.path().join("old-part"), &part)?;
            }
            "symlink" => {
                fs::remove_file(&part)?;
                symlink(&source, &part)?;
            }
            "hardlink" => {
                fs::hard_link(&part, temp.path().join("part-alias"))?;
            }
            "unknown" => fs::write(root.join("foreign"), b"keep")?,
            "permissions" => fs::set_permissions(&part, fs::Permissions::from_mode(0o644))?,
            _ => unreachable!(),
        }
        let before = fs::read(&source)?;
        let saved = fs::read(&part)?;
        assert!(
            copy(&source, &destination, &[], &Control::default()).is_err(),
            "{scenario}"
        );
        assert!(!destination.exists());
        assert_eq!(fs::read(&source)?, before);
        assert_eq!(fs::read(&part)?, saved);
    }
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let root = location(&normalized(&destination)?);
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(root.join("state.json"))?)?;
    state["hash"] = serde_json::Value::String("0".repeat(64));
    fs::write(root.join("state.json"), serde_json::to_vec(&state)?)?;
    assert!(copy(&source, &destination, &[], &Control::default()).is_err());
    assert!(!destination.exists());
    assert_eq!(fs::read(root.join("data.part"))?, fs::read(&source)?);
    Ok(())
}
#[test]
fn resume_lock_cancel_protection_and_bounds() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let dest = normalized(&destination)?;
    let held = stage(&dest, false)?;
    assert!(copy(&source, &destination, &[], &Control::default()).is_err());
    assert!(forget(&destination, &[], &Control::default()).is_err());
    drop(held);
    let c = Control::default();
    c.cancelled.store(true, Ordering::Relaxed);
    assert!(copy(&source, &destination, &[], &c).is_err());
    assert!(location(&dest).join("data.part").exists());
    assert!(
        copy(
            &source,
            &destination,
            &[temp.path().canonicalize()?],
            &Control::default()
        )
        .is_err()
    );
    assert!(
        forget(
            &destination,
            &[temp.path().canonicalize()?],
            &Control::default()
        )
        .is_err()
    );
    let link = temp.path().join("link");
    symlink(&source, &link)?;
    assert!(
        copy(
            &link,
            &temp.path().join("link-copy"),
            &[],
            &Control::default()
        )
        .is_err()
    );
    assert!(
        copy(
            temp.path(),
            &temp.path().join("directory-copy"),
            &[],
            &Control::default()
        )
        .is_err()
    );
    let large = temp.path().join("sparse");
    fs::File::create(&large)?.set_len(LIMIT + 1)?;
    assert!(
        copy(
            &large,
            &temp.path().join("large-copy"),
            &[],
            &Control::default()
        )
        .is_err()
    );
    assert!(!location(&normalized(&temp.path().join("large-copy"))?).exists());
    assert!(copy(&source, &source, &[], &Control::default()).is_err());
    Ok(())
}
#[test]
#[ignore = "Uses native Trash for an owned resumable-copy fixture"]
fn resume_cleanup_trashes_only_owned_progress() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (source, destination) = interrupted(temp.path())?;
    let root = location(&normalized(&destination)?);
    let before = fs::read(&source)?;
    forget(&destination, &[], &Control::default())?;
    assert!(!root.exists());
    assert!(!destination.exists());
    assert_eq!(fs::read(&source)?, before);
    copy(&source, &destination, &[], &Control::default())?;
    forget(&destination, &[], &Control::default())?;
    assert!(!root.exists());
    assert_eq!(fs::read(&source)?, before);
    assert_eq!(fs::read(&destination)?, before);
    Ok(())
}
