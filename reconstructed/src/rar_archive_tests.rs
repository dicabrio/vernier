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
        // Without the optional end header a cut at the member boundary is a valid archive.
        if ![20, valid.len() - 7].contains(&length) {
            assert!(preflight(&valid[..length], &c).is_err(), "{length}");
        }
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

fn vint(mut n: u64) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}
fn sized5(header: Vec<u8>) -> Vec<u8> {
    let mut sized = vint(header.len() as u64);
    sized.extend(header);
    let mut out = crc32fast::hash(&sized).to_le_bytes().to_vec();
    out.extend(sized);
    out
}
/// RAR5 store archive per the RAR 5.0 technote; cross-checked with libarchive and 7-Zip (7zz t).
fn rar5(
    entries: &[(&str, &[u8], bool)],
    archive_flags: u64,
    block_flags: u64,
    extra: &[u8],
) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    out.extend(sized5([vint(1), vint(0), vint(archive_flags)].concat()));
    for (name, data, directory) in entries {
        let mut header = vint(2);
        header.extend(vint(block_flags | 2 | u64::from(!extra.is_empty())));
        if !extra.is_empty() {
            header.extend(vint(extra.len() as u64));
        }
        header.extend(vint(data.len() as u64));
        header.extend(vint(if *directory { 1 } else { 4 }));
        header.extend(vint(data.len() as u64));
        header.extend(vint(if *directory { 0o40755 } else { 0o100644 }));
        if !directory {
            header.extend(crc32fast::hash(data).to_le_bytes());
        }
        header.extend(vint(0)); // store
        header.extend(vint(1)); // Unix
        header.extend(vint(name.len() as u64));
        header.extend(name.as_bytes());
        header.extend(extra);
        out.extend(sized5(header));
        out.extend(*data);
    }
    out.extend(sized5([vint(5), vint(0), vint(0)].concat()));
    out
}
fn check_roundtrip(path: &Path, expected: &[(&str, &[u8])]) -> io::Result<()> {
    let c = Control::default();
    let browser = archive::Browser::load(path, &c)?;
    for (name, _) in expected {
        let entry = browser
            .entries()
            .into_iter()
            .find(|e| e.path == Path::new(name))
            .unwrap_or_else(|| {
                let names: Vec<_> = browser.entries().iter().map(|e| e.path.clone()).collect();
                panic!("{} mist {name}: {names:?}", path.display())
            });
        archive::preview(&browser.source, entry, &c)?;
    }
    let mut out = path.as_os_str().to_owned();
    out.push(".out");
    let out = PathBuf::from(out);
    crate::work::run(
        crate::work::Work::RarExtract(path.to_path_buf(), out.clone()),
        &[],
        &c,
    )?;
    for (name, data) in expected {
        assert_eq!(fs::read(out.join(name))?, *data, "{}", path.display());
    }
    Ok(())
}
const SAMPLE: &[(&str, &[u8], bool)] = &[
    ("folder", b"", true),
    ("folder/data.bin", &[0, 255, 1, 10], false),
    ("text.txt", b"hello", false),
    ("empty", b"", false),
    ("é.txt", b"unicode", false),
];
#[test]
fn rar5_and_relaxed_rar4_read_and_refuse_volumes_encryption() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let c = Control::default();
    let expected = [
        ("folder/data.bin", &[0u8, 255, 1, 10][..]),
        ("text.txt", b"hello"),
        ("empty", b""),
        // macOS libarchive stores RAR5 UTF-8 names decomposed (NFD).
        ("e\u{301}.txt", b"unicode"),
    ];
    let path = tmp.path().join("five.rar");
    let valid = rar5(SAMPLE, 0, 0, &[]);
    fs::write(&path, &valid)?;
    check_roundtrip(&path, &expected)?;
    assert_eq!(archive::Browser::load(&path, &c)?.entries().len(), 5);
    assert!(!archive::writable_format(&path));
    // Solid archive flag is fine for libarchive.
    fs::write(&path, rar5(SAMPLE, 4, 0, &[]))?;
    assert_eq!(archive::Browser::load(&path, &c)?.entries().len(), 5);
    let crypt = [vint(1), vint(0), vint(0), vec![15], vec![0; 32]].concat();
    let crypt = [vint(crypt.len() as u64), crypt].concat();
    // Redirection record (type 5): Unix symlink to "target".
    let link = [vint(5), vint(1), vint(0), vint(6), b"target".to_vec()].concat();
    let link = [vint(link.len() as u64), link].concat();
    for (bad, message) in [
        (rar5(SAMPLE, 1, 0, &[]), "volumes"),
        (rar5(SAMPLE, 0, 8, &[]), "volumes"),
        (rar5(SAMPLE, 0, 0x10, &[]), "volumes"),
        (rar5(SAMPLE, 0, 0, &crypt), "Versleutelde"),
        (rar5(SAMPLE, 0, 0, &link), "links"),
    ] {
        fs::write(&path, &bad)?;
        let error = archive::Browser::load(&path, &c).err().unwrap().to_string();
        assert!(error.contains(message), "{error}");
    }
    for index in [9, 20, valid.len() - 3] {
        let mut bad = valid.clone();
        bad[index] ^= 1;
        fs::write(&path, &bad)?;
        assert!(archive::Browser::load(&path, &c).is_err(), "{index}");
    }
    for length in [8, 20, valid.len() / 2] {
        fs::write(&path, &valid[..length])?;
        assert!(archive::Browser::load(&path, &c).is_err(), "{length}");
    }
    fs::write(&path, rar5(&[("../escape", b"x", false)], 0, 0, &[]))?;
    assert!(archive::Browser::load(&path, &c).is_err());
    // RAR4: a missing end header is accepted; solid (libarchive 3.7.4 cannot) and encryption
    // are refused with a clear message.
    let four = tmp.path().join("four.rar");
    let mut plain = fixture(&[("safe", b"payload", false)]);
    plain.truncate(plain.len() - 7);
    fs::write(&four, &plain)?;
    check_roundtrip(&four, &[("safe", b"payload")])?;
    let end = 20 + u16::from_le_bytes([plain[25], plain[26]]) as usize;
    for (flags, message) in [(0x8010u16, "Solid"), (0x8004, "Versleutelde")] {
        let mut bad = plain.clone();
        bad[23..25].copy_from_slice(&flags.to_le_bytes());
        let crc = (crc32fast::hash(&bad[22..end]) as u16).to_le_bytes();
        bad[20..22].copy_from_slice(&crc);
        fs::write(&four, &bad)?;
        let error = archive::Browser::load(&four, &c).err().unwrap().to_string();
        assert!(error.contains(message), "{error}");
    }
    Ok(())
}

