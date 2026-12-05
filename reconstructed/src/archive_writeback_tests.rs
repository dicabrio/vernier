use super::*;
use crate::{
    archive, tools,
    work::{self, Work},
};
use std::sync::atomic::Ordering;

fn create(input: &Path, output: &Path, key: Option<&ZipPassword>) -> io::Result<()> {
    let c = Control::default();
    if crate::tar_archive::supported(output) {
        crate::tar_archive::create(&[input.into()], output, &[], &c).map(|_| ())
    } else if crate::seven_archive::supported(output) {
        crate::seven_archive::create(&[input.into()], output, &[], &c).map(|_| ())
    } else {
        tools::zip_create(&[input.into()], output, &[], &c, key).map(|_| ())
    }
}
fn enter(parent: Browser, member: &str) -> io::Result<Browser> {
    let entry = parent
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new(member))
        .unwrap()
        .clone();
    let mut child = archive::nested(&parent.source, &entry, &Control::default())?;
    child.parent = Some(Box::new(parent));
    Ok(child)
}
fn fixture(root: &Path, inner: &str, outer: &str) -> io::Result<(PathBuf, PathBuf, Browser)> {
    let input = root.join("item.txt");
    fs::write(&input, b"original data")?;
    let folder = root.join("folder !");
    fs::create_dir(&folder)?;
    let inside = folder.join(format!("inner !.{inner}"));
    create(&input, &inside, None)?;
    let outside = root.join(format!("outer.{outer}"));
    create(&folder, &outside, None)?;
    let child = enter(
        Browser::load(&outside, &Control::default())?,
        &format!("folder !/inner !.{inner}"),
    )?;
    Ok((outside, inside, child))
}
fn rename() -> Edit {
    Edit::Rename("item.txt".into(), "renamed.txt".into())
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
fn nested_writeback_five_formats_relative_member_and_snapshot_lifetime() -> io::Result<()> {
    for (inner, outer) in [
        ("zip", "tgz"),
        ("tar", "7z"),
        ("tar.gz", "zip"),
        ("tgz", "tar"),
        ("7z", "tar.gz"),
    ] {
        let temp = tempfile::tempdir()?;
        let (root, inside, browser) = fixture(temp.path(), inner, outer)?;
        let original = fs::read(&root)?;
        let original_inner = fs::read(&inside)?;
        let snapshot = browser.source.path.clone();
        let request = Request::new(&browser, rename(), None)?;
        drop(browser);
        assert!(snapshot.exists());
        let report = work::run(
            Work::ArchiveWriteback(Box::new(request.clone())),
            &[],
            &Control::default(),
        )?;
        assert!(report.text.contains("HELE archiefketen"));
        let roots = backups(temp.path());
        assert_eq!(roots.len(), 1);
        assert_eq!(
            fs::read(roots[0].join(root.file_name().unwrap()))?,
            original
        );
        assert_eq!(fs::read(&inside)?, original_inner);
        let rebuilt = enter(
            Browser::load(&root, &Control::default())?,
            &format!("folder !/inner !.{inner}"),
        )?;
        let entry = rebuilt
            .entries()
            .into_iter()
            .find(|e| e.path == Path::new("renamed.txt"))
            .unwrap()
            .clone();
        assert!(
            matches!(archive::preview(&rebuilt.source, &entry, &Control::default())?, tools::View::Text(text) if text.contains("original data"))
        );
        assert!(request.save(&[], &Control::default()).is_err());
        drop(request);
        assert!(!snapshot.exists());
    }
    Ok(())
}

#[test]
fn nested_writeback_encrypted_ancestry_and_child_key_rotation() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let input = temp.path().join("item.txt");
    fs::write(&input, b"private payload")?;
    let child_key = ZipPassword::new("old child fixture key")?;
    let new_key = ZipPassword::new("new child fixture key")?;
    let outer_key = ZipPassword::new("outer fixture key")?;
    let inner = temp.path().join("child.zip");
    create(&input, &inner, Some(&child_key))?;
    let middle = temp.path().join("middle.tar");
    create(&inner, &middle, None)?;
    let root = temp.path().join("outer.zip");
    create(&middle, &root, Some(&outer_key))?;
    let original = fs::read(&root)?;
    let mut parent = Browser::load(&root, &c)?;
    parent.source.password = Some(outer_key.clone());
    let middle_browser = enter(parent, "middle.tar")?;
    assert!(middle_browser.source.encrypted_snapshot);
    let mut child = enter(middle_browser, "child.zip")?;
    child.source.password = Some(child_key);
    assert!(child.source.encrypted_snapshot);
    Request::new(&child, rename(), Some(new_key.clone()))?.save(&[], &c)?;
    let mut parent = Browser::load(&root, &c)?;
    assert!(parent.encrypted());
    parent.source.password = Some(outer_key);
    let mut rebuilt = enter(enter(parent, "middle.tar")?, "child.zip")?;
    assert!(rebuilt.encrypted());
    rebuilt.source.password = Some(new_key);
    let entry = rebuilt
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("renamed.txt"))
        .unwrap()
        .clone();
    assert!(
        matches!(archive::preview(&rebuilt.source, &entry, &c)?, tools::View::Text(text) if text.contains("private payload"))
    );
    assert_eq!(
        fs::read(backups(temp.path())[0].join("outer.zip"))?,
        original
    );
    Ok(())
}

