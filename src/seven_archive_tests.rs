use super::*;
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, SourceReader,
};

fn fixture(path: &Path, solid: bool, stored: bool) -> io::Result<()> {
    let mut writer = ArchiveWriter::new(fs::File::create(path)?).map_err(io::Error::other)?;
    if stored {
        writer.set_content_methods(vec![EncoderConfiguration::new(EncoderMethod::COPY)]);
    }
    let names = ["folder/text.txt", "folder/é.bin"];
    let contents: [&[u8]; 2] = [b"hello 7z", &[0, 255, 1]];
    if solid {
        writer
            .push_archive_entries(
                names.iter().map(|n| ArchiveEntry::new_file(n)).collect(),
                contents
                    .iter()
                    .map(|bytes| SourceReader::new(*bytes))
                    .collect(),
            )
            .map_err(io::Error::other)?;
    } else {
        for (name, bytes) in names.into_iter().zip(contents) {
            writer
                .push_archive_entry(ArchiveEntry::new_file(name), Some(bytes))
                .map_err(io::Error::other)?;
        }
    }
    writer
        .push_archive_entry::<&[u8]>(ArchiveEntry::new_directory("folder/empty"), None)
        .map_err(io::Error::other)?;
    writer
        .push_archive_entry::<&[u8]>(ArchiveEntry::new_file("zero"), None)
        .map_err(io::Error::other)?;
    writer.finish()?;
    Ok(())
}
#[test]
fn seven_creation_is_readable_no_clobber_and_supports_empty_archives() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let source = temp.path().join("source");
    fs::create_dir_all(source.join("empty"))?;
    fs::write(source.join("é.bin"), [0, 255, 1, 10])?;
    fs::write(source.join("zero"), [])?;
    let path = temp.path().join("new.7z");
    crate::work::run(
        crate::work::Work::SevenCreate(vec![source.clone()], path.clone()),
        &[],
        &c,
    )?;
    let original = fs::read(&path)?;
    let native_dir = temp.path().join("native-out");
    fs::create_dir(&native_dir)?;
    let native = std::process::Command::new("/usr/bin/tar")
        .arg("-xf")
        .arg(&path)
        .arg("-C")
        .arg(&native_dir)
        .output()?;
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(fs::read(native_dir.join("source/é.bin"))?, [0, 255, 1, 10]);
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(
        fs::metadata(native_dir.join("source"))?
            .permissions()
            .mode()
            & 0o100,
        0
    );
    let destination = temp.path().join("out");
    crate::work::run(
        crate::work::Work::SevenExtract(path.clone(), destination.clone()),
        &[],
        &c,
    )?;
    assert_eq!(fs::read(destination.join("source/é.bin"))?, [0, 255, 1, 10]);
    assert!(destination.join("source/empty").is_dir());
    assert_eq!(fs::metadata(destination.join("source/zero"))?.len(), 0);
    assert!(create(std::slice::from_ref(&source), &path, &[], &c).is_err());
    assert_eq!(fs::read(&path)?, original);
    assert!(extract(&path, &destination, &[], &c).is_err());
    assert!(
        create(
            std::slice::from_ref(&source),
            &source.join("inside.7z"),
            &[],
            &c
        )
        .is_err()
    );
    let blocked = temp.path().join("blocked.7z");
    assert!(
        create(
            std::slice::from_ref(&source),
            &blocked,
            &[temp.path().canonicalize()?],
            &c
        )
        .is_err()
    );
    let cancelled = Control::default();
    cancelled
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(create(std::slice::from_ref(&source), &blocked, &[], &cancelled).is_err());
    std::os::unix::fs::symlink(source.join("é.bin"), source.join("link"))?;
    assert!(create(std::slice::from_ref(&source), &blocked, &[], &c).is_err());
    fs::remove_file(source.join("link"))?;
    let huge = fs::File::create(source.join("huge"))?;
    huge.set_len(MEMBER + 1)?;
    assert!(create(std::slice::from_ref(&source), &blocked, &[], &c).is_err());
    drop(huge);
    fs::remove_file(source.join("huge"))?;
    assert!(!blocked.exists());
    let empty = temp.path().join("empty.7z");
    create(&[], &empty, &[], &c)?;
    assert!(archive::Browser::load(&empty, &c)?.entries().is_empty());
    extract(&empty, &temp.path().join("empty-out"), &[], &c)?;
    assert_eq!(fs::read_dir(temp.path().join("empty-out"))?.count(), 0);
    let browser = archive::Browser::load(&path, &c)?;
    let omitted = temp.path().join("omitted.7z");
    crate::archive_edit::create_edited(
        &browser.source,
        &crate::archive_edit::Edit::Omit(browser.root_paths()),
        &omitted,
        None,
        &[],
        &c,
    )?;
    assert!(archive::Browser::load(&omitted, &c)?.entries().is_empty());
    Ok(())
}