fn run(program: &str, args: &[&str], dir: &Path) -> io::Result<()> {
    let output = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()?;
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
/// Uncompressed single-folder CAB (cross-checked with libarchive and 7zz).
fn cab(files: &[(&str, &[u8])]) -> Vec<u8> {
    let blob: Vec<u8> = files.iter().flat_map(|(_, d)| d.iter().copied()).collect();
    let mut entries = vec![];
    let mut offset = 0u32;
    for (name, data) in files {
        entries.extend((data.len() as u32).to_le_bytes());
        entries.extend(offset.to_le_bytes());
        entries.extend([0, 0, 0x21, 0x58, 0, 0, 0x20, 0]); // folder 0, DOS date, archive attribute
        entries.extend(name.as_bytes());
        entries.push(0);
        offset += data.len() as u32;
    }
    let data_start = 44 + entries.len() as u32;
    let total = data_start + 8 + blob.len() as u32;
    let mut out = b"MSCF".to_vec();
    for value in [0, total, 0, 44, 0] {
        out.extend(value.to_le_bytes());
    }
    out.extend([3, 1]);
    for value in [1u16, files.len() as u16, 0, 0, 0] {
        out.extend(value.to_le_bytes());
    }
    out.extend(data_start.to_le_bytes());
    out.extend([1, 0, 0, 0]); // one CFDATA block, no compression
    out.extend(entries);
    out.extend(0u32.to_le_bytes()); // checksum 0 = not computed
    out.extend((blob.len() as u16).to_le_bytes());
    out.extend((blob.len() as u16).to_le_bytes());
    out.extend(blob);
    out
}
/// Level-0 `-lh0-` (store) LHA (cross-checked with libarchive and 7zz).
fn lha(files: &[(&str, &[u8])]) -> Vec<u8> {
    let crc16 = |data: &[u8]| {
        let mut crc = 0u16;
        for byte in data {
            crc ^= u16::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xa001
                } else {
                    crc >> 1
                };
            }
        }
        crc
    };
    let mut out = vec![];
    for (name, data) in files {
        let mut body = b"-lh0-".to_vec();
        body.extend((data.len() as u32).to_le_bytes());
        body.extend((data.len() as u32).to_le_bytes());
        body.extend(0x58210000u32.to_le_bytes());
        body.extend([0x20, 0, name.len() as u8]);
        body.extend(name.as_bytes());
        body.extend(crc16(data).to_le_bytes());
        out.push(body.len() as u8);
        out.push(body.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
        out.extend(body);
        out.extend(*data);
    }
    out.push(0);
    out
}
#[test]
fn archives_larger_than_32_mib_open_and_extract() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("src");
    fs::create_dir(&source)?;
    // 40 MiB of incompressible bytes, so the archives themselves exceed the old 32 MiB limit.
    let mut state = 0x9e3779b97f4a7c15u64;
    let big: Vec<u8> = (0..40 * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    fs::write(source.join("big.bin"), &big)?;
    fs::write(source.join("small.txt"), b"klein")?;
    for (name, args) in [("big.iso", &["--format", "iso9660"][..]), ("big.cpio", &["--format", "newc"]), ("big.tar", &[][..]), ("big.zip", &["--format", "zip", "--options", "zip:compression=store"])] {
        let out = tmp.path().join(name);
        run("/usr/bin/tar", &[&["-c"], args, &["-f", out.to_str().unwrap(), "big.bin", "small.txt"]].concat(), &source)?;
        assert!(fs::metadata(&out)?.len() > 32 * 1024 * 1024, "{name}");
        let c = Control::default();
        let browser = archive::Browser::load(&out, &c)?;
        let small = browser.entries().into_iter().find(|e| e.path == Path::new("small.txt")).expect("small.txt").clone();
        let crate::tools::View::Text(text) = archive::preview(&browser.source, &small, &c)? else { panic!() };
        assert!(text.contains("klein"), "{name}");
        if rar_archive_supported(&out) {
            // Full extraction (no 32 MiB preview limit) must reproduce the 40 MiB member exactly.
            check_roundtrip(&out, &[("small.txt", b"klein")])?;
            let extracted = PathBuf::from(format!("{}.out", out.display())).join("big.bin");
            assert!(fs::read(extracted)? == big, "{name}");
        }
    }
    // 7z (store, via 7-Zip when installed): read from a private snapshot instead of memory.
    let seven = Path::new("/opt/homebrew/bin/7zz");
    if seven.exists() {
        let out = tmp.path().join("big.7z");
        run(seven.to_str().unwrap(), &["a", "-mx0", "-bd", out.to_str().unwrap(), "big.bin", "small.txt"], &source)?;
        assert!(fs::metadata(&out)?.len() > 32 * 1024 * 1024);
        let c = Control::default();
        let browser = archive::Browser::load(&out, &c)?;
        assert_eq!(browser.entries().len(), 2);
        let target = tmp.path().join("big7.out");
        crate::work::run(crate::work::Work::SevenExtract(out.clone(), target.clone()), &[], &c)?;
        assert!(fs::read(target.join("big.bin"))? == big);
    }
    Ok(())
}
fn rar_archive_supported(path: &Path) -> bool {
    super::supported(path)
}
#[test]
fn libarchive_formats_and_compressed_streams_read_only() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let source = root.join("src");
    fs::create_dir_all(source.join("d"))?;
    fs::write(source.join("a.txt"), b"hello")?;
    fs::write(source.join("d/b.bin"), [0u8, 255, 1])?;
    // Non-ASCII name: must survive libarchive without a locale warning (Finder has no LANG).
    fs::write(source.join("d/é.txt"), b"accent")?;
    let tree = [("a.txt", &b"hello"[..]), ("d/b.bin", &[0u8, 255, 1][..])];
    for (name, args) in [
        ("t.iso", &["--format", "iso9660"][..]),
        ("t.xar", &["--format", "xar"]),
        ("t.pkg", &["--format", "xar"]),
        ("t.cpio", &["--format", "cpio"]),
        ("n.cpio", &["--format", "newc"]),
        ("t.tbz", &["-j"]),
        ("t.tar.bz2", &["-j"]),
        ("t.txz", &["-J"]),
        ("t.tar.xz", &["-J"]),
    ] {
        let out = root.join(name);
        let out = out.to_str().unwrap();
        run(
            "/usr/bin/tar",
            &[&["-c"], args, &["-f", out, "a.txt", "d"]].concat(),
            &source,
        )?;
        check_roundtrip(Path::new(out), &tree)?;
        assert_eq!(
            fs::read(Path::new(&format!("{out}.out")).join("d/é.txt"))?,
            b"accent",
            "{name}"
        );
    }
    for (name, flag) in [
        ("a.txt.gz", "-z"),
        ("a.txt.bz2", "-j"),
        ("a.txt.xz", "-J"),
        ("a.txt.lzma", "--lzma"),
    ] {
        let out = root.join(name);
        let out = out.to_str().unwrap();
        run(
            "/usr/bin/tar",
            &["-c", "--format", "raw", flag, "-f", out, "a.txt"],
            &source,
        )?;
        check_roundtrip(Path::new(out), &[("a.txt", b"hello")])?;
    }
    let cab_path = root.join("t.cab");
    fs::write(
        &cab_path,
        cab(&[("d\\b.bin", &[0, 255, 1]), ("a.txt", b"hello")]),
    )?;
    check_roundtrip(&cab_path, &tree)?;
    for name in ["t.lzh", "t.lha"] {
        let path = root.join(name);
        fs::write(
            &path,
            lha(&[("d\\b.bin", &[0, 255, 1]), ("a.txt", b"hello")]),
        )?;
        check_roundtrip(&path, &tree)?;
    }
    let c = Control::default();
    // Content must match the extension: no mtree/other libarchive formats behind a known name.
    let mtree = b"#mtree\n./leak type=file contents=/usr/share/dict/words\n";
    for name in [
        "evil.cpio",
        "evil.iso",
        "evil.xar",
        "evil.rar",
        "evil.lzh",
        "evil.gz",
    ] {
        fs::write(root.join(name), mtree)?;
        assert!(
            archive::Browser::load(&root.join(name), &c).is_err(),
            "{name}"
        );
    }
    run(
        "/usr/bin/tar",
        &[
            "-c",
            "--format",
            "raw",
            "-j",
            "-f",
            "../evil.tbz",
            "../evil.cpio",
        ],
        &source,
    )?;
    assert!(archive::Browser::load(&root.join("evil.tbz"), &c).is_err());
    fs::copy(root.join("t.xar"), root.join("xar.iso"))?;
    assert!(archive::Browser::load(&root.join("xar.iso"), &c).is_err());
    let mut corrupt = fs::read(root.join("a.txt.gz"))?;
    let index = corrupt.len() - 6;
    corrupt[index] ^= 1;
    fs::write(root.join("corrupt.gz"), corrupt)?;
    assert!(archive::Browser::load(&root.join("corrupt.gz"), &c).is_err());
    for (name, supported, writable) in [
        ("x.tar.gz", true, true),
        ("x.tgz", true, true),
        ("x.tar.bz2", true, false),
        ("x.iso", true, false),
        ("x.zst", false, false),
        ("x.tar.zst", false, false),
        ("x.tzst", false, false),
        ("x.arj", false, false),
        ("x.ace", false, false),
    ] {
        assert_eq!(archive::supported(Path::new(name)), supported, "{name}");
        assert_eq!(
            archive::writable_format(Path::new(name)),
            writable,
            "{name}"
        );
    }
    Ok(())
}
