use super::*;
use std::{fs, io};

fn app(path: &std::path::Path) -> App {
    let mut app = App::new(path.into(), false);
    for panel in &mut app.panels {
        panel.wait();
        panel.select_step(true);
    }
    app
}

fn finish(app: &mut App, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.pending.is_some() {
        assert!(std::time::Instant::now() < deadline, "{}", app.status);
        std::thread::sleep(Duration::from_millis(5));
        app.poll(ctx);
    }
}

fn key(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    let _ = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        },
        |ctx| app.shortcuts(ctx),
    );
}

#[test]
fn two_archive_panels_open_render_route_and_refuse_hidden_destinations() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let data = temp.path().join("content.txt");
    fs::write(&data, "two panes")?;
    let dirs = [temp.path().join("left"), temp.path().join("right")];
    for dir in &dirs {
        fs::create_dir(dir)?;
        tools::zip_create(
            std::slice::from_ref(&data),
            &dir.join("source.zip"),
            &[],
            &c,
            None,
        )?;
    }
    for first in [0, 1] {
        let mut app = app(&dirs[0]);
        app.panels[1].navigate(dirs[1].clone());
        app.panels[1].wait();
        app.panels[1].select_step(true);
        let ctx = egui::Context::default();
        app.active = first;
        app.request(Action::View, &ctx);
        finish(&mut app, &ctx);
        app.active = 1 - first;
        assert!(app.action_ready(Action::View));
        assert!(app.action_ready(Action::Tools));
        app.typing = true;
        key(&mut app, &ctx, egui::Key::F3);
        assert!(app.pending.is_none());
        app.typing = false;
        key(
            &mut app,
            &ctx,
            if first == 0 {
                egui::Key::F3
            } else {
                egui::Key::Enter
            },
        );
        assert!(app.pending.is_some());
        app.active = first;
        finish(&mut app, &ctx);
        assert!(app.browser_at(0) && app.browser_at(1));
        assert!(!app.browsing());
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        );
        let positions: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "ZIP — archiefbrowser" => {
                    Some(text.pos.x)
                }
                _ => None,
            })
            .collect();
        assert_eq!(positions.len(), 2);
        assert!(positions[0] < 700.0 && positions[1] >= 700.0);
        for side in [0, 1] {
            app.active = side;
            for action in [
                Action::Copy,
                Action::Move,
                Action::Trash,
                Action::Edit,
                Action::Tools,
                Action::NewFile,
            ] {
                app.request(action, &ctx);
                assert!(
                    app.dialog.is_none()
                        && app.editor.is_none()
                        && app.toolbox.is_none()
                        && app.pending.is_none()
                );
            }
            for event in [
                archive::Event::Extract(vec!["content.txt".into()], "hidden".into()),
                archive::Event::Import,
                archive::Event::Edit(archive_edit::Edit::Convert, "hidden.zip".into(), None),
            ] {
                app.route_browser_events(&ctx, side, None, Some((true, Some(event))));
                if let Some(dialog) = app.dialog.take() {
                    assert!(matches!(
                        dialog,
                        Dialog::Execute {
                            work: Work::ArchiveImportPrepare(_),
                            ..
                        }
                    ));
                }
                assert!(app.pending.is_none());
            }
            assert!(!dirs[1 - side].join("hidden").exists());
            assert!(app.select_browser_side(side));
            let entry = app.archive.as_ref().unwrap().entries()[0].clone();
            app.route_browser_events(
                &ctx,
                side,
                None,
                Some((true, Some(archive::Event::Preview(entry)))),
            );
            finish(&mut app, &ctx);
            assert!(app.preview.take().unwrap().text.contains("two panes"));
        }
        app.active = first;
        key(&mut app, &ctx, egui::Key::Escape);
        assert!(!app.browser_at(first));
        assert!(app.browser_at(1 - first));
        assert_eq!(app.panels[first].directory, dirs[first].canonicalize()?);
        app.route_browser_events(
            &ctx,
            1 - first,
            None,
            Some((
                true,
                Some(archive::Event::Extract(
                    vec!["content.txt".into()],
                    "visible".into(),
                )),
            )),
        );
        let Some(Dialog::Execute {
            work: Work::ArchiveSelected(_, _, destination),
            ..
        }) = app.dialog.take()
        else {
            panic!("visible local confirmation");
        };
        assert_eq!(destination, app.panels[first].directory.join("visible"));
        assert!(!destination.exists());
        app.route_browser_events(&ctx, 1 - first, None, Some((false, None)));
        assert!(app.browsing());
        for side in [first, 1 - first] {
            app.active = side;
            app.request_tool(Work::ZipList(dirs[side].join("source.zip")), false, &ctx);
            finish(&mut app, &ctx);
        }
        assert!(app.browser_at(0) && app.browser_at(1));
    }
    Ok(())
}