#[test]
fn seven_creation_rejects_oversized_encoded_metadata_before_publication() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("headers");
    fs::create_dir(&source)?;
    for index in 0..2200 {
        fs::create_dir(source.join(format!("entry-{index:04}-{}", "x".repeat(230))))?;
    }
    let output = temp.path().join("too-large.7z");
    let failure = create(
        std::slice::from_ref(&source),
        &output,
        &[],
        &Control::default(),
    )
    .unwrap_err();
    assert!(failure.to_string().contains("header"), "{failure}");
    assert!(!output.exists());
    assert_eq!(fs::read_dir(&source)?.count(), 2200);
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn seven_output_budget_and_injected_creation_failure() -> io::Result<()> {
    const KEY: &str = "VERNIER_7Z_CREATE_FAILURE";
    if let Some(root) = std::env::var_os(KEY) {
        let root = PathBuf::from(root);
        let c = Control::default();
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(64);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        assert!(create(&[root.join("source")], &root.join("failed.7z"), &[], &c).is_err());
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        assert_eq!(fs::read(root.join("source"))?, b"keep");
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("source"), "keep")?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "seven_archive::tests::seven_output_budget_and_injected_creation_failure",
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
    let c = Control::default();
    let mut file = tempfile::tempfile()?;
    let mut out = Encoded {
        file: &mut file,
        control: &c,
        deadline: Instant::now() + Duration::from_secs(120),
    };
    out.seek(SeekFrom::Start(INPUT - 1))?;
    assert!(out.write_all(&[1, 2]).is_err());
    out.write_all(&[1])?;
    assert!(out.write_all(&[2]).is_err());
    assert!(out.seek(SeekFrom::Start(INPUT + 1)).is_err());
    out.seek(SeekFrom::Start(0))?;
    out.deadline = Instant::now() - Duration::from_secs(1);
    assert!(out.write_all(&[1]).is_err());
    assert_eq!(file.metadata()?.len(), INPUT);
    Ok(())
}

