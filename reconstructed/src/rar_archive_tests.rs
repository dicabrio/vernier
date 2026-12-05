use super::*;
fn header(kind: u8, flags: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, kind];
    out.extend(flags.to_le_bytes());
    out.extend(((7 + payload.len()) as u16).to_le_bytes());
    out.extend(payload);
    let crc = (crc32fast::hash(&out[2..]) as u16).to_le_bytes();
    out[..2].copy_from_slice(&crc);
    out
}
fn fixture(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x00".to_vec();
    out.extend(header(0x73, 0, &[0; 6]));
    for (name, data, directory) in entries {
        let mut body = Vec::new();
        body.extend((data.len() as u32).to_le_bytes());
        body.extend((data.len() as u32).to_le_bytes());
        body.push(3);
        body.extend(crc32fast::hash(data).to_le_bytes());
        body.extend(0x58210000u32.to_le_bytes());
        body.extend([20, 0x30]);
        body.extend((name.len() as u16).to_le_bytes());
        body.extend((if *directory { 0o040755u32 } else { 0o100644u32 }).to_le_bytes());
        body.extend(name.as_bytes());
        out.extend(header(
            0x74,
            if *directory { 0x80e0 } else { 0x8000 },
            &body,
        ));
        out.extend(*data);
    }
    out.extend(header(0x7b, 0x4000, &[]));
    out
}
#[test]
fn rar_private_staging_failure_preserves_source() -> io::Result<()> {
    const KEY: &str = "VERNIER_RAR_FAILURE";
    if let Some(root) = std::env::var_os(KEY) {
        let root = PathBuf::from(root);
        let path = root.join("source.rar");
        let c = Control::default();
        let browser = archive::Browser::load(&path, &c)?;
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            limit.rlim_cur = limit.rlim_max.min(256);
            assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_IGN), libc::SIG_ERR);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        assert!(
            extract_selected(
                &browser.source,
                &browser.root_paths(),
                &root.join("failed"),
                &[],
                &c,
                1024
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        assert_eq!(fs::read(path)?, fixture(&[("safe", b"keep", false)]));
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("source.rar"),
        fixture(&[("safe", b"keep", false)]),
    )?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "rar_archive::tests::rar_private_staging_failure_preserves_source",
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

#[test]
fn rar_browser_preview_extract_convert_and_nested() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("sample.rar");
    let bytes = fixture(&[
        ("folder", b"", true),
        ("folder/data.bin", &[0, 255, 1, 10], false),
        ("text.txt", b"hello", false),
        ("empty", b"", false),
        ("é.txt", b"unicode", false),
    ]);
    fs::write(&source, &bytes)?;
    let c = Control::default();
    let browser = archive::Browser::load(&source, &c)?;
    assert_eq!(browser.entries().len(), 5);
    let entry = browser
        .entries()
        .into_iter()
        .find(|e| e.path == Path::new("text.txt"))
        .unwrap();
    let _preview = archive::preview(&browser.source, entry, &c)?;
    let out = tmp.path().join("out");
    crate::work::run(
        crate::work::Work::RarExtract(source.clone(), out.clone()),
        &[],
        &c,
    )?;
    assert_eq!(fs::read(out.join("folder/data.bin"))?, [0, 255, 1, 10]);
    assert_eq!(fs::metadata(out.join("empty"))?.len(), 0);
    assert_eq!(fs::read(out.join("é.txt"))?, b"unicode");
    assert!(
        extract_selected(
            &browser.source,
            &browser.root_paths(),
            &out,
            &[],
            &c,
            512 * 1024 * 1024
        )
        .is_err()
    );
    for extension in ["zip", "tar", "tgz", "7z"] {
        let dest = tmp.path().join(format!("copy.{extension}"));
        crate::archive_edit::create_edited(
            &browser.source,
            &crate::archive_edit::Edit::Convert,
            &dest,
            None,
            &[],
            &c,
        )?;
        assert_eq!(archive::Browser::load(&dest, &c)?.entries().len(), 5);
    }
    assert!(
        crate::archive_edit::create_edited(
            &browser.source,
            &crate::archive_edit::Edit::Convert,
            &tmp.path().join("copy.rar"),
            None,
            &[],
            &c
        )
        .is_err()
    );
    let zip = tmp.path().join("outer.zip");
    tools::zip_create(std::slice::from_ref(&source), &zip, &[], &c, None)?;
    let outer = archive::Browser::load(&zip, &c)?;
    let inner = archive::nested(&outer.source, outer.entries()[0], &c)?;
    assert_eq!(inner.entries().len(), 5);
    let key = tools::ZipPassword::new("public-fixture-key")?;
    let encrypted = tmp.path().join("encrypted.zip");
    tools::zip_create(
        std::slice::from_ref(&source),
        &encrypted,
        &[],
        &c,
        Some(&key),
    )?;
    let mut parent = archive::Browser::load(&encrypted, &c)?;
    parent.source.password = Some(key);
    let child = archive::nested(&parent.source, parent.entries()[0], &c)?;
    assert!(child.source.encrypted_snapshot);
    assert_eq!(
        fs::metadata(child.source.path.parent().unwrap())?
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(
        crate::archive_edit::create_edited(
            &child.source,
            &crate::archive_edit::Edit::Convert,
            &tmp.path().join("no-downgrade.tar"),
            None,
            &[],
            &c
        )
        .is_err()
    );
    for job in [
        crate::Job::Preview(source.clone()),
        crate::Job::Work(crate::work::Work::ZipList(source.clone())),
    ] {
        let mut app = crate::App::new(tmp.path().into(), false);
        app.start(job, eframe::egui::Context::default());
        let result = app
            .pending
            .take()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert!(matches!(result, crate::Outcome::Archive(_)));
    }
    assert_eq!(fs::read(&source)?, bytes);
    let empty = tmp.path().join("empty.rar");
    fs::write(&empty, fixture(&[]))?;
    crate::work::run(
        crate::work::Work::RarExtract(empty, tmp.path().join("empty-out")),
        &[],
        &c,
    )?;
    assert_eq!(fs::read_dir(tmp.path().join("empty-out"))?.count(), 0);
    assert!(
        extract_selected(
            &browser.source,
            &[],
            &tmp.path().join("no-selection"),
            &[],
            &c,
            1024
        )
        .is_err()
    );
    assert!(!tmp.path().join("no-selection").exists());
    fs::write(&source, fixture(&[("changed", b"x", false)]))?;
    assert!(
        extract_selected(
            &browser.source,
            &browser.root_paths(),
            &tmp.path().join("stale"),
            &[],
            &c,
            512 * 1024 * 1024
        )
        .is_err()
    );
    assert!(!tmp.path().join("stale").exists());
    Ok(())
}
#[test]
fn rar_rejects_corruption_unsafe_names_limits_versions_and_cancellation() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("bad.rar");
    let c = Control::default();
    for name in ["../escape", "/absolute", "a/../escape", "..\\escape"] {
        fs::write(&path, fixture(&[(name, b"data", false)]))?;
        assert!(archive::Browser::load(&path, &c).is_err(), "{name}");
    }
    let valid = fixture(&[("safe", b"payload", false)]);
    for flag in [1u16, 2, 4, 0x10, 0x100, 0x400] {
        let mut bad = valid.clone();
        bad[23..25].copy_from_slice(&(0x8000 | flag).to_le_bytes());
        let end = 20 + u16::from_le_bytes([bad[25], bad[26]]) as usize;
        let crc = (crc32fast::hash(&bad[22..end]) as u16).to_le_bytes();
        bad[20..22].copy_from_slice(&crc);
        assert!(preflight(&bad, &c).is_err());
    }
    let mut unselected = fixture(&[("safe", b"ok", false), ("other", b"badpayload", false)]);
    let index = unselected
        .windows(10)
        .position(|s| s == b"badpayload")
        .unwrap();
    unselected[index] ^= 1;
    fs::write(&path, &unselected)?;
    assert!(archive::Browser::load(&path, &c).is_err());
    for index in [8, 24, valid.len() - 8] {
        let mut bad = valid.clone();
        bad[index] ^= 1;
        assert!(preflight(&bad, &c).is_err());
    }
    for length in 0..valid.len() {
        assert!(preflight(&valid[..length], &c).is_err(), "{length}");
    }
    assert!(preflight(b"Rar!\x1a\x07\x01\x00", &c).is_err());
    let mut huge = valid.clone();
    huge[31..35].copy_from_slice(&(512 * 1024 * 1024u32 + 1).to_le_bytes());
    let end = 20 + u16::from_le_bytes([huge[25], huge[26]]) as usize;
    let crc = (crc32fast::hash(&huge[22..end]) as u16).to_le_bytes();
    huge[20..22].copy_from_slice(&crc);
    assert!(preflight(&huge, &c).is_err());
    fs::write(&path, &valid)?;
    let browser = archive::Browser::load(&path, &c)?;
    let out = tmp.path().join("protected");
    assert!(
        extract_selected(
            &browser.source,
            &browser.root_paths(),
            &out,
            &[tmp.path().canonicalize()?],
            &c,
            1024
        )
        .is_err()
    );
    assert!(!out.exists());
    c.cancelled
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(archive::Browser::load(&path, &c).is_err());
    Ok(())
}
