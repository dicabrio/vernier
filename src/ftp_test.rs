//! Loopback-only FTP integration; no credentials, external server or installed test dependencies.
use crate::{
    operations::Control,
    tools::{self, Protocol, Remote, RemoteAction},
};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

struct TlsFixture(std::process::Child);
impl Drop for TlsFixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn tls_fixture(
    root: &std::path::Path,
    cert: &std::path::Path,
    key: &std::path::Path,
    port_file: &std::path::Path,
) -> io::Result<(TlsFixture, std::num::NonZeroU16)> {
    let mut server = TlsFixture(
        std::process::Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/ftps_fixture.py"
            ))
            .args([root, cert, key, port_file])
            .stdout(std::process::Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(port) = fs::read_to_string(port_file)
            && let Ok(port) = port.parse()
        {
            return Ok((server, port));
        }
        if server.0.try_wait()?.is_some() || Instant::now() > deadline {
            return Err(io::Error::other("FTPS-fixture niet gestart"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ftps_validates_certificate_hostname_and_encrypted_roundtrip() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("server");
    fs::create_dir(&root)?;
    fs::create_dir(root.join("login"))?;
    fs::create_dir(root.join("pub"))?;
    let cert = temp.path().join("cert.pem");
    let key = temp.path().join("key.pem");
    let config = temp.path().join("cert.conf");
    let configuration = "[req]\ndistinguished_name=dn\nx509_extensions=extensions\nprompt=no\n[dn]\nCN=Vernier-test\n[extensions]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,digitalSignature,keyEncipherment,keyCertSign\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n";
    fs::write(&config, configuration)?;
    let c = Control::default();
    let mut openssl = std::process::Command::new("/usr/bin/openssl");
    openssl
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-sha256", "-config",
        ])
        .arg(&config)
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert);
    tools::command(openssl, &[], &c)?;
    let (_server, port) = tls_fixture(&root, &cert, &key, &temp.path().join("port"))?;
    let upload = temp.path().join("upload");
    let bytes = b"TLS binary\0\xff\xfe\r\n";
    fs::write(&upload, bytes)?;
    let mut remote = Remote {
        protocol: Protocol::Ftps,
        server: "127.0.0.1".into(),
        port: Some(port),
        use_netrc: false,
        ca_file: Some(cert.clone()),
        path: "/pub/é + TLS.bin".into(),
        action: RemoteAction::Upload,
        local: upload,
        transfer: Default::default(),
    };
    tools::remote(&remote, &[], &c)?;
    assert_eq!(fs::read(root.join("pub/é + TLS.bin"))?, bytes);
    remote.action = RemoteAction::Download;
    remote.local = temp.path().join("download");
    tools::remote(&remote, &[], &c)?;
    assert_eq!(fs::read(&remote.local)?, bytes);
    remote.action = RemoteAction::List;
    remote.path = "/pub/".into();
    assert!(tools::remote(&remote, &[], &c)?.contains("é + TLS.bin"));
    fs::create_dir(root.join("pub/folder"))?;
    fs::write(root.join("pub/folder/nested.txt"), "nested")?;
    remote.action = RemoteAction::Browse;
    assert!(tools::remote(&remote, &[], &c)?.contains("type=dir;"));
    let mut browser = crate::remote_browser::Browser::load(remote.clone(), &c)?;
    let context = eframe::egui::Context::default();
    let _ = context.run(Default::default(), |ctx| {
        eframe::egui::CentralPanel::default().show(ctx, |ui| {
            assert!(browser.show(ui, true, &mut false).0);
        });
    });
    let mut child = browser.remote.clone();
    child.path.push_str("folder/");
    let child = crate::remote_browser::Browser::load(child, &c)?;
    assert_eq!(child.remote.path, "/pub/folder/");
    let entry = child
        .entries
        .iter()
        .find(|entry| entry.name == "nested.txt")
        .unwrap()
        .clone();
    let crate::tools::View::Text(text) = crate::remote_browser::preview(&child.remote, &entry, &c)?
    else {
        panic!("text expected");
    };
    assert!(text.contains("nested"));
    // The same event/worker routes serve remote+remote and archive+remote panels.
    let zip_path = temp.path().join("two-panels.zip");
    tools::zip_create(
        &[root.join("pub/folder/nested.txt")],
        &zip_path,
        &[],
        &c,
        None,
    )?;
    for mixed in [false, true] {
        let mut app = crate::App::new(temp.path().into(), false);
        for panel in &mut app.panels {
            panel.wait();
        }
        if mixed {
            app.archive = Some(crate::archive::Browser::load(&zip_path, &c)?);
        } else {
            app.remote_browser = Some(crate::remote_browser::Browser::load(remote.clone(), &c)?);
        }
        app.active = 1;
        app.request_tool(crate::Work::Trash(vec![zip_path.clone()]), true, &context);
        assert!(app.dialog.is_none() && zip_path.exists());
        app.request_tool(crate::Work::Remote(child.remote.clone()), false, &context);
        let finish = |app: &mut crate::App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.pending.is_some() {
                assert!(std::time::Instant::now() < deadline, "{}", app.status);
                std::thread::sleep(std::time::Duration::from_millis(5));
                app.poll(&context);
            }
        };
        finish(&mut app);
        assert!(app.browser_at(0) && app.browser_at(1), "{}", app.status);
        assert_eq!(
            app.remote_browser.as_ref().unwrap().remote.path,
            "/pub/folder/"
        );
        for event in [
            crate::remote_browser::Event::Upload("hidden-upload".into()),
            crate::remote_browser::Event::Download("nested.txt".into(), "hidden-download".into()),
            crate::remote_browser::Event::DownloadTree("folder".into(), "hidden-tree".into()),
            crate::remote_browser::Event::DownloadSelection(
                vec![entry.clone()],
                "hidden-selection".into(),
            ),
        ] {
            app.route_browser_events(&context, 1, Some((true, Some(event))), None);
            if let Some(dialog) = app.dialog.take() {
                assert!(
                    matches!(
                        dialog,
                        crate::Dialog::Execute {
                            work: crate::Work::RemoteRelayPrepare(..),
                            ..
                        }
                    ) && !mixed
                        || matches!(
                            dialog,
                            crate::Dialog::Execute {
                                work: crate::Work::ArchiveImportPrepare(_),
                                ..
                            }
                        ) && mixed
                );
            }
            assert!(app.pending.is_none());
        }
        app.route_browser_events(
            &context,
            1,
            Some((
                true,
                Some(crate::remote_browser::Event::Preview(entry.clone())),
            )),
            None,
        );
        finish(&mut app);
        assert!(app.preview.take().unwrap().text.contains("nested"));
        app.route_browser_events(
            &context,
            1,
            Some((
                true,
                Some(crate::remote_browser::Event::Navigate("/pub/".into())),
            )),
            None,
        );
        app.active = 0;
        finish(&mut app);
        assert_eq!(app.browser_side, 1);
        assert_eq!(app.remote_browser.as_ref().unwrap().remote.path, "/pub/");
        if mixed {
            assert_eq!(app.other_archive.as_ref().unwrap().source.path, zip_path);
        } else {
            assert_eq!(
                app.other_remote_browser.as_ref().unwrap().remote.path,
                "/pub/"
            );
        }
        let _ = context.run(Default::default(), |ctx| app.draw(ctx));
        app.route_browser_events(
            &context,
            0,
            if mixed { None } else { Some((false, None)) },
            if mixed { Some((false, None)) } else { None },
        );
        assert!(!app.browser_at(0) && app.browser_at(1));
        app.route_browser_events(
            &context,
            1,
            Some((
                true,
                Some(crate::remote_browser::Event::Download(
                    "é + TLS.bin".into(),
                    "visible-download".into(),
                )),
            )),
            None,
        );
        let Some(crate::Dialog::Execute {
            work: crate::Work::Remote(download),
            ..
        }) = app.dialog.take()
        else {
            panic!("visible local download confirmation");
        };
        assert_eq!(
            download.local,
            app.panels[0].directory.join("visible-download")
        );
        assert!(!download.local.exists());
    }
    // Remote -> archive: target options, separate confirmation, no hidden local destination.
    for side in [0, 1] {
        let location = temp.path().join(format!("remote-archive-{side}"));
        fs::create_dir(&location)?;
        let keep = location.join("keep");
        fs::write(&keep, "keep")?;
        let target_path = location.join("target.zip");
        tools::zip_create(&[keep], &target_path, &[], &c, None)?;
        let original = fs::read(&target_path)?;
        let mut source = crate::remote_browser::Browser::load(child.remote.clone(), &c)?;
        source.select_visible();
        let mut app = crate::App::new(temp.path().into(), false);
        app.remote_browser = Some(source);
        app.other_archive = Some(crate::archive::Browser::load(&target_path, &c)?);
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
        let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
            panic!("remote import preparation");
        };
        assert!(matches!(work, crate::Work::ArchiveImportPrepare(_)));
        let destination = location.join("bewerkt.zip");
        let mut result = crate::work::run(work, &[], &c)?;
        assert!(!destination.exists());
        assert_eq!(fs::read(&target_path)?, original);
        let next = *result.follow_up.take().unwrap();
        let crate::Work::ArchiveImport(ref plan) = next else {
            panic!("archive import plan");
        };
        let snapshot = plan._snapshot.path().to_path_buf();
        app.active = 1 - side;
        app.confirm(next);
        let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
            panic!("separate import confirmation");
        };
        crate::work::run(work, &[], &c)?;
        assert!(!snapshot.exists());
        assert_eq!(fs::read(&target_path)?, original);
        let browser = crate::archive::Browser::load(&destination, &c)?;
        let entry = browser
            .entries()
            .into_iter()
            .find(|entry| entry.path == std::path::Path::new("nested.txt"))
            .unwrap();
        assert!(
            matches!(crate::archive::preview(&browser.source, entry, &c)?, tools::View::Text(text) if text.contains("nested"))
        );
        assert_eq!(fs::read(root.join("pub/folder/nested.txt"))?, b"nested");
    }
    // Real FTPS relay between two distinct server instances/ports. Nothing is uploaded
    // until the separate second confirmation; the source is never removed.
    {
        let relay_source = root.join("pub/relay-source");
        fs::create_dir(&relay_source)?;
        fs::create_dir(relay_source.join("empty"))?;
        fs::create_dir(relay_source.join("folder"))?;
        fs::write(relay_source.join("folder/é.bin"), b"relay\0\xff")?;
        fs::write(relay_source.join("a.txt"), "original relay")?;
        let target_root = temp.path().join("relay-server");
        fs::create_dir(&target_root)?;
        let (_target_server, target_port) =
            tls_fixture(&target_root, &cert, &key, &temp.path().join("relay-port"))?;
        let mut source = remote.clone();
        source.path = "/pub/relay-source/".into();
        let mut target = remote.clone();
        target.port = Some(target_port);
        target.path = "/".into();
        let entries = || {
            crate::remote_browser::Browser::load(source.clone(), &Control::default())
                .map(|browser| browser.entries)
        };
        for side in [0, 1] {
            let base = format!("gui-{side}");
            fs::create_dir(target_root.join(&base))?;
            let mut destination = target.clone();
            destination.path = format!("/{base}/");
            let mut app = crate::App::new(temp.path().into(), false);
            for panel in &mut app.panels {
                panel.wait();
            }
            let mut browser = crate::remote_browser::Browser::load(source.clone(), &c)?;
            browser.select_visible();
            app.remote_browser = Some(browser);
            app.other_remote_browser = Some(crate::remote_browser::Browser::load(destination, &c)?);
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
                panic!("relay preparation confirmation");
            };
            assert!(matches!(&work, crate::Work::RemoteRelayPrepare(..)));
            assert!(
                summary.contains(&port.to_string()) && summary.contains(&target_port.to_string())
            );
            let output_root = target_root.join(&base).join("selectie");
            assert!(!output_root.exists());
            let mut output = crate::work::run(work, &[], &c)?;
            assert!(!output_root.exists());
            let next = *output.follow_up.take().unwrap();
            let crate::Work::RemoteRelayUpload(ref plan) = next else {
                panic!("upload confirmation");
            };
            let snapshot = plan._snapshot.path().to_path_buf();
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&snapshot)?.permissions().mode() & 0o777, 0o700);
            let saved = fs::read(relay_source.join("a.txt"))?;
            // The confirmed upload uses the prepared snapshot, not a new remote read.
            fs::write(relay_source.join("a.txt"), "later source")?;
            app.confirm(next);
            app.active = 1 - side;
            let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
                panic!("upload approval");
            };
            crate::work::run(work, &[], &c)?;
            assert_eq!(fs::read(output_root.join("a.txt"))?, saved);
            assert_eq!(fs::read(output_root.join("folder/é.bin"))?, b"relay\0\xff");
            assert!(output_root.join("empty").is_dir());
            assert_eq!(fs::read(relay_source.join("a.txt"))?, b"later source");
            assert!(!snapshot.exists());
        }
        let destination = |name: &str| {
            let mut remote = target.clone();
            remote.path = format!("/{name}/");
            remote
        };
        let prepare = |name: &str| {
            crate::remote_relay::prepare(
                source.clone(),
                entries()?,
                destination(name),
                &[],
                &Control::default(),
            )
        };
        let plan = prepare("discarded")?;
        let snapshot = plan._snapshot.path().to_path_buf();
        let retained = plan.clone();
        drop(plan);
        assert!(snapshot.exists());
        drop(retained);
        assert!(!snapshot.exists());
        assert!(!target_root.join("discarded").exists());
        let plan = prepare("tampered")?;
        let snapshot = plan._snapshot.path().to_path_buf();
        fs::write(snapshot.join("selection/a.txt"), "tampered snapshot")?;
        assert!(plan.upload(&[], &c).is_err());
        assert!(!target_root.join("tampered").exists());
        drop(plan);
        assert!(!snapshot.exists());
        let stale = entries()?;
        fs::write(relay_source.join("a.txt"), "changed length once more")?;
        assert!(
            crate::remote_relay::prepare(source.clone(), stale, destination("stale"), &[], &c)
                .is_err()
        );
        assert!(!target_root.join("stale").exists());
        let plan = prepare("late-target")?;
        fs::create_dir(target_root.join("late-target"))?;
        fs::write(target_root.join("late-target/keep"), "keep")?;
        assert!(plan.upload(&[], &c).is_err());
        drop(plan);
        assert_eq!(fs::read(target_root.join("late-target/keep"))?, b"keep");
        assert!(prepare("late-target").is_err());
        let plan = prepare("cancelled")?;
        let cancelled = Control::default();
        cancelled
            .cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(plan.upload(&[], &cancelled).is_err());
        let snapshot = plan._snapshot.path().to_path_buf();
        drop(plan);
        assert!(!snapshot.exists() && !target_root.join("cancelled").exists());
        assert!(
            crate::remote_relay::prepare(
                source.clone(),
                entries()?,
                destination("cancel-prepare"),
                &[],
                &cancelled
            )
            .is_err()
        );
        let mut inside = source.clone();
        inside.path.push_str("folder/inside/");
        assert!(crate::remote_relay::prepare(source.clone(), entries()?, inside, &[], &c).is_err());
        // Failed reads must not reach destination mutation.
        for name in ["fail-download.bin", "change-after-read.txt"] {
            fs::write(relay_source.join(name), "before source")?;
            assert!(prepare("bad-read").is_err());
            assert!(!target_root.join("bad-read").exists());
            fs::remove_file(relay_source.join(name))?;
        }
        fs::write(relay_source.join("reject.bin"), "rename failure")?;
        let plan = prepare("partial")?;
        assert!(plan.upload(&[], &c).is_err());
        drop(plan);
        assert_eq!(
            fs::read(target_root.join("partial/a.txt"))?,
            fs::read(relay_source.join("a.txt"))?
        );
        assert!(fs::read_dir(target_root.join("partial"))?.any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")
        }));
        assert!(relay_source.join("reject.bin").exists());
        fs::remove_file(relay_source.join("reject.bin"))?;
        // A completed preparation arriving after cancellation releases its private data.
        let output = crate::work::run(
            crate::Work::RemoteRelayPrepare(
                source.clone(),
                entries()?,
                Box::new(destination("late-cancel")),
            ),
            &[],
            &c,
        )?;
        let Some(crate::Work::RemoteRelayUpload(plan)) = output.follow_up.as_deref() else {
            panic!("prepared plan");
        };
        let snapshot = plan._snapshot.path().to_path_buf();
        let mut app = crate::App::new(temp.path().into(), false);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(crate::Outcome::Report(output))).unwrap();
        app.pending = Some(rx);
        app.control
            .cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        app.poll(&context);
        assert!(
            app.report.is_none() && !snapshot.exists() && !target_root.join("late-cancel").exists()
        );
    }
    // Archive -> external uses the existing selection extractor and the same
    // retained-snapshot upload plan, including decrypted nested archives.
    {
        let input = temp.path().join("archive-relay-input");
        fs::create_dir(&input)?;
        let payload = input.join("payload");
        fs::create_dir(&payload)?;
        fs::create_dir(payload.join("empty"))?;
        fs::write(payload.join("é.bin"), [0, 255, 1, 10])?;
        fs::write(payload.join("text.txt"), "archive relay")?;
        let password = crate::tools::ZipPassword::new("archive-relay-private-key")?;
        let mut sources = Vec::new();
        for extension in ["zip", "tar", "tgz", "7z", "aes.zip"] {
            let path = temp.path().join(format!("archive-relay.{extension}"));
            match extension {
                "tar" | "tgz" => {
                    crate::tar_archive::create(std::slice::from_ref(&payload), &path, &[], &c)?;
                }
                "7z" => {
                    let output = std::process::Command::new("/usr/bin/tar")
                        .args(["--format", "7zip", "-cf"])
                        .arg(&path)
                        .arg("-C")
                        .arg(&input)
                        .arg("payload")
                        .output()?;
                    assert!(
                        output.status.success(),
                        "{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
                _ => {
                    tools::zip_create(
                        std::slice::from_ref(&payload),
                        &path,
                        &[],
                        &c,
                        (extension == "aes.zip").then_some(&password),
                    )?;
                }
            }
            sources.push((path, extension == "aes.zip", false));
        }
        let nested = temp.path().join("archive-relay-nested.zip");
        tools::zip_create(
            &[temp.path().join("archive-relay.tgz")],
            &nested,
            &[],
            &c,
            Some(&password),
        )?;
        sources.push((nested, true, true));
        for (index, (path, encrypted, nested)) in sources.iter().enumerate() {
            let original = fs::read(path)?;
            for side in [0, 1] {
                let mut browser = crate::archive::Browser::load(path, &c)?;
                if *encrypted {
                    browser.source.password = Some(password.clone());
                }
                if *nested {
                    let entry = browser.entries()[0].clone();
                    let mut child = crate::archive::nested(&browser.source, &entry, &c)?;
                    child.parent = Some(Box::new(browser));
                    browser = child;
                    assert!(browser.source.encrypted_snapshot);
                }
                browser.select_visible();
                let private_child = nested.then(|| browser.source.path.clone());
                let parent = format!("archive-relay-{index}-{side}");
                fs::create_dir(root.join("pub").join(&parent))?;
                let mut destination = remote.clone();
                destination.path = format!("/pub/{parent}/");
                let mut app = crate::App::new(temp.path().into(), false);
                for panel in &mut app.panels {
                    panel.wait();
                }
                app.archive = Some(browser);
                app.other_remote_browser =
                    Some(crate::remote_browser::Browser::load(destination, &c)?);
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
                    panic!("archive relay preparation confirmation");
                };
                let crate::Work::ArchiveRelayPrepare(_, _, target) = &work else {
                    panic!("archive relay work");
                };
                let target_path = root.join(target.path.trim_start_matches('/'));
                assert!(
                    summary.contains("NIET opnieuw versleuteld")
                        && !summary.contains(password.text())
                );
                assert!(!target_path.exists());
                let mut output = crate::work::run(work, &[], &c)?;
                assert!(!target_path.exists());
                assert_eq!(fs::read(path)?, original);
                let upload = *output.follow_up.take().unwrap();
                let crate::Work::RemoteRelayUpload(ref plan) = upload else {
                    panic!("archive upload plan");
                };
                let snapshot = plan._snapshot.path().to_path_buf();
                assert!(snapshot.exists());
                app.close_archive(true);
                if let Some(private_child) = private_child {
                    assert!(!private_child.exists());
                }
                app.active = 1 - side;
                app.confirm(upload);
                let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
                    panic!("separate upload approval");
                };
                crate::work::run(work, &[], &c)?;
                assert_eq!(
                    fs::read(target_path.join("payload/é.bin"))?,
                    [0, 255, 1, 10]
                );
                assert_eq!(
                    fs::read(target_path.join("payload/text.txt"))?,
                    b"archive relay"
                );
                assert!(target_path.join("payload/empty").is_dir());
                assert!(!snapshot.exists());
                assert_eq!(fs::read(path)?, original);
            }
        }
        let mut encrypted = crate::archive::Browser::load(&sources[4].0, &c)?;
        let target = crate::remote_relay::destination(&remote, "archive-relay-wrong-key")?;
        assert!(
            crate::remote_relay::prepare_archive(
                encrypted.source.clone(),
                encrypted.root_paths(),
                target.clone(),
                &[],
                &c
            )
            .is_err()
        );
        encrypted.source.password =
            Some(crate::tools::ZipPassword::new("wrong-archive-relay-key")?);
        assert!(
            crate::remote_relay::prepare_archive(
                encrypted.source.clone(),
                encrypted.root_paths(),
                target,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!root.join("pub/archive-relay-wrong-key").exists());
        let plain = crate::archive::Browser::load(&sources[0].0, &c)?;
        let target = crate::remote_relay::destination(&remote, "archive-relay-stale")?;
        fs::write(&sources[0].0, "changed source")?;
        assert!(
            crate::remote_relay::prepare_archive(
                plain.source.clone(),
                plain.root_paths(),
                target,
                &[],
                &c
            )
            .is_err()
        );
        assert!(!root.join("pub/archive-relay-stale").exists());
    }
    let mut app = crate::App::new(temp.path().into(), false);
    app.start(
        crate::Job::RemotePreview(child.remote.clone(), entry.clone()),
        context.clone(),
    );
    let outcome = app
        .pending
        .take()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .map_err(io::Error::other)?;
    let crate::Outcome::Preview(preview) = outcome else {
        panic!("remote preview job expected");
    };
    assert_eq!(
        preview.path,
        std::path::PathBuf::from(format!("{}:/pub/folder/nested.txt", child.remote.server))
    );
    assert!(preview.text.contains("nested"));
    let destination = temp.path().join("pane-destination");
    fs::create_dir(&destination)?;
    app.panels[1].navigate(destination.clone());
    app.panels[1].wait();
    app.remote_browser = Some(crate::remote_browser::Browser::load(
        child.remote.clone(),
        &c,
    )?);
    app.browser_side = 0;
    app.active = 1;
    let _ = context.run(
        eframe::egui::RawInput {
            screen_rect: Some(eframe::egui::Rect::from_min_size(
                eframe::egui::Pos2::ZERO,
                eframe::egui::vec2(1200.0, 750.0),
            )),
            ..Default::default()
        },
        |ctx| app.draw(ctx),
    );
    app.show_tools(
        &context,
        Some((
            true,
            Some(crate::remote_browser::Event::Download(
                "nested.txt".into(),
                "from-pane.txt".into(),
            )),
        )),
        None,
    );
    let Some(crate::Dialog::Execute {
        work: crate::work::Work::Remote(planned),
        ..
    }) = app.dialog.take()
    else {
        panic!("download confirmation expected");
    };
    assert_eq!(
        planned.local,
        destination.canonicalize()?.join("from-pane.txt")
    );
    assert!(!planned.local.exists());
    assert!(app.remote_browser.is_some());
    app.show_tools(&context, Some((false, None)), None);
    assert!(app.remote_browser.is_none());
    assert!(app.browsing());
    assert_eq!(
        fs::read_to_string(root.join("pub/folder/nested.txt"))?,
        "nested"
    );
    fs::write(root.join("pub/folder/nested.txt"), "edited")?;
    assert!(crate::remote_browser::preview(&child.remote, &entry, &c).is_err());
    fs::write(root.join("pub/folder/nested.txt"), "nested")?;
    let cancel = Control::default();
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(crate::remote_browser::preview(&child.remote, &entry, &cancel).is_err());
    let mut unknown = entry.clone();
    unknown.size = None;
    assert!(crate::remote_browser::preview(&child.remote, &unknown, &c).is_err());
    unknown.size = Some(32 * 1024 * 1024 + 1);
    assert!(crate::remote_browser::preview(&child.remote, &unknown, &c).is_err());
    unknown.size = Some(0);
    unknown.directory = None;
    assert!(crate::remote_browser::preview(&child.remote, &unknown, &c).is_err());
    let png = root.join("pub/folder/image.png");
    image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
        .save(&png)
        .map_err(io::Error::other)?;
    fs::write(root.join("pub/folder/binary.bin"), [0, 255, 1, 254])?;
    for name in [
        "image.png",
        "binary.bin",
        "fail-download.bin",
        "bad-size.bin",
        "change-after-read.txt",
    ] {
        let path = root.join("pub/folder").join(name);
        if name.ends_with("txt") {
            fs::write(&path, "before")?;
        } else if name != "image.png" && name != "binary.bin" {
            fs::write(&path, "fixture data")?;
        }
        let current = crate::remote_browser::Browser::load(child.remote.clone(), &c)?;
        let entry = current
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap();
        let result = crate::remote_browser::preview(&child.remote, entry, &c);
        match name {
            "image.png" => {
                let tools::View::Image { size, rgba } = result? else {
                    panic!("image expected");
                };
                assert_eq!(size, [2, 1]);
                assert_eq!(rgba, [1, 2, 3, 255, 1, 2, 3, 255]);
            }
            "binary.bin" => {
                let tools::View::Text(text) = result? else {
                    panic!("hex expected");
                };
                assert!(text.contains("Hexviewer"));
            }
            _ => assert!(
                result.is_err(),
                "Failed/changed download must not open a viewer"
            ),
        }
        fs::remove_file(path)?;
    }
    let mut download = child.remote;
    download.path.push_str("nested.txt");
    download.action = RemoteAction::Download;
    download.local = temp.path().join("nested.txt");
    tools::remote(&download, &[], &c)?;
    assert_eq!(fs::read_to_string(&download.local)?, "nested");
    assert!(tools::remote(&download, &[], &c).is_err());
    let ui_parent = temp.path().join("ui-upload-source");
    fs::create_dir_all(ui_parent.join("folder"))?;
    fs::write(ui_parent.join("folder/file"), "ui fixture")?;
    app.panels[1].navigate(ui_parent);
    app.panels[1].wait();
    app.panels[1].select_step(true);
    app.remote_browser = Some(crate::remote_browser::Browser::load(remote.clone(), &c)?);
    app.browser_side = 0;
    app.active = 0;
    app.show_tools(
        &context,
        Some((
            true,
            Some(crate::remote_browser::Event::Upload("ui-upload".into())),
        )),
        None,
    );
    let result = app
        .pending
        .take()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .map_err(io::Error::other)?;
    let crate::Outcome::Report(plan) = result else {
        panic!("upload plan expected");
    };
    assert!(plan.follow_up.is_some());
    assert!(plan.text.contains("/pub/ui-upload/"));
    assert!(!root.join("pub/ui-upload").exists());
    assert!(app.dialog.is_none());
    let local_files = temp.path().join("f5-local");
    fs::create_dir(&local_files)?;
    fs::write(local_files.join("f5-upload.txt"), "F5 fixture")?;
    app.panels[1].navigate(local_files);
    app.panels[1].wait();
    app.panels[1].select_step(true);
    app.active = 1;
    app.request(crate::Action::Copy, &context);
    let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
        panic!("file upload must require confirmation");
    };
    assert!(summary.contains("kan extern vervangen"));
    assert!(!root.join("pub/f5-upload.txt").exists());
    crate::work::run(work, &[], &c)?;
    assert_eq!(
        fs::read_to_string(root.join("pub/f5-upload.txt"))?,
        "F5 fixture"
    );
    assert_eq!(
        fs::read_to_string(app.panels[1].directory.join("f5-upload.txt"))?,
        "F5 fixture"
    );
    app.show_tools(&context, Some((false, None)), None);
    // Recursive upload only starts after confirming a read-only bounded plan.
    let upload_source = temp.path().join("upload-source");
    fs::create_dir_all(upload_source.join("nested/empty"))?;
    fs::write(upload_source.join("nested/é +.txt"), b"tree payload")?;
    fs::write(upload_source.join("zero"), [])?;
    let mut up = remote.clone();
    up.path = "/pub/upload new/".into();
    up.local = upload_source.clone();
    up.action = RemoteAction::Browse;
    let output = crate::work::run(crate::work::Work::RemoteUploadPlan(up.clone()), &[], &c)?;
    assert!(output.text.contains("gedeeltelijk"));
    assert!(!root.join("pub/upload new").exists());
    crate::work::run(*output.follow_up.unwrap(), &[], &c)?;
    assert_eq!(
        fs::read(root.join("pub/upload new/nested/é +.txt"))?,
        b"tree payload"
    );
    assert!(root.join("pub/upload new/nested/empty").is_dir());
    assert_eq!(fs::metadata(root.join("pub/upload new/zero"))?.len(), 0);
    assert!(crate::remote_upload::plan(up.clone(), &c).is_err());
    up.path = "/pub/stale-upload/".into();
    let plan = crate::remote_upload::plan(up.clone(), &c)?;
    fs::write(upload_source.join("zero"), "changed")?;
    assert!(crate::remote_upload::upload(&plan, &[], &c).is_err());
    assert!(!root.join("pub/stale-upload").exists());
    fs::write(upload_source.join("zero"), [])?;
    up.path = "/pub/cancel-upload/".into();
    let plan = crate::remote_upload::plan(up.clone(), &c)?;
    let cancel = Control::default();
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(crate::remote_upload::upload(&plan, &[], &cancel).is_err());
    assert!(!root.join("pub/cancel-upload").exists());
    up.path = "/pub/late-upload/".into();
    let plan = crate::remote_upload::plan(up.clone(), &c)?;
    fs::create_dir(root.join("pub/late-upload"))?;
    fs::write(root.join("pub/late-upload/keep"), "keep")?;
    assert!(crate::remote_upload::upload(&plan, &[], &c).is_err());
    assert_eq!(
        fs::read_to_string(root.join("pub/late-upload/keep"))?,
        "keep"
    );
    up.path = "/pub/race-created/".into();
    let plan = crate::remote_upload::plan(up.clone(), &c)?;
    assert!(crate::remote_upload::upload(&plan, &[], &c).is_err());
    assert_eq!(
        fs::read_to_string(root.join("pub/race-created/keep"))?,
        "keep"
    );
    assert_eq!(fs::read_dir(root.join("pub/race-created"))?.count(), 1);
    let failing = temp.path().join("failing-upload");
    fs::create_dir(&failing)?;
    fs::write(failing.join("first.txt"), "first")?;
    fs::write(failing.join("reject.bin"), "second")?;
    up.local = failing.clone();
    up.path = "/pub/partial-upload/".into();
    let plan = crate::remote_upload::plan(up.clone(), &c)?;
    let failure = crate::remote_upload::upload(&plan, &[], &c)
        .unwrap_err()
        .to_string();
    assert!(failure.contains("onvolledig"));
    assert!(failure.contains("/pub/partial-upload/"));
    assert_eq!(
        fs::read_to_string(root.join("pub/partial-upload/first.txt"))?,
        "first"
    );
    assert!(!root.join("pub/partial-upload/reject.bin").exists());
    assert!(
        fs::read_dir(root.join("pub/partial-upload"))?.any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );
    assert_eq!(fs::read_to_string(failing.join("reject.bin"))?, "second");
    let metadata_source = temp.path().join("metadata-upload");
    fs::create_dir(&metadata_source)?;
    fs::write(metadata_source.join("bad-size.bin"), "full payload")?;
    up.local = metadata_source;
    up.path = "/pub/metadata-upload/".into();
    let plan = crate::remote_upload::plan(up, &c)?;
    let error = crate::remote_upload::upload(&plan, &[], &c)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Serverinhoud wijkt af"));
    assert_eq!(
        fs::read_to_string(root.join("pub/metadata-upload/bad-size.bin"))?,
        "full payload"
    );
    // Multiple upload sources share one new remote container and the existing verified snapshot path.
    let upload_dir = temp.path().join("multi-upload-local");
    fs::create_dir_all(upload_dir.join("tree/empty"))?;
    fs::write(upload_dir.join("tree/é.txt"), "tree selection")?;
    fs::write(upload_dir.join("extra.bin"), [0, 255, 5])?;
    let sources = vec![upload_dir.join("tree"), upload_dir.join("extra.bin")];
    let mut batch = remote.clone();
    batch.path = "/pub/multi-upload/".into();
    batch.action = RemoteAction::Browse;
    let output = crate::work::run(
        crate::work::Work::RemoteUploadSelectionPlan(batch.clone(), sources.clone()),
        &[],
        &c,
    )?;
    assert!(output.text.contains("2 geselecteerde bronnen"));
    assert!(!root.join("pub/multi-upload").exists());
    crate::work::run(*output.follow_up.unwrap(), &[], &c)?;
    assert_eq!(
        fs::read(root.join("pub/multi-upload/tree/é.txt"))?,
        b"tree selection"
    );
    assert!(root.join("pub/multi-upload/tree/empty").is_dir());
    assert_eq!(
        fs::read(root.join("pub/multi-upload/extra.bin"))?,
        [0, 255, 5]
    );
    assert!(crate::remote_upload::plan_selection(batch.clone(), sources.clone(), &c).is_err());
    batch.path = "/pub/multi-upload-stale/".into();
    let plan = crate::remote_upload::plan_selection(batch.clone(), sources.clone(), &c)?;
    fs::write(upload_dir.join("extra.bin"), [1, 254, 4])?;
    assert!(crate::remote_upload::upload(&plan, &[], &c).is_err());
    assert!(!root.join("pub/multi-upload-stale").exists());
    batch.path = "/pub/multi-upload-cancel/".into();
    let plan = crate::remote_upload::plan_selection(batch.clone(), sources.clone(), &c)?;
    let cancel = Control::default();
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(crate::remote_upload::upload(&plan, &[], &cancel).is_err());
    assert!(!root.join("pub/multi-upload-cancel").exists());
    batch.path = "/pub/multi-upload-race/".into();
    let plan = crate::remote_upload::plan_selection(batch.clone(), sources.clone(), &c)?;
    fs::create_dir(root.join("pub/multi-upload-race"))?;
    fs::write(root.join("pub/multi-upload-race/keep"), "keep")?;
    assert!(crate::remote_upload::upload(&plan, &[], &c).is_err());
    assert_eq!(fs::read(root.join("pub/multi-upload-race/keep"))?, b"keep");
    let rejected = upload_dir.join("reject.bin");
    fs::write(&rejected, "retained local")?;
    batch.path = "/pub/multi-upload-partial/".into();
    let plan = crate::remote_upload::plan_selection(
        batch.clone(),
        vec![upload_dir.join("extra.bin"), rejected.clone()],
        &c,
    )?;
    let failure = crate::remote_upload::upload(&plan, &[], &c)
        .unwrap_err()
        .to_string();
    assert!(failure.contains("onvolledig"));
    assert!(root.join("pub/multi-upload-partial/extra.bin").exists());
    assert!(
        fs::read_dir(root.join("pub/multi-upload-partial"))?.any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );
    assert_eq!(fs::read(&rejected)?, b"retained local");
    fs::remove_file(rejected)?;
    for side in [0, 1] {
        let server_parent = root.join(format!("pub/multi-upload-gui-{side}"));
        fs::create_dir(&server_parent)?;
        let mut browsing = remote.clone();
        browsing.path = format!("/pub/multi-upload-gui-{side}/");
        browsing.action = RemoteAction::Browse;
        let mut app = crate::App::new(upload_dir.clone(), false);
        for panel in &mut app.panels {
            panel.wait();
            panel.select_all();
        }
        app.remote_browser = Some(crate::remote_browser::Browser::load(browsing, &c)?);
        app.browser_side = side;
        app.active = 1 - side;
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
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.pending.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
            app.poll(&ctx);
        }
        assert!(!server_parent.join("selectie").exists());
        assert!(app.dialog.is_none());
        let report = app.report.take().expect("multi upload plan");
        app.confirm(*report.follow_up.expect("separate upload confirmation"));
        let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
            panic!("upload confirmation");
        };
        assert!(summary.contains("2 geselecteerde bronnen"));
        assert!(summary.contains("gedeeltelijk"));
        assert!(!server_parent.join("selectie").exists());
        crate::work::run(work, &[], &c)?;
        assert_eq!(
            fs::read(server_parent.join("selectie/tree/é.txt"))?,
            b"tree selection"
        );
        assert_eq!(
            fs::read(server_parent.join("selectie/extra.bin"))?,
            [1, 254, 4]
        );
    }
    assert_eq!(fs::read(upload_dir.join("tree/é.txt"))?, b"tree selection");
    // Multiple selected siblings share one staged publication; unselected root items are not downloaded.
    let multi_root = root.join("pub/multi");
    fs::create_dir_all(multi_root.join("folder/empty"))?;
    fs::write(multi_root.join("folder/é.txt"), "selected tree")?;
    fs::write(multi_root.join("payload.bin"), [0, 255, 7])?;
    fs::write(multi_root.join("skip.txt"), "not selected")?;
    std::os::unix::fs::symlink("skip.txt", multi_root.join("ignored-link"))?;
    let mut multi = remote.clone();
    multi.path = "/pub/multi/".into();
    multi.action = RemoteAction::Browse;
    multi.local = temp.path().join("multi-copy");
    let listing = crate::remote_browser::Browser::load(multi.clone(), &c)?;
    let selected: Vec<_> = listing
        .entries
        .iter()
        .filter(|e| e.name == "folder" || e.name == "payload.bin")
        .cloned()
        .collect();
    assert_eq!(selected.len(), 2);
    let planned = crate::work::run(
        crate::work::Work::RemoteSelectionPlan(multi.clone(), selected.clone()),
        &[],
        &c,
    )?;
    assert!(planned.text.contains("ALLEEN 2"));
    assert!(!multi.local.exists());
    fs::write(multi_root.join("skip.txt"), "unrelated change is allowed")?;
    crate::work::run(*planned.follow_up.unwrap(), &[], &c)?;
    assert!(multi.local.join("folder/empty").is_dir());
    assert_eq!(
        fs::read(multi.local.join("folder/é.txt"))?,
        b"selected tree"
    );
    assert_eq!(fs::read(multi.local.join("payload.bin"))?, [0, 255, 7]);
    assert!(!multi.local.join("skip.txt").exists());
    assert!(!multi.local.join("ignored-link").exists());
    assert!(crate::remote_tree::plan_selection(multi.clone(), selected.clone(), &[], &c).is_err());
    multi.local = temp.path().join("multi-failure");
    assert!(crate::remote_tree::plan_selection(multi.clone(), vec![], &[], &c).is_err());
    assert!(
        crate::remote_tree::plan_selection(
            multi.clone(),
            vec![selected[0].clone(), selected[0].clone()],
            &[],
            &c
        )
        .is_err()
    );
    assert!(
        crate::remote_tree::plan_selection(
            multi.clone(),
            selected.clone(),
            &[temp.path().canonicalize()?],
            &c
        )
        .is_err()
    );
    let plan = crate::remote_tree::plan_selection(multi.clone(), selected.clone(), &[], &c)?;
    let cancel = Control::default();
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(crate::remote_tree::download(&plan, &[], &cancel).is_err());
    assert!(!multi.local.exists());
    fs::write(multi_root.join("payload.bin"), "changed")?;
    assert!(crate::remote_tree::download(&plan, &[], &c).is_err());
    assert!(crate::remote_tree::plan_selection(multi.clone(), selected, &[], &c).is_err());
    assert!(!multi.local.exists());
    fs::write(multi_root.join("fail-download.bin"), "fixture failure")?;
    let listing = crate::remote_browser::Browser::load(multi.clone(), &c)?;
    let selected: Vec<_> = listing
        .entries
        .iter()
        .filter(|e| e.name == "folder" || e.name == "fail-download.bin")
        .cloned()
        .collect();
    let plan = crate::remote_tree::plan_selection(multi.clone(), selected, &[], &c)?;
    let count = fs::read_dir(temp.path())?.count();
    assert!(crate::remote_tree::download(&plan, &[], &c).is_err());
    assert!(!multi.local.exists());
    assert_eq!(fs::read_dir(temp.path())?.count(), count);
    fs::remove_file(multi_root.join("fail-download.bin"))?;
    for name in ["bad-size.bin", "change-after-read.txt"] {
        fs::write(multi_root.join(name), "before")?;
        let listing = crate::remote_browser::Browser::load(multi.clone(), &c)?;
        let selected = listing
            .entries
            .iter()
            .filter(|e| e.name == "folder" || e.name == name)
            .cloned()
            .collect();
        let plan = crate::remote_tree::plan_selection(multi.clone(), selected, &[], &c)?;
        assert!(crate::remote_tree::download(&plan, &[], &c).is_err());
        assert!(!multi.local.exists());
        assert_eq!(fs::read_dir(temp.path())?.count(), count);
        fs::remove_file(multi_root.join(name))?;
    }
    let listing = crate::remote_browser::Browser::load(multi.clone(), &c)?;
    let link = listing
        .entries
        .iter()
        .find(|e| e.name == "ignored-link")
        .unwrap()
        .clone();
    assert!(crate::remote_tree::plan_selection(multi.clone(), vec![link], &[], &c).is_err());
    // Actual F5 starts only the read-only plan, on either side; follow-up still requires confirmation.
    for side in [0, 1] {
        let local = temp.path().join(format!("multi-gui-{side}"));
        fs::create_dir(&local)?;
        let mut app = crate::App::new(local.clone(), false);
        for panel in &mut app.panels {
            panel.wait();
        }
        let mut browser = crate::remote_browser::Browser::load(multi.clone(), &c)?;
        browser.select_visible();
        app.remote_browser = Some(browser);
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
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.pending.is_some() {
            assert!(Instant::now() < deadline, "selection planning timed out");
            std::thread::sleep(Duration::from_millis(10));
            app.poll(&ctx);
        }
        assert!(!local.join("selectie").exists());
        assert!(app.dialog.is_none());
        let report = app.report.take().expect("read-only selection plan");
        let follow_up = *report.follow_up.expect("explicit apply");
        app.confirm(follow_up);
        let Some(crate::Dialog::Execute { work, summary }) = app.dialog.take() else {
            panic!("confirmation required");
        };
        assert!(summary.contains("ALLEEN 3"));
        assert!(!local.join("selectie").exists());
        crate::work::run(work, &[], &c)?;
        assert_eq!(
            fs::read(local.join("selectie/folder/é.txt"))?,
            b"selected tree"
        );
        assert!(!local.join("selectie/ignored-link").exists());
    }
    // A plan reads only; the whole tree is published after confirmed execution.
    fs::create_dir(root.join("pub/folder/empty"))?;
    fs::write(root.join("pub/folder/zero.txt"), "")?;
    let mut tree = remote.clone();
    tree.path = "/pub/folder/".into();
    tree.local = temp.path().join("tree-copy");
    let output = crate::work::run(crate::work::Work::RemoteTreePlan(tree.clone()), &[], &c)?;
    assert!(!tree.local.exists());
    assert!(output.text.contains("NIEUWE"));
    crate::work::run(*output.follow_up.unwrap(), &[], &c)?;
    assert_eq!(fs::read_to_string(tree.local.join("nested.txt"))?, "nested");
    assert!(tree.local.join("empty").is_dir());
    assert_eq!(fs::metadata(tree.local.join("zero.txt"))?.len(), 0);
    assert!(crate::remote_tree::plan(tree.clone(), &[], &c).is_err());
    tree.local = temp.path().join("stale-tree");
    let plan = crate::remote_tree::plan(tree.clone(), &[], &c)?;
    fs::write(root.join("pub/folder/nested.txt"), "change")?; // same size, different modify stamp
    assert!(crate::remote_tree::download(&plan, &[], &c).is_err());
    assert!(!tree.local.exists());
    assert!(crate::remote_tree::plan(tree.clone(), &[temp.path().canonicalize()?], &c).is_err());
    let cancel = Control::default();
    let plan = crate::remote_tree::plan(tree.clone(), &[], &c)?;
    cancel
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(crate::remote_tree::download(&plan, &[], &cancel).is_err());
    assert!(!tree.local.exists());
    for name in ["fail-download.bin", "bad-size.bin"] {
        fs::write(root.join("pub/folder").join(name), "remote data")?;
        let plan = crate::remote_tree::plan(tree.clone(), &[], &c)?;
        let count = fs::read_dir(temp.path())?.count();
        assert!(crate::remote_tree::download(&plan, &[], &c).is_err());
        assert!(!tree.local.exists());
        assert_eq!(
            fs::read_dir(temp.path())?.count(),
            count,
            "Staging cleaned after failure"
        );
        fs::remove_file(root.join("pub/folder").join(name))?;
    }
    std::os::unix::fs::symlink("nested.txt", root.join("pub/folder/link"))?;
    assert!(crate::remote_tree::plan(tree.clone(), &[], &c).is_err());
    fs::remove_file(root.join("pub/folder/link"))?;
    for name in ["unknown-size.bin", "oversize.bin"] {
        let path = root.join("pub/folder").join(name);
        fs::write(&path, "x")?;
        assert!(crate::remote_tree::plan(tree.clone(), &[], &c).is_err());
        assert!(!tree.local.exists());
        fs::remove_file(path)?;
    }
    for i in 0..9 {
        fs::write(root.join("pub/folder").join(format!("budget-{i}")), "x")?;
    }
    assert!(crate::remote_tree::plan(tree.clone(), &[], &c).is_err());
    assert!(!tree.local.exists());
    for i in 0..9 {
        fs::remove_file(root.join("pub/folder").join(format!("budget-{i}")))?;
    }
    for (name, payload) in [
        ("aborted.bin", b"VERNIER_FAIL_UPLOAD partial".as_slice()),
        ("reject.bin", b"fully uploaded but not published".as_slice()),
    ] {
        let target = root.join("pub").join(name);
        fs::write(&target, "previous remote data")?;
        let source = temp.path().join(name);
        fs::write(&source, payload)?;
        let mut failed = remote.clone();
        failed.action = RemoteAction::Upload;
        failed.path = format!("/pub/{name}");
        failed.local = source.clone();
        let message = tools::remote(&failed, &[], &c).unwrap_err().to_string();
        assert!(message.contains("Upload niet bevestigd"));
        assert!(message.contains(".part"));
        assert_eq!(fs::read_to_string(&target)?, "previous remote data");
        assert_eq!(fs::read(source)?, payload);
    }
    assert_eq!(
        fs::read_dir(root.join("pub"))?
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .count(),
        2
    );
    remote.ca_file = None;
    assert!(tools::remote(&remote, &[], &c).is_err());
    remote.ca_file = Some(cert.clone());
    assert!(tools::remote(&remote, &[], &c).is_ok());
    let wrong = temp.path().join("wrong.pem");
    fs::write(
        &config,
        configuration.replace("IP:127.0.0.1", "DNS:wrong.invalid"),
    )?;
    let mut openssl = std::process::Command::new("/usr/bin/openssl");
    openssl
        .args(["req", "-x509", "-new", "-key"])
        .arg(&key)
        .args(["-days", "1", "-sha256", "-config"])
        .arg(&config)
        .arg("-out")
        .arg(&wrong);
    tools::command(openssl, &[], &c)?;
    let (_wrong_server, port) = tls_fixture(&root, &wrong, &key, &temp.path().join("wrong-port"))?;
    remote.port = Some(port);
    remote.ca_file = Some(wrong);
    assert!(tools::remote(&remote, &[], &c).is_err()); // CA trusted, but IP not covered by certificate.
    Ok(())
}

fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                stream.set_write_timeout(Some(Duration::from_secs(5)))?;
                return Ok(stream);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => return Err(e),
        }
    }
}

#[test]
fn ftp_upload_download_list_failed_download_and_tls_refusal() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("upload.bin");
    let bytes = b"FTP binary roundtrip\0\xff\r\n";
    fs::write(&source, bytes)?;
    let changing_source = source.clone();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let server = std::thread::spawn(move || -> io::Result<Vec<u8>> {
        let mut stored = b"previous target".to_vec();
        let mut staged: Option<(String, Vec<u8>)> = None;
        for _ in 0..5 {
            let mut stream = accept(&listener)?;
            stream.write_all(b"220 Vernier loopback fixture\r\n")?;
            let mut input = BufReader::new(stream.try_clone()?);
            let mut passive = None;
            let mut absolute_root = false;
            loop {
                let mut line = String::new();
                match input.read_line(&mut line) {
                    Ok(0) => break,
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => break,
                    result => {
                        result?;
                    }
                }
                let (verb, argument) = line
                    .trim_end()
                    .split_once(' ')
                    .unwrap_or((line.trim_end(), ""));
                match verb {
                    "USER" => {
                        if stored == b"previous target" {
                            fs::write(&changing_source, vec![b'!'; bytes.len()])?;
                        }
                        stream.write_all(b"331 Anonymous password\r\n")?;
                    }
                    "PASS" => stream.write_all(b"230 Logged in\r\n")?,
                    "PWD" => stream.write_all(b"257 \"/login\"\r\n")?,
                    "CWD" => {
                        assert_eq!(
                            argument, "/",
                            "Absolute remote paths must start at FTP root, not the login directory"
                        );
                        absolute_root = true;
                        stream.write_all(b"250 Directory changed\r\n")?;
                    }
                    "RNFR" => {
                        assert_eq!(argument.trim_start_matches('/'), staged.as_ref().unwrap().0);
                        assert_eq!(stored, b"previous target");
                        stream.write_all(b"350 Rename accepted\r\n")?;
                    }
                    "RNTO" => {
                        assert_eq!(argument, "/data space#.bin");
                        stored = staged.take().unwrap().1;
                        stream.write_all(b"250 Renamed\r\n")?;
                    }
                    "TYPE" => stream.write_all(b"200 Type set\r\n")?,
                    "AUTH" => stream.write_all(b"502 TLS unavailable in test fixture\r\n")?,
                    "EPSV" => {
                        let data = TcpListener::bind("127.0.0.1:0")?;
                        write!(
                            stream,
                            "229 Entering Extended Passive Mode (|||{}|)\r\n",
                            data.local_addr()?.port()
                        )?;
                        passive = Some(data);
                    }
                    "SIZE" => write!(
                        stream,
                        "213 {}\r\n",
                        if argument == "partial.bin" {
                            1024
                        } else {
                            stored.len()
                        }
                    )?,
                    "STOR" | "RETR" | "NLST" => {
                        assert!(
                            absolute_root,
                            "Transfer unexpectedly uses the login directory"
                        );
                        stream.write_all(b"150 Opening data connection\r\n")?;
                        let mut data = accept(
                            &passive
                                .take()
                                .ok_or_else(|| io::Error::other("Missing passive listener"))?,
                        )?;
                        match verb {
                            "STOR" => {
                                assert!(
                                    argument.starts_with(".vernier-upload-")
                                        && argument.ends_with(".part")
                                );
                                let mut bytes = Vec::new();
                                data.read_to_end(&mut bytes)?;
                                staged = Some((argument.into(), bytes));
                                assert_eq!(stored, b"previous target");
                            }
                            "RETR" if argument == "partial.bin" => {
                                data.write_all(b"partial")?;
                            }
                            "RETR" => {
                                assert_eq!(argument, "data space#.bin");
                                data.write_all(&stored)?;
                            }
                            _ => data.write_all(b"data space#.bin\r\n")?,
                        }
                        drop(data);
                        if argument == "partial.bin" {
                            stream.write_all(b"426 Transfer aborted\r\n")?;
                        } else {
                            stream.write_all(b"226 Transfer complete\r\n")?;
                        }
                    }
                    "QUIT" => {
                        stream.write_all(b"221 Bye\r\n")?;
                        break;
                    }
                    _ => return Err(io::Error::other(format!("Unexpected FTP command: {verb}"))),
                }
            }
        }
        Ok(stored)
    });
    let mut remote = Remote {
        protocol: Protocol::Ftp,
        server: "127.0.0.1".into(),
        port: std::num::NonZeroU16::new(port),
        use_netrc: false,
        ca_file: None,
        path: "/data space#.bin".into(),
        action: RemoteAction::Upload,
        local: source.clone(),
        transfer: Default::default(),
    };
    let c = Control::default();
    tools::remote(&remote, &[], &c)?;
    assert_eq!(
        fs::read(&source)?,
        vec![b'!'; bytes.len()],
        "Fixture changed the source after upload snapshot creation"
    );
    remote.action = RemoteAction::Download;
    remote.local = temp.path().join("download.bin");
    tools::remote(&remote, &[], &c)?;
    assert_eq!(fs::read(&remote.local)?, bytes);
    // Existing local destinations must fail before connecting or changing their bytes.
    assert!(tools::remote(&remote, &[], &c).is_err());
    assert_eq!(fs::read(&remote.local)?, bytes);
    remote.action = RemoteAction::List;
    remote.path = "/".into();
    assert!(tools::remote(&remote, &[], &c)?.contains("data space#.bin"));
    remote.action = RemoteAction::Download;
    remote.path = "/partial.bin".into();
    remote.local = temp.path().join("incomplete.bin");
    assert!(tools::remote(&remote, &[], &c).is_err());
    assert!(!remote.local.exists());
    remote.protocol = Protocol::Ftps;
    remote.action = RemoteAction::List;
    remote.path = "/".into();
    // FTPS must not silently fall back to plaintext when the server refuses TLS.
    assert!(tools::remote(&remote, &[], &c).is_err());
    assert_eq!(server.join().expect("FTP fixture panicked")?, bytes);
    assert_eq!(
        fs::read_dir(temp.path())?.count(),
        2,
        "No partial temporary download remains"
    );
    Ok(())
}