#[test]
fn seven_roundtrip_selection_preview_conversion_and_native_reader() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    for (solid, stored) in [(false, true), (false, false), (true, false)] {
        let path = temp.path().join(format!("{solid}-{stored}.7z"));
        fixture(&path, solid, stored)?;
        let before = fs::read(&path)?;
        let browser = archive::Browser::load(&path, &c)?;
        let entry = browser
            .entries()
            .into_iter()
            .find(|e| e.path == Path::new("folder/text.txt"))
            .unwrap();
        let tools_view = archive::preview(&browser.source, entry, &c)?;
        assert!(matches!(tools_view, crate::tools::View::Text(text) if text.contains("hello 7z")));
        let target = temp.path().join(format!("out-{solid}-{stored}"));
        crate::work::run(
            crate::work::Work::ArchiveSelected(
                browser.source.clone(),
                vec!["folder".into(), "zero".into()],
                target.clone(),
            ),
            &[],
            &c,
        )?;
        assert_eq!(fs::read(target.join("folder/text.txt"))?, b"hello 7z");
        assert_eq!(fs::read(target.join("folder/é.bin"))?, [0, 255, 1]);
        assert!(target.join("folder/empty").is_dir());
        assert_eq!(fs::metadata(target.join("zero"))?.len(), 0);
        assert!(
            extract_selected(
                &browser.source,
                &["folder".into()],
                &target,
                &[],
                &c,
                MEMBER
            )
            .is_err()
        );
        let converted = temp.path().join(format!("converted-{solid}-{stored}.zip"));
        crate::archive_edit::create_edited(
            &browser.source,
            &crate::archive_edit::Edit::Convert,
            &converted,
            None,
            &[],
            &c,
        )?;
        assert!(
            archive::Browser::load(&converted, &c)?
                .entries()
                .iter()
                .any(|e| e.path == Path::new("folder/é.bin"))
        );
        let repacked = temp.path().join(format!("output-{solid}-{stored}.7z"));
        crate::archive_edit::create_edited(
            &browser.source,
            &crate::archive_edit::Edit::Convert,
            &repacked,
            None,
            &[],
            &c,
        )?;
        assert_eq!(
            archive::Browser::load(&repacked, &c)?.entries().len(),
            browser.entries().len()
        );
        let native = std::process::Command::new("/usr/bin/tar")
            .arg("-xOf")
            .arg(&path)
            .arg("folder/text.txt")
            .output()?;
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(native.stdout, b"hello 7z");
        assert_eq!(fs::read(&path)?, before);
    }
    Ok(())
}
#[test]
fn seven_rejects_unsafe_corrupt_stale_and_bounded_inputs() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let path = temp.path().join("source.7z");
    fixture(&path, false, true)?;
    let mut source = archive::Browser::load(&path, &c)?.source;
    let target = temp.path().join("out");
    let count = fs::read_dir(temp.path())?.count();
    assert!(extract_selected(&source, &["missing".into()], &target, &[], &c, MEMBER).is_err());
    assert!(
        extract_selected(
            &source,
            &["folder".into()],
            &target,
            &[temp.path().canonicalize()?],
            &c,
            MEMBER
        )
        .is_err()
    );
    assert!(extract_selected(&source, &["folder/text.txt".into()], &target, &[], &c, 1).is_err());
    let cancelled = Control::default();
    cancelled
        .cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(inventory(&path, source.version, &cancelled).is_err());
    let mut data = fs::read(&path)?;
    data[32] ^= 1;
    fs::write(&path, &data)?;
    assert!(extract_selected(&source, &["zero".into()], &target, &[], &c, MEMBER).is_err());
    source.version = file_version(&fs::metadata(&path)?);
    // Corrupt content must also be decoded/checked when it is not selected.
    assert!(extract_selected(&source, &["zero".into()], &target, &[], &c, MEMBER).is_err());
    assert!(!target.exists());
    assert_eq!(fs::read_dir(temp.path())?.count(), count);
    assert_eq!(fs::read(&path)?, data);
    for name in [
        "../escape",
        "/absolute",
        "bad:stream",
        "folder/file",
        "Folder/file",
    ] {
        let bad = temp.path().join("bad.7z");
        let mut writer = ArchiveWriter::new(fs::File::create(&bad)?).map_err(io::Error::other)?;
        writer.set_content_methods(vec![EncoderConfiguration::new(EncoderMethod::COPY)]);
        writer
            .push_archive_entry(ArchiveEntry::new_file(name), Some(b"x".as_slice()))
            .map_err(io::Error::other)?;
        writer
            .push_archive_entry(ArchiveEntry::new_file("folder/file"), Some(b"y".as_slice()))
            .map_err(io::Error::other)?;
        writer.finish()?;
        assert!(archive::Browser::load(&bad, &c).is_err(), "{name}");
    }
    fixture(&path, false, true)?;
    let mut input = fs::File::open(&path)?;
    let mut metadata = sevenz_rust2::Archive::read_with_memory_limit(
        &mut input,
        &sevenz_rust2::Password::empty(),
        16 * 1024,
    )
    .map_err(io::Error::other)?;
    let saved = metadata.files[0].clone();
    metadata.files[0].size = MEMBER + 1;
    assert!(validate(&metadata, &c).is_err());
    metadata.files[0] = saved.clone();
    metadata.files[0].is_anti_item = true;
    assert!(validate(&metadata, &c).is_err());
    metadata.files[0] = saved.clone();
    metadata.files[0].has_crc = false;
    assert!(validate(&metadata, &c).is_err());
    metadata.files[0] = saved;
    metadata.files[0].has_windows_attributes = true;
    metadata.files[0].windows_attributes = 0o120777 << 16;
    assert!(validate(&metadata, &c).is_err());
    let big = temp.path().join("big.7z");
    fs::File::create(&big)?.set_len(INPUT + 1)?;
    assert!(archive::Browser::load(&big, &c).is_err());
    let mut timed = Checked {
        inner: io::Cursor::new([0u8]),
        control: &c,
        deadline: Instant::now() - Duration::from_secs(1),
    };
    assert!(timed.read(&mut [0u8]).is_err());
    let mut limited = Output {
        file: fs::File::create(temp.path().join("limited"))?,
        remaining: 1,
        control: &c,
    };
    assert!(limited.write_all(b"too big").is_err());
    Ok(())
}
#[test]
fn seven_write_failure_never_publishes_or_leaks_staging() -> io::Result<()> {
    const KEY: &str = "VERNIER_7Z_WRITE_FAILURE";
    if let Some(root) = std::env::var_os(KEY) {
        let root = PathBuf::from(root);
        let path = root.join("source.7z");
        let c = Control::default();
        let source = archive::Browser::load(&path, &c)?.source;
        let original = fs::read(&path)?;
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(64);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        let target = root.join("out");
        assert!(extract_selected(&source, &["folder".into()], &target, &[], &c, MEMBER).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        assert_eq!(fs::read(path)?, original);
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    fixture(&temp.path().join("source.7z"), false, true)?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "seven_archive::tests::seven_write_failure_never_publishes_or_leaks_staging",
            "--nocapture",
        ])
        .env(KEY, temp.path())
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn seven_worker_and_confirmation_use_the_fixed_local_side() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("source.7z");
    fixture(&path, true, false)?;
    for side in [0, 1] {
        let mut app = crate::App::new(temp.path().into(), false);
        for panel in &mut app.panels {
            panel.wait();
        }
        app.active = side;
        let ctx = eframe::egui::Context::default();
        app.start(crate::Job::Preview(path.clone()), ctx.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.pending.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            app.poll(&ctx);
        }
        assert_eq!(app.browser_side, side);
        assert!(app.archive.is_some(), "{}", app.status);
        app.active = 1 - side;
        app.show_tools(
            &ctx,
            None,
            Some((
                true,
                Some(archive::Event::Extract(
                    vec!["folder".into()],
                    format!("selected-{side}"),
                )),
            )),
        );
        let Some(crate::Dialog::Execute { work, .. }) = app.dialog.take() else {
            panic!("7z confirmation");
        };
        let crate::work::Work::ArchiveSelected(_, _, target) = &work else {
            panic!("selection work");
        };
        assert_eq!(
            target.parent(),
            Some(app.panels[1 - side].directory.as_path())
        );
        let target = target.clone();
        assert!(!target.exists());
        crate::work::run(work, &[], &Control::default())?;
        assert_eq!(fs::read(target.join("folder/text.txt"))?, b"hello 7z");
    }
    Ok(())
}

