use super::*;
use crate::archive_edit::Edit;
fn fixture(root: &std::path::Path, extension: &str) -> io::Result<PathBuf> {
    let input = root.join("item.txt");
    fs::write(&input, b"payload")?;
    let path = root.join(format!("source.{extension}"));
    let c = Control::default();
    if extension == "zip" {
        crate::tools::zip_create(&[input], &path, &[], &c, None)?;
    } else if extension == "7z" {
        crate::seven_archive::create(&[input], &path, &[], &c)?;
    } else {
        crate::tar_archive::create(&[input], &path, &[], &c)?;
    }
    Ok(path)
}
fn backups(root: &std::path::Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("vernier-archiefherstel-")
        })
        .collect()
}
#[test]
fn archive_save_swaps_all_writable_formats_and_keeps_old_inode_metadata() -> io::Result<()> {
    for extension in ["zip", "tar", "tar.gz", "tgz", "7z"] {
        let temp = tempfile::tempdir()?;
        let path = fixture(temp.path(), extension)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
        fs::write(path.join("..namedfork/rsrc"), b"resource fork")?;
        let original = fs::read(&path)?;
        let inode = fs::metadata(&path)?.ino();
        let browser = archive::Browser::load(&path, &Control::default())?;
        let result = save(
            &browser.source,
            &Edit::Rename("item.txt".into(), "renamed.txt".into()),
            None,
            &[],
            &Control::default(),
        )?;
        assert!(result.contains("Oude versie BEWAARD"));
        let changed = archive::Browser::load(&path, &Control::default())?;
        assert!(
            changed
                .entries()
                .iter()
                .any(|e| e.path == std::path::Path::new("renamed.txt"))
        );
        assert!(
            !changed
                .entries()
                .iter()
                .any(|e| e.path == std::path::Path::new("item.txt"))
        );
        assert_ne!(fs::metadata(&path)?.ino(), inode);
        assert_eq!(fs::metadata(&path)?.mode() & 0o777, 0o640);
        assert_eq!(fs::read(path.join("..namedfork/rsrc"))?, b"resource fork");
        let roots = backups(temp.path());
        assert_eq!(roots.len(), 1);
        assert_eq!(fs::metadata(&roots[0])?.mode() & 0o777, 0o700);
        let backup = roots[0].join(path.file_name().unwrap());
        assert_eq!(fs::read(&backup)?, original);
        assert_eq!(fs::metadata(&backup)?.ino(), inode);
        assert_eq!(fs::read_dir(&roots[0])?.count(), 2);
        assert!(fs::read_to_string(roots[0].join("HERSTEL.txt"))?.contains("Origineel SHA-256"));
        assert!(
            save(
                &browser.source,
                &Edit::Convert,
                None,
                &[],
                &Control::default()
            )
            .is_err()
        );
        let extra = temp.path().join("extra.txt");
        fs::write(&extra, b"imported")?;
        crate::work::run(
            crate::work::Work::ArchiveSave(
                changed.source,
                Edit::Import {
                    locals: vec![extra.clone()],
                    directory: PathBuf::new(),
                    replace: false,
                },
                None,
            ),
            &[],
            &Control::default(),
        )?;
        assert_eq!(backups(temp.path()).len(), 2);
        assert!(
            archive::Browser::load(&path, &Control::default())?
                .entries()
                .iter()
                .any(|e| e.path == std::path::Path::new("extra.txt"))
        );
        assert_eq!(fs::read(extra)?, b"imported");
    }
    Ok(())
}
#[test]
fn archive_save_refuses_stale_readonly_linked_protected_cancelled_and_races() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = fixture(temp.path(), "zip")?;
    let bytes = fs::read(&path)?;
    let c = Control::default();
    let source = archive::Browser::load(&path, &c)?.source;
    assert!(
        save(
            &source,
            &Edit::Convert,
            None,
            &[temp.path().canonicalize()?],
            &c
        )
        .is_err()
    );
    let link = temp.path().join("alias.zip");
    fs::hard_link(&path, &link)?;
    let linked = archive::Browser::load(&path, &c)?.source;
    assert!(save(&linked, &Edit::Convert, None, &[], &c).is_err());
    fs::remove_file(link)?;
    assert!(
        std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone deny write"])
            .arg(&path)
            .status()?
            .success()
    );
    let readonly = archive::Browser::load(&path, &c)?.source;
    assert!(save(&readonly, &Edit::Convert, None, &[], &c).is_err());
    assert!(
        std::process::Command::new("/bin/chmod")
            .arg("-N")
            .arg(&path)
            .status()?
            .success()
    );
    let source = archive::Browser::load(&path, &c)?.source;
    let cancel = Control::default();
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(save(&source, &Edit::Convert, None, &[], &cancel).is_err());
    assert_eq!(fs::read(&path)?, bytes);
    assert!(backups(temp.path()).is_empty());
    let stopped = Control::default();
    assert!(
        save_checked(&source, &Edit::Convert, None, &[], &stopped, &|| {
            stopped
                .cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(&path)?, bytes);
    assert!(backups(temp.path()).is_empty());
    assert!(
        save_checked(&source, &Edit::Convert, None, &[], &c, &|| {
            fs::write(&path, b"external writer")?;
            Ok(())
        })
        .is_err()
    );
    assert_eq!(fs::read(&path)?, b"external writer");
    assert!(backups(temp.path()).is_empty());
    Ok(())
}
#[test]
fn archive_save_aes_key_rotation_nested_refusal_and_no_plaintext_downgrade() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("file");
    fs::write(&input, b"secret fixture")?;
    let path = temp.path().join("encrypted.zip");
    let old = ZipPassword::new("old fixture password")?;
    let new = ZipPassword::new("new fixture password")?;
    let c = Control::default();
    crate::tools::zip_create(&[input], &path, &[], &c, Some(&old))?;
    let original = fs::read(&path)?;
    let mut browser = archive::Browser::load(&path, &c)?;
    browser.source.password = Some(old.clone());
    assert!(save(&browser.source, &Edit::Convert, None, &[], &c).is_err());
    assert!(backups(temp.path()).is_empty());
    save(&browser.source, &Edit::Convert, Some(&new), &[], &c)?;
    let mut current = archive::Browser::load(&path, &c)?;
    current.source.password = Some(new);
    archive::preview(&current.source, current.entries()[0], &c)?;
    current.source.password = Some(old);
    assert!(archive::preview(&current.source, current.entries()[0], &c).is_err());
    assert_eq!(
        fs::read(backups(temp.path())[0].join("encrypted.zip"))?,
        original
    );
    let outer = temp.path().join("outer.zip");
    crate::tools::zip_create(&[path], &outer, &[], &c, None)?;
    let parent = archive::Browser::load(&outer, &c)?;
    let inner = archive::nested(&parent.source, parent.entries()[0], &c)?;
    assert!(!inner.source.can_replace_local());
    assert!(save(&inner.source, &Edit::Convert, None, &[], &c).is_err());
    Ok(())
}
#[test]
fn archive_save_exchange_failure_retains_candidate_without_replacing_source() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = fixture(temp.path(), "zip")?;
    let original = fs::read(&path)?;
    let c = Control::default();
    let source = archive::Browser::load(&path, &c)?.source;
    let permissions = fs::metadata(temp.path())?.permissions();
    let result = save_checked(
        &source,
        &Edit::Rename("item.txt".into(), "new.txt".into()),
        None,
        &[],
        &c,
        &|| fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o500)),
    );
    fs::set_permissions(temp.path(), permissions)?;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("omwisseling mislukt"), "{error}");
    assert_eq!(fs::read(&path)?, original);
    let roots = backups(temp.path());
    assert_eq!(roots.len(), 1);
    let candidate = roots[0].join("source.zip");
    assert_ne!(fs::read(&candidate)?, original);
    assert!(
        archive::Browser::load(&candidate, &c)?
            .entries()
            .iter()
            .any(|e| e.path == std::path::Path::new("new.txt"))
    );
    assert!(roots[0].join("HERSTEL.txt").exists());
    Ok(())
}

