use super::*;
use crate::work::{self, Work};

fn fixture(
    root: &std::path::Path,
    name: &str,
    file: &str,
    data: &[u8],
) -> io::Result<archive::Source> {
    let directory = root.join(format!("inputs-{name}"));
    fs::create_dir(&directory)?;
    let input = directory.join(file);
    fs::create_dir_all(input.parent().unwrap())?;
    fs::write(&input, data)?;
    let input = directory.join(file.split('/').next().unwrap());
    let path = root.join(name);
    if crate::seven_archive::supported(&path) {
        crate::seven_archive::create(&[input], &path, &[], &Control::default())?;
    } else if crate::tar_archive::supported(&path) {
        crate::tar_archive::create(&[input], &path, &[], &Control::default())?;
    } else {
        tools::zip_create(&[input], &path, &[], &Control::default(), None)?;
    }
    Ok(archive::Browser::load(&path, &Control::default())?.source)
}
fn target(source: archive::Source, destination: PathBuf) -> Target {
    Target {
        source,
        destination,
        directory: PathBuf::new(),
        replace: false,
        password: None,
    }
}
#[test]
fn archive_import_roundtrip_all_output_formats_and_two_phase_publication() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    for input in ["zip", "tgz"] {
        let source = fixture(
            temp.path(),
            &format!("source.{input}"),
            "é.bin",
            &[0, 255, 1],
        )?;
        for output in ["zip", "tar", "tar.gz", "tgz", "7z"] {
            let original = fixture(
                temp.path(),
                &format!("target-{input}.{output}"),
                "inside/keep",
                b"keep",
            )?;
            let before = fs::read(&original.path)?;
            let source_before = fs::read(&source.path)?;
            let path = temp.path().join(format!("new-{input}.{output}"));
            let mut destination = target(original.clone(), path.clone());
            destination.directory = "inside".into();
            let request = Request::new(
                Incoming::Archive(source.clone(), vec!["é.bin".into()]),
                destination,
            )?;
            let mut result = work::run(Work::ArchiveImportPrepare(Box::new(request)), &[], &c)?;
            assert!(!path.exists());
            assert_eq!(fs::read(&original.path)?, before);
            let next = *result.follow_up.take().unwrap();
            let Work::ArchiveImport(ref plan) = next else {
                panic!("prepared import");
            };
            let snapshot = plan._snapshot.path().to_path_buf();
            work::run(next, &[], &c)?;
            assert!(!snapshot.exists());
            let browser = archive::Browser::load(&path, &c)?;
            let output_dir = temp.path().join(format!("out-{input}-{output}"));
            work::run(
                Work::ArchiveSelected(
                    browser.source.clone(),
                    browser.root_paths(),
                    output_dir.clone(),
                ),
                &[],
                &c,
            )?;
            assert_eq!(fs::read(output_dir.join("inside/é.bin"))?, [0, 255, 1]);
            assert_eq!(fs::read(output_dir.join("inside/keep"))?, b"keep");
            assert_eq!(fs::read(&original.path)?, before);
            assert_eq!(fs::read(&source.path)?, source_before);
        }
    }
    Ok(())
}
#[test]
fn archive_import_refuses_downgrade_and_preserves_failed_targets() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let mut source = fixture(temp.path(), "source.zip", "same", b"new")?;
    let original = fixture(temp.path(), "target.zip", "same", b"old")?;
    let before = fs::read(&original.path)?;
    let build = |source: archive::Source, name: &str, replace| {
        let mut target = target(original.clone(), temp.path().join(name));
        target.replace = replace;
        Request::new(Incoming::Archive(source, vec!["same".into()]), target)?.prepare(&[], &c)
    };
    let plan = build(source.clone(), "conflict.zip", false)?;
    assert!(plan.create(&[], &c).is_err());
    assert!(!temp.path().join("conflict.zip").exists());
    drop(plan);
    let plan = build(source.clone(), "replace.zip", true)?;
    plan.create(&[], &c)?;
    drop(plan);
    assert_eq!(fs::read(&original.path)?, before);
    let plan = build(source.clone(), "tampered.zip", true)?;
    let snapshot = plan._snapshot.path().to_path_buf();
    fs::write(snapshot.join("selection/same"), "bad")?;
    assert!(plan.create(&[], &c).is_err());
    drop(plan);
    assert!(!snapshot.exists());
    assert!(!temp.path().join("tampered.zip").exists());
    let plan = build(source.clone(), "guard.zip", true)?;
    assert!(
        archive_edit::create_edited_checked(
            &plan.target.source,
            &archive_edit::Edit::Import {
                locals: plan.locals.clone(),
                directory: PathBuf::new(),
                replace: true
            },
            &plan.target.destination,
            None,
            &[],
            &c,
            &|| Err(error("late snapshot guard"))
        )
        .is_err()
    );
    assert!(!temp.path().join("guard.zip").exists());
    drop(plan);
    let plan = build(source.clone(), "cancel.zip", true)?;
    let cancelled = Control::default();
    cancelled
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(plan.create(&[], &cancelled).is_err());
    drop(plan);
    let plan = build(source.clone(), "late.zip", true)?;
    fs::write(temp.path().join("late.zip"), "keep")?;
    assert!(plan.create(&[], &c).is_err());
    drop(plan);
    assert_eq!(fs::read(temp.path().join("late.zip"))?, b"keep");
    source.encrypted_snapshot = true;
    assert!(build(source.clone(), "must-not-decrypt.zip", true).is_err());
    let key = tools::ZipPassword::new("new-strong-output-key")?;
    let mut encrypted = target(original.clone(), temp.path().join("encrypted.zip"));
    encrypted.password = Some(key.clone());
    encrypted.replace = true;
    let plan = Request::new(
        Incoming::Archive(source.clone(), vec!["same".into()]),
        encrypted,
    )?
    .prepare(&[], &c)?;
    assert!(!plan.summary().contains(key.text()));
    plan.create(&[], &c)?;
    drop(plan);
    let mut browser = archive::Browser::load(&temp.path().join("encrypted.zip"), &c)?;
    assert!(browser.encrypted());
    browser.source.password = Some(key);
    assert!(
        matches!(archive::preview(&browser.source, browser.entries()[0], &c)?, tools::View::Text(text) if text.contains("new"))
    );
    let plan = build(
        fixture(temp.path(), "cancel-source.zip", "same", b"cancel")?,
        "cancel-report.zip",
        true,
    )?;
    let snapshot = plan._snapshot.path().to_path_buf();
    let output = crate::work::Output {
        text: plan.summary(),
        paths: vec![],
        editor: None,
        follow_up: Some(Box::new(Work::ArchiveImport(Box::new(plan)))),
    };
    let mut app = crate::App::new(temp.path().into(), false);
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Ok(crate::Outcome::Report(output))).unwrap();
    app.pending = Some(rx);
    app.control
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    app.poll(&eframe::egui::Context::default());
    assert!(
        app.report.is_none()
            && !snapshot.exists()
            && !temp.path().join("cancel-report.zip").exists()
    );
    let plan = build(
        fixture(temp.path(), "second.zip", "same", b"again")?,
        "stale.zip",
        true,
    )?;
    fs::write(&original.path, "changed")?;
    assert!(plan.create(&[], &c).is_err());
    assert!(!temp.path().join("stale.zip").exists());
    Ok(())
}
#[test]
fn archive_import_f5_uses_target_browser_and_retains_nested_target() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let source = fixture(temp.path(), "source.zip", "incoming", b"incoming")?;
    for side in [0, 1] {
        let location = temp.path().join(format!("target-{side}"));
        fs::create_dir(&location)?;
        let inner = fixture(&location, "inner.zip", "keep", b"keep")?;
        let outer_path = location.join("outer.zip");
        tools::zip_create(&[inner.path], &outer_path, &[], &c, None)?;
        let outer = archive::Browser::load(&outer_path, &c)?;
        let mut nested = archive::nested(&outer.source, outer.entries()[0], &c)?;
        let nested_path = nested.source.path.clone();
        nested.parent = Some(Box::new(outer));
        let mut browser = archive::Browser::load(&source.path, &c)?;
        browser.select_visible();
        let mut app = crate::App::new(temp.path().into(), false);
        app.archive = Some(browser);
        app.other_archive = Some(nested);
        app.browser_side = side;
        app.active = side;
        let ctx = eframe::egui::Context::default();
        let _ = ctx.run(
            eframe::egui::RawInput {
                events: vec![eframe::egui::Event::Key {
                    key: eframe::egui::Key::F5,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
            panic!("F5 prepare confirmation");
        };
        assert!(summary.contains(&location.display().to_string()));
        let destination = location.join("bewerkt.zip");
        assert!(!destination.exists());
        let mut output = work::run(work, &[], &c)?;
        assert!(!destination.exists());
        let next = *output.follow_up.take().unwrap();
        app.select_browser_side(1 - side);
        app.close_archive(true);
        assert!(nested_path.exists(), "plan retains target archive");
        app.confirm(next);
        let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
            panic!("publish confirmation");
        };
        work::run(work, &[], &c)?;
        assert!(!nested_path.exists());
        let result = archive::Browser::load(&destination, &c)?;
        assert_eq!(result.entries().len(), 2);
        assert!(outer_path.exists());
    }
    Ok(())
}