#[test]
fn seven_header_budgets_and_native_writer() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let path = temp.path().join("large-header.7z");
    let mut writer = ArchiveWriter::new(fs::File::create(&path)?).map_err(io::Error::other)?;
    writer
        .push_archive_entry::<&[u8]>(ArchiveEntry::new_file(&"a".repeat(600_000)), None)
        .map_err(io::Error::other)?;
    writer.finish()?;
    let bytes = fs::read(&path)?;
    assert!(check_header_budget(&bytes).is_err()); // Compressed header expands past 1 MiB.
    assert!(archive::Browser::load(&path, &c).is_err());
    fixture(&path, false, true)?;
    let mut bytes = fs::read(&path)?;
    bytes[8] ^= 1;
    assert!(check_header_budget(&bytes).is_err());
    let input = temp.path().join("native-input");
    fs::create_dir(&input)?;
    fs::write(input.join("native.txt"), "native archive")?;
    fs::create_dir_all(input.join("folder/empty"))?;
    fs::write(input.join("folder/binary"), [0, 255, 1])?;
    let native = temp.path().join("native.7z");
    let result = std::process::Command::new("/usr/bin/tar")
        .args(["--format", "7zip", "-cf"])
        .arg(&native)
        .arg("-C")
        .arg(&input)
        .args(["native.txt", "folder"])
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let browser = archive::Browser::load(&native, &c)?;
    assert!(
        matches!(archive::preview(&browser.source, browser.entries().into_iter().find(|entry| entry.path == Path::new("native.txt")).unwrap(), &c)?, crate::tools::View::Text(text) if text.contains("native archive"))
    );
    Ok(())
}