#[test]
fn nested_writeback_four_levels_and_empty_child() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let mut previous = temp.path().join("item.txt");
    fs::write(&previous, b"four levels")?;
    for name in [
        "deep.zip",
        "third.tar",
        "second.tgz",
        "first.7z",
        "root.zip",
    ] {
        let next = temp.path().join(name);
        create(&previous, &next, None)?;
        previous = next;
    }
    let root = previous;
    let original = fs::read(&root)?;
    let mut child = Browser::load(&root, &c)?;
    for name in ["first.7z", "second.tgz", "third.tar", "deep.zip"] {
        child = enter(child, name)?;
    }
    let request = Request::new(&child, Edit::Omit(vec!["item.txt".into()]), None)?;
    assert_eq!(request.parents.len(), 4);
    request.save(&[], &c)?;
    let mut rebuilt = Browser::load(&root, &c)?;
    for name in ["first.7z", "second.tgz", "third.tar", "deep.zip"] {
        rebuilt = enter(rebuilt, name)?;
    }
    assert!(rebuilt.entries().is_empty());
    assert_eq!(
        fs::read(backups(temp.path())[0].join("root.zip"))?,
        original
    );
    let extra = temp.path().join("added.txt");
    fs::write(&extra, b"nested import")?;
    Request::new(
        &rebuilt,
        Edit::Import {
            locals: vec![extra.clone()],
            directory: PathBuf::new(),
            replace: false,
        },
        None,
    )?
    .save(&[], &c)?;
    let mut imported = Browser::load(&root, &c)?;
    for name in ["first.7z", "second.tgz", "third.tar", "deep.zip"] {
        imported = enter(imported, name)?;
    }
    let entry = imported
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("added.txt"))
        .unwrap()
        .clone();
    assert!(
        matches!(archive::preview(&imported.source,&entry,&c)?,tools::View::Text(text) if text.contains("nested import"))
    );
    assert_eq!(fs::read(extra)?, b"nested import");
    assert_eq!(backups(temp.path()).len(), 2);
    Ok(())
}

#[test]
fn nested_writeback_final_manifest_and_late_cancellation_preserve_root() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (root, _, browser) = fixture(temp.path(), "zip", "zip")?;
    let original = fs::read(&root)?;
    let request = Request::new(&browser, rename(), None)?;
    let result = request.save_checked(&[], &Control::default(), &|stage| {
        let candidate = fs::read_dir(stage.join("0"))?.next().unwrap()?.path();
        fs::write(candidate, b"tampered intermediate")
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&root)?, original);
    assert!(backups(temp.path()).is_empty());
    let c = Control::default();
    assert!(
        request
            .save_checked(&[], &c, &|_| {
                c.cancelled.store(true, Ordering::Relaxed);
                Ok(())
            })
            .is_err()
    );
    assert_eq!(fs::read(&root)?, original);
    assert!(backups(temp.path()).is_empty());
    Ok(())
}

#[test]
fn nested_writeback_refuses_changed_protected_cancelled_detached_and_bad_chain() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let (root, _, mut browser) = fixture(temp.path(), "zip", "zip")?;
    let original = fs::read(&root)?;
    let request = Request::new(&browser, rename(), None)?;
    assert!(
        request
            .save(&[root.canonicalize()?], &Control::default())
            .is_err()
    );
    let c = Control::default();
    c.cancelled.store(true, Ordering::Relaxed);
    assert!(request.save(&[], &c).is_err());
    assert_eq!(fs::read(&root)?, original);
    browser.parent_member = Some("../escape.zip".into());
    assert!(Request::new(&browser, rename(), None).is_err());
    browser.parent_member = Some("folder !/inner !.zip".into());
    browser.parent.as_mut().unwrap().source.password = Some(ZipPassword::new("short")?);
    assert!(Request::new(&browser, rename(), None).is_err());
    browser.parent = None;
    assert!(Request::new(&browser, rename(), None).is_err());
    fs::write(&request.source.path, b"changed snapshot")?;
    assert!(request.save(&[], &Control::default()).is_err());
    assert_eq!(fs::read(&root)?, original);
    fs::write(&root, b"external writer")?;
    assert!(request.save(&[], &Control::default()).is_err());
    assert_eq!(fs::read(&root)?, b"external writer");
    assert!(backups(temp.path()).is_empty());
    Ok(())
}
