//! Total Commander cm_Split / cm_Combine: `stam.001`, `stam.002`, ... plus a TC-compatible `stam.CRC`.
use crate::{
    files,
    operations::{self as ops, Control, error},
};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub const MAX_PARTS: u64 = 9999;
const CHUNK: usize = 256 * 1024;

/// Common TC presets (label, bytes).
pub fn preset_sizes() -> &'static [(&'static str, u64)] {
    &[
        ("1,44 MB (diskette)", 1_457_664),
        ("100 MiB", 100 * 1024 * 1024),
        ("650 MB (cd)", 650 * 1024 * 1024),
        ("700 MB (cd)", 700 * 1024 * 1024),
        ("4095 MiB (FAT32)", 4095 * 1024 * 1024),
        ("4,7 GB (dvd)", 4_700_000_000),
    ]
}

/// A preset label, or a number with optional unit (K/M/G, with or without B/iB; all binary).
pub fn parse_size(text: &str) -> io::Result<u64> {
    let text = text.trim();
    if let Some((_, bytes)) = preset_sizes().iter().find(|(label, _)| *label == text) {
        return Ok(*bytes);
    }
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.replace(',', ".").parse().map_err(|_| io::Error::other("Ongeldige grootte"))?;
    let factor = match unit.trim().to_ascii_lowercase().trim_end_matches('b').trim_end_matches('i') {
        "" => 1u64,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        _ => return Err(io::Error::other("Eenheid moet B, KiB, MiB of GiB zijn")),
    };
    let bytes = (number * factor as f64) as u64;
    if bytes == 0 {
        return Err(io::Error::other("Deelgrootte moet groter dan 0 zijn"));
    }
    Ok(bytes)
}

/// Opens a regular file without following a final symlink.
pub(crate) fn open_regular(path: &Path) -> io::Result<(fs::File, fs::Metadata)> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(error(format!("Geen gewoon bestand: {}", path.display())));
    }
    Ok((file, meta))
}

/// Refuses any existing entry (also dangling links) and protected destinations.
pub(crate) fn free_target(path: &Path, protected: &[PathBuf]) -> io::Result<()> {
    files::writable(path, protected)?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Bestaat al: {}", path.display()),
        )),
    }
}

pub(crate) fn temp_in(destination: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::NamedTempFile::new_in(destination.parent().ok_or_else(|| error("Geen doelmap"))?)
}

/// Syncs and publishes a temp file without ever replacing an existing entry.
pub(crate) fn publish(temp: tempfile::NamedTempFile, destination: &Path) -> io::Result<()> {
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(())
}

fn part_name(stem: &str, number: u64, width: usize) -> String {
    format!("{stem}.{number:0width$}")
}

fn split_names(source: &Path) -> io::Result<(String, String)> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| error("Bronnaam is geen geldige UTF-8"))?;
    let stem = source.file_stem().and_then(|n| n.to_str()).unwrap_or(name);
    Ok((name.to_string(), stem.to_string()))
}

