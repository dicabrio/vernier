use super::*;
use crate::{archive, tools};
use std::sync::atomic::Ordering;

fn fixture(
    root: &Path,
    suffix: &str,
    key: Option<&tools::ZipPassword>,
) -> io::Result<(PathBuf, Browser)> {
    let source = root.join("folder");
    fs::create_dir(&source)?;
    fs::create_dir(source.join("empty"))?;
    fs::write(source.join("é.txt"), b"move fixture")?;
    let keep = root.join("keep.txt");
    fs::write(&keep, b"keep")?;
    let path = root.join(format!("source.{suffix}"));
    let c = Control::default();
    let inputs = vec![source, keep];
    if crate::tar_archive::supported(&path) {
        crate::tar_archive::create(&inputs, &path, &[], &c)?;
    } else if crate::seven_archive::supported(&path) {
        crate::seven_archive::create(&inputs, &path, &[], &c)?;
    } else {
        tools::zip_create(&inputs, &path, &[], &c, key)?;
    }
    let mut browser = Browser::load(&path, &c)?;
    browser.source.password = key.cloned();
    Ok((path, browser))
}
fn backups(root: &Path) -> Vec<PathBuf> {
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
fn archive_move_two_phases_five_formats_preserve_old_archive_and_unselected() -> io::Result<()> {
    for suffix in ["zip", "tar", "tar.gz", "tgz", "7z"] {
        let temp = tempfile::tempdir()?;
        let (source, browser) = fixture(temp.path(), suffix, None)?;
        let original = fs::read(&source)?;
        let target = temp.path().join("moved");
        let plan = Plan::new(&browser, vec!["folder".into()], target.clone())?;
        let copied = work::run(
            Work::ArchiveMoveCopy(Box::new(plan)),
            &[],
            &Control::default(),
        )?;
        assert_eq!(fs::read(&source)?, original);
        assert!(backups(temp.path()).is_empty());
        assert_eq!(fs::read(target.join("folder/é.txt"))?, b"move fixture");
        assert!(target.join("folder/empty").is_dir());
        let mut app = crate::App::new(temp.path().into(), false);
        let (tx, rx) = std::sync::mpsc::channel();
        app.pending = Some(rx);
        app.control.cancelled.store(true, Ordering::Relaxed);
        tx.send(Ok(crate::Outcome::Report(copied))).unwrap();
        app.poll(&eframe::egui::Context::default());
        let copied = app
            .report
            .take()
            .expect("late cancellation must retain the published-copy report");
        assert_eq!(fs::read(&source)?, original);
        assert!(app.dialog.is_none());
        let Some(next) = copied.follow_up else {
            panic!("second confirmation")
        };
        assert!(matches!(&*next, Work::ArchiveMoveFinish(_)));
        let duplicate = (*next).clone();
        work::run(*next, &[], &Control::default())?;
        assert!(work::run(duplicate, &[], &Control::default()).is_err());
        let current = Browser::load(&source, &Control::default())?;
        assert_eq!(current.root_paths(), vec![PathBuf::from("keep.txt")]);
        assert_eq!(
            fs::read(backups(temp.path())[0].join(source.file_name().unwrap()))?,
            original
        );
    }
    Ok(())
}
#[test]
fn archive_move_refuses_modified_missing_or_extended_copy_and_stale_source() -> io::Result<()> {
    for change in ["content", "missing", "extra", "symlink", "source"] {
        let temp = tempfile::tempdir()?;
        let (source, browser) = fixture(temp.path(), "zip", None)?;
        let original = fs::read(&source)?;
        let target = temp.path().join("target");
        let copied = Plan::new(&browser, vec!["folder".into()], target.clone())?
            .copy(&[], &Control::default())?;
        let file = target.join("folder/é.txt");
        match change {
            "content" => fs::write(&file, b"edited")?,
            "missing" => fs::remove_file(&file)?,
            "extra" => fs::write(target.join("extra.txt"), b"new")?,
            "symlink" => {
                fs::remove_file(&file)?;
                std::os::unix::fs::symlink(&source, &file)?;
            }
            _ => fs::write(&source, b"external writer")?,
        }
        assert!(copied.finish(&[], &Control::default()).is_err());
        if change != "source" {
            assert_eq!(fs::read(&source)?, original);
        } else {
            assert_eq!(fs::read(&source)?, b"external writer");
        }
        assert!(backups(temp.path()).is_empty());
        assert!(target.exists());
    }
    Ok(())
}
#[test]
fn archive_move_publication_and_final_fence_failures_never_clean_source() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (source, browser) = fixture(temp.path(), "zip", None)?;
    let original = fs::read(&source)?;
    let target = temp.path().join("target");
    let plan = Plan::new(&browser, vec!["folder".into()], target.clone())?;
    let failure = plan.copy_checked(&[], &Control::default(), &|target| {
        fs::write(target.join("folder/é.txt"), b"tamper")
    });
    let Err(error) = failure else {
        panic!("modified published copy accepted")
    };
    assert!(error.to_string().contains("BRON NIET GEWIJZIGD"));
    assert_eq!(fs::read(&source)?, original);
    assert!(target.exists());
    assert!(plan.copy(&[], &Control::default()).is_err());
    let other = temp.path().join("other");
    let copied = Plan::new(&browser, vec!["folder".into()], other.clone())?
        .copy(&[], &Control::default())?;
    assert!(
        copied
            .finish_checked(&[], &Control::default(), &|| fs::write(
                other.join("folder/é.txt"),
                b"late change"
            ))
            .is_err()
    );
    assert_eq!(fs::read(&source)?, original);
    assert!(backups(temp.path()).is_empty());
    let canceled = temp.path().join("canceled");
    let c = Control::default();
    let result = Plan::new(&browser, vec!["folder".into()], canceled.clone())?.copy_checked(
        &[],
        &c,
        &|_| {
            c.cancelled.store(true, Ordering::Relaxed);
            Ok(())
        },
    );
    let Err(error) = result else {
        panic!("post-publication cancellation")
    };
    assert!(error.to_string().contains("BRON NIET GEWIJZIGD"));
    assert!(canceled.exists());
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}
#[test]
fn archive_move_encrypted_nested_source_and_ephemeral_destination_guard() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let (inner, _) = fixture(temp.path(), "tar", None)?;
    let key = tools::ZipPassword::new("outer move fixture key")?;
    let root = temp.path().join("outer.zip");
    tools::zip_create(&[inner], &root, &[], &c, Some(&key))?;
    let original = fs::read(&root)?;
    let mut parent = Browser::load(&root, &c)?;
    parent.source.password = Some(key);
    let entry = parent
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("source.tar"))
        .unwrap()
        .clone();
    let mut child = archive::nested(&parent.source, &entry, &c)?;
    child.parent = Some(Box::new(parent));
    let unsafe_target = child.source.temporary_root().unwrap().join("vanishing");
    assert!(
        Plan::new(&child, vec!["folder".into()], unsafe_target.clone())?
            .copy(&[], &c)
            .is_err()
    );
    assert!(!unsafe_target.exists());
    let target = temp.path().join("moved");
    let plan = Plan::new(&child, vec!["folder".into()], target.clone())?;
    drop(child);
    let copied = plan.copy(&[], &c)?;
    copied.finish(&[], &c)?;
    assert_eq!(fs::read(target.join("folder/é.txt"))?, b"move fixture");
    assert_eq!(
        fs::read(backups(temp.path())[0].join("outer.zip"))?,
        original
    );
    let mut parent = Browser::load(&root, &c)?;
    assert!(parent.encrypted());
    parent.source.password = copied.plan.root().password.clone();
    let entry = parent
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("source.tar"))
        .unwrap()
        .clone();
    let rebuilt = archive::nested(&parent.source, &entry, &c)?;
    assert_eq!(rebuilt.root_paths(), vec![PathBuf::from("keep.txt")]);
    Ok(())
}
#[test]
fn archive_move_keys_protected_paths_and_pre_cancel() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let key = tools::ZipPassword::new("encrypted fixture key")?;
    let (source, mut browser) = fixture(temp.path(), "zip", Some(&key))?;
    let target = temp.path().join("target");
    assert!(Plan::new(&browser, browser.root_paths(), target.clone()).is_err());
    browser.source.password = None;
    assert!(Plan::new(&browser, vec!["folder".into()], target.clone()).is_err());
    browser.source.password = Some(key);
    let plan = Plan::new(&browser, vec!["folder".into()], target.clone())?;
    let c = Control::default();
    c.cancelled.store(true, Ordering::Relaxed);
    assert!(plan.copy(&[], &c).is_err());
    assert!(!target.exists());
    assert!(
        plan.copy(&[source.canonicalize()?], &Control::default())
            .is_err()
    );
    assert!(!target.exists());
    let copy = plan.copy(&[], &Control::default())?;
    copy.finish(&[], &Control::default())?;
    assert!(Browser::load(&source, &Control::default())?.encrypted());
    Ok(())
}