#[test]
fn two_encrypted_nested_sessions_keep_keys_parents_and_snapshot_lifetimes() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let ctx = egui::Context::default();
    let mut app = app(temp.path());
    let mut snapshots = Vec::new();
    for side in [0, 1] {
        let data = temp.path().join(format!("text-{side}.txt"));
        fs::write(&data, format!("secret side {side}"))?;
        let inner = temp.path().join(format!("inner-{side}.tgz"));
        tar_archive::create(&[data], &inner, &[], &c)?;
        let outer = temp.path().join(format!("outer-{side}.zip"));
        let password = tools::ZipPassword::new(&format!("private-password-side-{side}"))?;
        tools::zip_create(&[inner], &outer, &[], &c, Some(&password))?;
        assert!(app.select_browser_side(side));
        app.active = side;
        app.archive = Some(archive::Browser::load(&outer, &c)?);
        app.archive.as_mut().unwrap().source.password = Some(password);
        let entry = app.archive.as_ref().unwrap().entries()[0].clone();
        app.route_browser_events(
            &ctx,
            side,
            None,
            Some((true, Some(archive::Event::Preview(entry)))),
        );
        finish(&mut app, &ctx);
        let browser = app.archive.as_ref().unwrap();
        assert!(browser.parent.is_some() && browser.source.encrypted_snapshot);
        snapshots.push(browser.source.path.clone());
    }
    for side in [0, 1] {
        assert!(app.select_browser_side(side));
        let browser = app.archive.as_ref().unwrap();
        assert_eq!(
            browser
                .parent
                .as_ref()
                .unwrap()
                .source
                .password
                .as_ref()
                .unwrap()
                .text(),
            format!("private-password-side-{side}")
        );
        let entry = browser.entries()[0].clone();
        app.route_browser_events(
            &ctx,
            side,
            None,
            Some((true, Some(archive::Event::Preview(entry)))),
        );
        finish(&mut app, &ctx);
        assert!(
            app.preview
                .take()
                .unwrap()
                .text
                .contains(&format!("secret side {side}"))
        );
    }
    app.active = 0;
    key(&mut app, &ctx, egui::Key::Escape);
    assert!(!snapshots[0].exists() && snapshots[1].exists());
    assert!(app.archive.as_ref().unwrap().parent.is_none());
    app.route_browser_events(&ctx, 1, None, Some((true, Some(archive::Event::CloseAll))));
    assert!(!snapshots[1].exists());
    assert!(app.browser_at(0) && !app.browser_at(1));
    assert!(app.select_browser_side(0));
    assert!(app.archive.as_ref().unwrap().source.password.is_some());
    Ok(())
}

#[test]
fn second_browser_failure_and_late_cancelled_results_preserve_the_other_slot() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let ctx = egui::Context::default();
    let data = temp.path().join("data");
    fs::write(&data, "content")?;
    let good = temp.path().join("good.zip");
    tools::zip_create(&[data], &good, &[], &c, None)?;
    let mut app = app(temp.path());
    app.archive = Some(archive::Browser::load(&good, &c)?);
    assert!(app.select_browser_side(1));
    app.start(Job::Preview(temp.path().join("absent.zip")), ctx.clone());
    finish(&mut app, &ctx);
    assert!(app.browser_at(0) && !app.browser_at(1));
    assert!(!app.browsing());
    app.archive = Some(archive::Browser::load(&good, &c)?);
    let (tx, rx) = mpsc::channel();
    app.pending = Some(rx);
    app.control = Arc::new(Control::default());
    tx.send(Ok(Outcome::Archive(archive::Browser::load(&good, &c)?)))
        .unwrap();
    assert!(!app.select_browser_side(0));
    app.route_browser_events(&ctx, 0, None, Some((false, None)));
    assert!(app.browser_at(0));
    assert_eq!(app.browser_side, 1);
    app.route_browser_events(&ctx, 1, None, Some((false, None)));
    assert!(app.control.cancelled.load(Ordering::Relaxed));
    app.poll(&ctx);
    assert!(app.browser_at(0) && !app.browser_at(1));
    assert!(app.status.contains("geannuleerd"));
    assert!(app.select_browser_side(0));
    assert_eq!(
        app.archive.as_ref().unwrap().source.path.canonicalize()?,
        good.canonicalize()?
    );
    Ok(())
}