pub fn split(
    source: &Path,
    destination_dir: &Path,
    part_size: u64,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    if part_size == 0 {
        return Err(error("Deelgrootte moet groter dan 0 bytes zijn"));
    }
    let (name, stem) = split_names(source)?;
    let (mut file, before) = open_regular(source)?;
    let size = before.len();
    // A 0-byte file still yields one empty part so combine has a starting point.
    let count = size.div_ceil(part_size).max(1);
    if count > MAX_PARTS {
        return Err(error(format!(
            "{count} delen nodig; maximaal {MAX_PARTS}. Kies een grotere deelgrootte"
        )));
    }
    let width = if count > 999 { 4 } else { 3 };
    let parts: Vec<PathBuf> = (1..=count)
        .map(|n| destination_dir.join(part_name(&stem, n, width)))
        .collect();
    let crc_path = destination_dir.join(format!("{stem}.CRC"));
    for path in parts.iter().chain([&crc_path]) {
        free_target(path, protected)?;
    }
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0; CHUNK];
    let mut published = Vec::new();
    let result = (|| -> io::Result<()> {
        for path in &parts {
            c.status(format!("Splitsen: {}", path.display()));
            let mut temp = temp_in(path)?;
            let mut input = (&mut file).take(part_size);
            loop {
                c.check()?;
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                temp.write_all(&buf[..n])?;
                c.bytes.fetch_add(n as u64, Ordering::Relaxed);
            }
            c.check()?;
            publish(temp, path)?;
            published.push(path.clone());
            c.items.fetch_add(1, Ordering::Relaxed);
        }
        let mut rest = [0u8; 1];
        if file.read(&mut rest)? != 0
            || ops::file_version(&before) != ops::file_version(&file.metadata()?)
        {
            return Err(error(
                "Bron gewijzigd tijdens splitsen; CRC-bestand niet geschreven",
            ));
        }
        let mut temp = temp_in(&crc_path)?;
        write!(
            temp,
            "filename={name}\r\nsize={size}\r\ncrc32={:08X}\r\n",
            hasher.clone().finalize()
        )?;
        publish(temp, &crc_path)
    })();
    if let Err(e) = result {
        // Published parts are ours (no-clobber) but are left in place, as Control::check promises.
        if !published.is_empty() {
            c.record(format!(
                "Splitsen afgebroken; {} reeds geschreven deel(en) blijven staan, eerste: {}",
                published.len(),
                published[0].display()
            ));
        }
        return Err(e);
    }
    Ok(format!(
        "{name} gesplitst in {count} delen van maximaal {part_size} bytes ({size} bytes totaal, CRC32 {:08X}); controlebestand {}",
        hasher.finalize(),
        crc_path.display()
    ))
}

struct CrcInfo {
    filename: Option<String>,
    size: Option<u64>,
    crc32: Option<u32>,
}

fn read_crc_file(path: &Path) -> io::Result<CrcInfo> {
    let (file, meta) = open_regular(path)?;
    if meta.len() > 64 * 1024 {
        return Err(error("CRC-bestand groter dan 64 KiB"));
    }
    let mut bytes = Vec::new();
    file.take(64 * 1024).read_to_end(&mut bytes)?;
    // Lossy: TC may write the name in a legacy code page; size/crc32 are ASCII either way.
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let mut info = CrcInfo {
        filename: None,
        size: None,
        crc32: None,
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let bad = || error(format!("Ongeldige regel in CRC-bestand: {line}"));
        match key.trim().to_ascii_lowercase().as_str() {
            "filename" => info.filename = Some(value.to_string()),
            "size" => info.size = Some(value.parse().map_err(|_| bad())?),
            "crc32" => info.crc32 = Some(u32::from_str_radix(value, 16).map_err(|_| bad())?),
            _ => {}
        }
    }
    Ok(info)
}