#[test]
fn seven_nested_archives_keep_snapshot_and_provenance() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    let inner = temp.path().join("inner.7z");
    fixture(&inner, true, false)?;
    let outer = temp.path().join("outer.zip");
    let key = crate::tools::ZipPassword::new("nested test password")?;
    crate::tools::zip_create(&[inner], &outer, &[], &c, Some(&key))?;
    let mut parent = archive::Browser::load(&outer, &c)?;
    parent.source.password = Some(key.clone());
    let child = archive::nested(&parent.source, parent.entries()[0], &c)?;
    assert!(child.source.encrypted_snapshot);
    let seven_output = temp.path().join("must-not-decrypt.7z");
    assert!(
        crate::archive_edit::create_edited(
            &child.source,
            &crate::archive_edit::Edit::Convert,
            &seven_output,
            None,
            &[],
            &c
        )
        .is_err()
    );
    assert!(
        crate::archive_edit::create_edited(
            &child.source,
            &crate::archive_edit::Edit::Convert,
            &seven_output,
            Some(&key),
            &[],
            &c
        )
        .is_err()
    );
    assert!(!seven_output.exists());
    let target = temp.path().join("must-not-decrypt.tar");
    assert!(
        crate::archive_edit::create_edited(
            &child.source,
            &crate::archive_edit::Edit::Convert,
            &target,
            None,
            &[],
            &c
        )
        .is_err()
    );
    fs::write(&outer, "outer changed")?;
    let entry = child
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("folder/text.txt"))
        .unwrap();
    assert!(
        matches!(archive::preview(&child.source, entry, &c)?, crate::tools::View::Text(text) if text.contains("hello 7z"))
    );
    assert!(
        child
            .source
            .display_path
            .to_string_lossy()
            .contains("!/ inner.7z")
    );
    let snapshot = child.source.path.clone();
    drop(child);
    assert!(!snapshot.exists());
    Ok(())
}