#[test]
fn ftp_commands_hidden_ascii_resume_and_download_list() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("server");
    for dir in ["login", "pub/sub", "ascii", "resume"] {
        fs::create_dir_all(root.join(dir))?;
    }
    let (cert, key, config) = (
        temp.path().join("cert.pem"),
        temp.path().join("key.pem"),
        temp.path().join("cert.conf"),
    );
    fs::write(
        &config,
        "[req]\ndistinguished_name=dn\nx509_extensions=extensions\nprompt=no\n[dn]\nCN=Vernier-test\n[extensions]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,digitalSignature,keyEncipherment,keyCertSign\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n",
    )?;
    let c = Control::default();
    let mut openssl = std::process::Command::new("/usr/bin/openssl");
    openssl
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-sha256", "-config",
        ])
        .arg(&config)
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert);
    tools::command(openssl, &[], &c)?;
    let (_server, port) = tls_fixture(&root, &cert, &key, &temp.path().join("port"))?;
    let base = Remote {
        protocol: Protocol::Ftps,
        server: "127.0.0.1".into(),
        port: Some(port),
        use_netrc: false,
        ca_file: Some(cert.clone()),
        path: "/pub/".into(),
        action: RemoteAction::Browse,
        local: Default::default(),
        transfer: Default::default(),
    };

    // Hidden entries: listed by MLSD, hidden in the view by default, always in plans.
    fs::write(root.join("pub/a.txt"), "alpha")?;
    fs::write(root.join("pub/.hidden.txt"), "hidden")?;
    fs::write(root.join("pub/sub/b.txt"), "beta")?;
    fs::write(root.join("pub/sub/a.txt"), "other alpha")?;
    let mut browser = crate::remote_browser::Browser::load(base.clone(), &c)?;
    assert!(browser.entries.iter().any(|e| e.name == ".hidden.txt"));
    browser.select_visible();
    assert_eq!(browser.add_selection_to_list(), 1); // a.txt; the folder is not a list item.
    assert_eq!(browser.add_selection_to_list(), 0); // Deduplicated.
    browser.toggle_hidden();
    assert!(browser.show_hidden());
    browser.select_visible();
    assert_eq!(browser.add_selection_to_list(), 1); // .hidden.txt
    let mut sub = base.clone();
    sub.path = "/pub/sub/".into();
    let mut child = crate::remote_browser::Browser::load(sub, &c)?;
    child.inherit(&browser);
    assert!(child.show_hidden() && child.download_list().len() == 2);
    child.select_visible();
    assert_eq!(child.add_selection_to_list(), 2); // Same name a.txt in another map is a new item.
    let mut list: Vec<_> = child.download_list().to_vec();
    let target = temp.path().join("list-out");
    let mut planned = base.clone();
    planned.local = target.clone();
    // Flat target: duplicate names are refused before any transfer.
    assert!(crate::remote_tree::plan_list(planned.clone(), list.clone(), &[], &c).is_err());
    list.retain(|(directory, entry)| !(directory == "/pub/sub/" && entry.name == "a.txt"));
    let Some(crate::remote_browser::Event::DownloadList(_, name)) = child.download_list_event()
    else {
        panic!("download list event");
    };
    assert_eq!(name, "downloadlijst");
    let plan = crate::remote_tree::plan_list(planned, list, &[], &c)?;
    assert!(plan.summary().starts_with("DOWNLOADLIJST: 3 bestanden"));
    assert!(!target.exists());
    crate::remote_tree::download(&plan, &[], &c)?;
    assert_eq!(fs::read_to_string(target.join("a.txt"))?, "alpha");
    assert_eq!(fs::read_to_string(target.join(".hidden.txt"))?, "hidden");
    assert_eq!(fs::read_to_string(target.join("b.txt"))?, "beta");
    assert_eq!(fs::read_dir(&target)?.count(), 3);

    // ASCII: the fixture sends CRLF in TYPE A; curl stores local LF line endings.
    let crlf = b"one\r\ntwo\r\n";
    fs::write(root.join("ascii/text.txt"), crlf)?;
    fs::write(root.join("ascii/data.bin"), crlf)?;
    let download = |name: &str, mode: tools::TransferMode, local: &str| -> io::Result<Vec<u8>> {
        let mut remote = base.clone();
        remote.path = format!("/ascii/{name}");
        remote.action = RemoteAction::Download;
        remote.local = temp.path().join(local);
        remote.transfer.mode = mode;
        tools::remote(&remote, &[], &c)?;
        fs::read(&remote.local)
    };
    use tools::TransferMode::{Ascii, Auto, Binary};
    assert_eq!(download("text.txt", Binary, "binary.txt")?, crlf);
    assert_eq!(download("text.txt", Ascii, "ascii.txt")?, b"one\ntwo\n");
    assert_eq!(download("text.txt", Auto, "auto.txt")?, b"one\ntwo\n");
    assert_eq!(download("data.bin", Auto, "auto.bin")?, crlf);
    // Bounded previews keep their exact size check by staying binary.
    let mut ascii_browser = base.clone();
    ascii_browser.path = "/ascii/".into();
    ascii_browser.transfer.mode = Ascii;
    let ascii_browser = crate::remote_browser::Browser::load(ascii_browser, &c)?;
    let entry = ascii_browser
        .entries
        .iter()
        .find(|e| e.name == "text.txt")
        .unwrap();
    assert!(crate::remote_browser::preview(&ascii_browser.remote, entry, &c).is_ok());

    // Resume: append only to a strictly smaller regular partial; verify sizes afterwards.
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(root.join("resume/big.bin"), &payload)?;
    let partial = temp.path().join("partial.bin");
    fs::write(&partial, [0xAA; 1234])?; // Distinct prefix proves REST appended, not re-downloaded.
    let mut resume = base.clone();
    resume.path = "/resume/big.bin".into();
    resume.action = RemoteAction::Resume;
    resume.local = partial.clone();
    resume.transfer.mode = Ascii; // Ignored: REST offsets are binary.
    tools::remote(&resume, &[], &c)?;
    let mut expected = vec![0xAA; 1234];
    expected.extend_from_slice(&payload[1234..]);
    assert_eq!(fs::read(&partial)?, expected);
    assert!(tools::remote(&resume, &[], &c).is_err()); // Equal size: refused.
    assert_eq!(fs::read(&partial)?, expected);
    let unrelated = temp.path().join("unrelated.bin");
    fs::write(&unrelated, vec![7u8; 200_000])?;
    resume.local = unrelated.clone();
    assert!(tools::remote(&resume, &[], &c).is_err()); // Larger: refused, never truncated.
    assert_eq!(fs::read(&unrelated)?, vec![7u8; 200_000]);
    resume.local = temp.path().join("missing.bin");
    assert!(tools::remote(&resume, &[], &c).is_err());
    assert!(!resume.local.exists());
    let link = temp.path().join("link.bin");
    std::os::unix::fs::symlink(&unrelated, &link)?;
    resume.local = link;
    assert!(tools::remote(&resume, &[], &c).is_err());
    resume.path = "/resume/".into();
    assert!(tools::validate_remote(&resume).is_err());
    Ok(())
}