#[test]
fn archive_save_refuses_result_above_browser_limit() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("x");
    fs::File::create(&input)?.set_len(LIMIT - 1536)?;
    let path = temp.path().join("source.tar");
    let c = Control::default();
    crate::tar_archive::create(&[input], &path, &[], &c)?;
    assert_eq!(fs::metadata(&path)?.len(), LIMIT);
    let source = archive::Browser::load(&path, &c)?.source;
    let hash = ops::checksum(&path, &c)?;
    assert!(
        save(
            &source,
            &Edit::Rename("x".into(), "n".repeat(120)),
            None,
            &[],
            &c
        )
        .is_err()
    );
    assert_eq!(ops::checksum(&path, &c)?, hash);
    assert!(backups(temp.path()).is_empty());
    Ok(())
}

#[test]
fn archive_save_write_failure_does_not_replace_original() -> io::Result<()> {
    const KEY: &str = "VERNIER_ARCHIVE_SAVE_FAILURE";
    if let Some(root) = std::env::var_os(KEY) {
        let root = PathBuf::from(root);
        let path = root.join("source.zip");
        let before = fs::read(&path)?;
        let c = Control::default();
        let source = archive::Browser::load(&path, &c)?.source;
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(64);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        assert!(save(&source, &Edit::Convert, None, &[], &c).is_err());
        assert_eq!(fs::read(&path)?, before);
        assert!(backups(&root).is_empty());
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    fixture(temp.path(), "zip")?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "archive_save::tests::archive_save_write_failure_does_not_replace_original",
            "--nocapture",
        ])
        .env(KEY, temp.path())
        .output()?;
    assert!(
        child.status.success(),
        "{} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    Ok(())
}