#[test]
fn seven_aes_read_browser_preview_extract_and_refusals() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let c = Control::default();
    const KEY: &str = "public 7z fixture key";
    let write = |path: &Path, encrypt_header: bool| -> io::Result<()> {
        let mut writer = ArchiveWriter::new(fs::File::create(path)?).map_err(io::Error::other)?;
        writer.set_encrypt_header(encrypt_header);
        writer.set_content_methods(vec![
            sevenz_rust2::encoder_options::AesEncoderOptions::new(KEY.into()).into(),
            sevenz_rust2::encoder_options::Lzma2Options::from_level(1).into(),
        ]);
        for (name, data) in [("dir/secret.txt", &b"geheim"[..]), ("dir/zero", b"")] {
            writer
                .push_archive_entry(ArchiveEntry::new_file(name), Some(data))
                .map_err(io::Error::other)?;
        }
        writer.finish()?;
        Ok(())
    };
    let path = temp.path().join("secret.7z");
    write(&path, false)?;
    let mut browser = archive::Browser::load(&path, &c)?;
    assert!(browser.encrypted());
    let entry = browser
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("dir/secret.txt"))
        .unwrap()
        .clone();
    assert!(entry.encrypted && entry.size == 6);
    assert!(archive::preview(&browser.source, &entry, &c).is_err());
    let out = temp.path().join("full");
    assert!(
        crate::work::run(
            crate::work::Work::SevenExtract(path.clone(), out.clone()),
            &[],
            &c
        )
        .is_err()
    );
    assert!(!out.exists());
    browser.source.password = Some(tools::ZipPassword::new("wrong fixture key")?);
    let error = extract_selected(
        &browser.source,
        &browser.root_paths(),
        &temp.path().join("wrong"),
        &[],
        &c,
        MEMBER,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("wachtwoord"), "{error}");
    assert!(!temp.path().join("wrong").exists());
    browser.source.password = Some(tools::ZipPassword::new(KEY)?);
    archive::preview(&browser.source, &entry, &c)?;
    let selected = temp.path().join("selected");
    extract_selected(
        &browser.source,
        &browser.root_paths(),
        &selected,
        &[],
        &c,
        MEMBER,
    )?;
    assert_eq!(fs::read(selected.join("dir/secret.txt"))?, b"geheim");
    assert_eq!(fs::metadata(selected.join("dir/zero"))?.len(), 0);
    // No silent decryption: plain TAR/7z/ZIP copies are refused, a keyed ZIP copy works.
    for name in ["plain.tar", "plain.7z", "plain.zip"] {
        assert!(
            crate::archive_edit::create_edited(
                &browser.source,
                &crate::archive_edit::Edit::Convert,
                &temp.path().join(name),
                None,
                &[],
                &c
            )
            .is_err()
        );
    }
    let zip_key = tools::ZipPassword::new("new zip output key")?;
    let zip = temp.path().join("copy.zip");
    crate::archive_edit::create_edited(
        &browser.source,
        &crate::archive_edit::Edit::Convert,
        &zip,
        Some(&zip_key),
        &[],
        &c,
    )?;
    let mut copy = archive::Browser::load(&zip, &c)?;
    assert!(copy.encrypted());
    copy.source.password = Some(zip_key);
    let secret = copy
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("dir/secret.txt"))
        .unwrap()
        .clone();
    archive::preview(&copy.source, &secret, &c)?;
    // Nested inside a ZIP: the child browser asks for its own key.
    let outer = temp.path().join("outer.zip");
    tools::zip_create(std::slice::from_ref(&path), &outer, &[], &c, None)?;
    let parent = archive::Browser::load(&outer, &c)?;
    let child = archive::nested(&parent.source, parent.entries()[0], &c)?;
    assert!(child.encrypted());
    // Encrypted names (7z -mhe) are refused with a clear message.
    let hidden = temp.path().join("hidden.7z");
    write(&hidden, true)?;
    let error = archive::Browser::load(&hidden, &c)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("versleutelde bestandsnamen"), "{error}");
    // Interoperability with 7-Zip itself when installed.
    let seven = Path::new("/opt/homebrew/bin/7zz");
    if seven.exists() {
        let native = temp.path().join("native.7z");
        let output = std::process::Command::new(seven)
            .args(["a", "-bd", "-mhe=off", &format!("-p{KEY}")])
            .arg(&native)
            .arg(&selected)
            .output()?;
        assert!(output.status.success());
        let mut browser = archive::Browser::load(&native, &c)?;
        assert!(browser.encrypted());
        browser.source.password = Some(tools::ZipPassword::new(KEY)?);
        let out = temp.path().join("native-out");
        extract_selected(
            &browser.source,
            &browser.root_paths(),
            &out,
            &[],
            &c,
            MEMBER,
        )?;
        assert_eq!(fs::read(out.join("selected/dir/secret.txt"))?, b"geheim");
    }
    Ok(())
}