/// `first_part` may be any part (`x.001`, `x.007`); parts are always collected from number 1.
/// `destination` is the output file, or an existing directory to receive the original name.
pub fn combine(
    first_part: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    c.check()?;
    let directory = first_part
        .parent()
        .ok_or_else(|| error("Ongeldig deelpad"))?;
    let given = first_part
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| error("Deelnaam is geen geldige UTF-8"))?;
    let (stem, digits) = given
        .rsplit_once('.')
        .filter(|(_, d)| d.len() >= 3 && d.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| error("Geen deelbestand: verwacht een naam als bestand.001"))?;
    let width = digits.len();
    let mut parts = Vec::new();
    let mut total = 0u64;
    for number in 1..=MAX_PARTS {
        c.check()?;
        let path = directory.join(part_name(stem, number, width));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
            Ok(m) if !m.is_file() => {
                return Err(error(format!(
                    "Deel is geen gewoon bestand: {}",
                    path.display()
                )));
            }
            Ok(m) => total += m.len(),
        }
        parts.push(path);
    }
    if parts.is_empty() {
        return Err(error(format!(
            "Deel 1 ontbreekt: {}",
            directory.join(part_name(stem, 1, width)).display()
        )));
    }
    if parts.len() as u64 == MAX_PARTS
        && directory
            .join(part_name(stem, MAX_PARTS + 1, width))
            .exists()
    {
        return Err(error(format!(
            "Meer dan {MAX_PARTS} delen worden niet ondersteund"
        )));
    }
    // A later-numbered sibling after the first gap means a part is missing.
    let prefix = format!("{stem}.");
    for entry in fs::read_dir(directory)? {
        let name = entry?.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix))
            .filter(|d| d.len() == width && d.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|d| d.parse::<u64>().ok())
        else {
            continue;
        };
        if number > parts.len() as u64 {
            return Err(error(format!(
                "Deel {} ontbreekt (deel {number} bestaat wel); niets samengevoegd",
                part_name(stem, parts.len() as u64 + 1, width)
            )));
        }
    }
    let crc_path = ["CRC", "crc"]
        .iter()
        .map(|ext| directory.join(format!("{stem}.{ext}")))
        .find(|p| p.is_file());
    let info = crc_path.as_deref().map(read_crc_file).transpose()?;
    let destination = if destination.is_dir() {
        let fallback = stem.to_string();
        let name = info
            .as_ref()
            .and_then(|i| i.filename.as_deref())
            .map(|n| crate::codec::sanitize(n, &fallback))
            .unwrap_or(fallback);
        destination.join(name)
    } else {
        destination.to_path_buf()
    };
    if let Some(expected) = info.as_ref().and_then(|i| i.size)
        && expected != total
    {
        return Err(error(format!(
            "Totale grootte {total} bytes wijkt af van {expected} bytes in CRC-bestand; ontbreekt er een deel? Niets samengevoegd"
        )));
    }
    free_target(&destination, protected)?;
    let mut temp = temp_in(&destination)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut written = 0u64;
    let mut buf = vec![0; CHUNK];
    for path in &parts {
        c.status(format!("Samenvoegen: {}", path.display()));
        let (mut file, meta) = open_regular(path)?;
        let mut input = (&mut file).take(meta.len().saturating_add(1));
        loop {
            c.check()?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            temp.write_all(&buf[..n])?;
            written += n as u64;
            c.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        c.items.fetch_add(1, Ordering::Relaxed);
    }
    let crc = hasher.finalize();
    if written != total {
        return Err(error(
            "Delen gewijzigd tijdens samenvoegen; niets gepubliceerd",
        ));
    }
    let verified = match &info {
        Some(info) => {
            if info.size.is_some_and(|s| s != written) || info.crc32.is_some_and(|x| x != crc) {
                return Err(error(format!(
                    "CRC-controle mislukt (berekend {written} bytes, CRC32 {crc:08X}); resultaat niet gepubliceerd"
                )));
            }
            info.crc32.is_some()
        }
        None => false,
    };
    c.check()?;
    publish(temp, &destination)?;
    Ok(format!(
        "{} delen samengevoegd tot {} ({written} bytes, CRC32 {crc:08X}); {}",
        parts.len(),
        destination.display(),
        if verified {
            "CRC gecontroleerd en correct"
        } else {
            "geen CRC-bestand gevonden, niet gecontroleerd"
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("100 MiB").unwrap(), 100 << 20);
        assert_eq!(parse_size("1,5k").unwrap(), 1536);
        assert_eq!(parse_size("4,7 GB (dvd)").unwrap(), 4_700_000_000);
        assert!(parse_size("0").is_err() && parse_size("5 parsecs").is_err());
    }

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn roundtrip(len: usize, part: u64, expected_parts: usize) -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let (src, parts, out) = (root.join("src"), root.join("parts"), root.join("out"));
        for d in [&src, &parts, &out] {
            fs::create_dir(d)?;
        }
        let source = src.join("archief.zip");
        fs::write(&source, data(len))?;
        let c = Control::default();
        let report = split(&source, &parts, part, &[], &c)?;
        assert!(report.contains("gesplitst"), "{report}");
        let mut names: Vec<_> = fs::read_dir(&parts)?
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), expected_parts + 1, "{names:?}");
        assert_eq!(names[0], "archief.001");
        assert!(names.contains(&"archief.CRC".to_string()));
        let crc = fs::read_to_string(parts.join("archief.CRC"))?;
        assert_eq!(
            crc,
            format!(
                "filename=archief.zip\r\nsize={len}\r\ncrc32={:08X}\r\n",
                crc32fast::hash(&data(len))
            )
        );
        // Combine from a later part and into a directory: original name from the CRC file.
        let last = parts.join(format!("archief.{expected_parts:03}"));
        let report = combine(&last, &out, &[], &c)?;
        assert!(report.contains("correct"), "{report}");
        assert_eq!(fs::read(out.join("archief.zip"))?, data(len));
        Ok(())
    }

    #[test]
    fn roundtrips_including_exact_multiple_and_empty_file() -> io::Result<()> {
        roundtrip(10_000, 3_000, 4)?;
        roundtrip(9_000, 3_000, 3)?;
        roundtrip(0, 3_000, 1)?;
        roundtrip(600_000, 1_000_000, 1)?;
        Ok(())
    }

    #[test]
    fn crc_check_value_and_presets() {
        assert_eq!(crc32fast::hash(b"123456789"), 0xCBF4_3926);
        assert!(preset_sizes().iter().any(|(_, s)| *s == 4095 * 1024 * 1024));
    }

    #[test]
    fn refuses_mismatch_missing_parts_clobber_and_limits() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let source = root.join("data.bin");
        fs::write(&source, data(1000))?;
        let c = Control::default();
        let parts = root.join("p");
        fs::create_dir(&parts)?;
        assert!(split(&source, &parts, 0, &[], &c).is_err());
        let big = root.join("groot.bin");
        fs::write(&big, data(10_000))?;
        assert!(
            split(&big, &parts, 1, &[], &c)
                .unwrap_err()
                .to_string()
                .contains("9999")
        );
        assert_eq!(fs::read_dir(&parts)?.count(), 0);
        split(&source, &parts, 1, &[], &c)?; // 1000 parts → 4 digits
        assert!(parts.join("data.0001").exists() && parts.join("data.1000").exists());
        combine(&parts.join("data.0500"), &root.join("vier.bin"), &[], &c)?;
        assert_eq!(fs::read(root.join("vier.bin"))?, data(1000));
        fs::remove_dir_all(&parts)?;
        fs::create_dir(&parts)?;
        // Existing target: nothing written.
        fs::write(parts.join("data.003"), b"blijft")?;
        let error = split(&source, &parts, 300, &[], &c).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(!parts.join("data.001").exists());
        assert_eq!(fs::read(parts.join("data.003"))?, b"blijft");
        fs::remove_file(parts.join("data.003"))?;
        assert!(split(&source, &parts, 300, std::slice::from_ref(&root), &c).is_err());
        split(&source, &parts, 300, &[], &c)?;
        // Corrupted part: CRC mismatch refused, nothing published.
        let first = parts.join("data.001");
        let good = fs::read(&first)?;
        let mut bad = good.clone();
        bad[5] ^= 1;
        fs::write(&first, &bad)?;
        let out = root.join("uit.bin");
        assert!(
            combine(&first, &out, &[], &c)
                .unwrap_err()
                .to_string()
                .contains("CRC")
        );
        assert!(!out.exists());
        fs::write(&first, &good)?;
        // Missing middle part.
        let third = parts.join("data.003");
        let saved = fs::read(&third)?;
        fs::remove_file(&third)?;
        assert!(
            combine(&first, &out, &[], &c)
                .unwrap_err()
                .to_string()
                .contains("ontbreekt")
        );
        fs::write(&third, saved)?;
        // Missing last part with CRC file: size mismatch.
        let fourth = parts.join("data.004");
        let saved = fs::read(&fourth)?;
        fs::remove_file(&fourth)?;
        assert!(combine(&first, &out, &[], &c).is_err());
        fs::write(&fourth, saved)?;
        // No clobber of an existing destination.
        fs::write(&out, b"bestaat")?;
        assert_eq!(
            combine(&first, &out, &[], &c).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&out)?, b"bestaat");
        fs::remove_file(&out)?;
        // Without CRC file it still combines, unverified.
        fs::remove_file(parts.join("data.CRC"))?;
        assert!(combine(&first, &out, &[], &c)?.contains("niet gecontroleerd"));
        assert_eq!(fs::read(&out)?, data(1000));
        assert!(combine(&source, &root.join("x"), &[], &c).is_err());
        // Cancellation leaves no output.
        let c = Control::default();
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(combine(&first, &root.join("geannuleerd"), &[], &c).is_err());
        assert!(!root.join("geannuleerd").exists());
        Ok(())
    }
}
