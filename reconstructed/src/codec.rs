//! Total Commander cm_Encode / cm_Decode: MIME (base64), UUE, XXE and BinHex 4.0 (decode only).
use crate::{
    operations::{self as ops, Control, error},
    split::{free_target, open_regular, publish, temp_in},
};
use std::{
    collections::BTreeSet,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub const LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Mime,
    Uue,
    Xxe,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mime => "b64",
            Self::Uue => "uue",
            Self::Xxe => "xxe",
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const XX: &[u8; 64] = b"+-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const HQX: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
// Like macOS uuencode: value 0 is written as '`', not ' '.
const UU: [u8; 64] = {
    let mut t = [0u8; 64];
    let mut i = 0;
    while i < 64 {
        t[i] = if i == 0 { b'`' } else { i as u8 + 32 };
        i += 1;
    }
    t
};

fn uu_value(c: u8) -> Option<u8> {
    (32..=96).contains(&c).then(|| (c - 32) & 63)
}

fn lookup(table: &[u8; 64], c: u8) -> Option<u8> {
    table.iter().position(|&t| t == c).map(|i| i as u8)
}

/// 3 bytes → 4 six-bit characters; a final partial group is zero-padded (no '=').
fn pack(input: &[u8], table: &[u8; 64], out: &mut Vec<u8>) {
    for group in input.chunks(3) {
        let b = [
            group[0],
            *group.get(1).unwrap_or(&0),
            *group.get(2).unwrap_or(&0),
        ];
        let v = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        out.extend((0..4).map(|i| table[(v >> (18 - 6 * i) & 63) as usize]));
    }
}

/// Six-bit characters → bytes; trailing partial bits are dropped.
fn unpack(chars: &[u8], value: impl Fn(u8) -> Option<u8>) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(chars.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in chars {
        acc = acc << 6 | u32::from(value(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn base64_encode(input: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    pack(input, B64, out);
    let pad = (3 - input.len() % 3) % 3;
    out.truncate(out.len() - pad);
    out.extend(std::iter::repeat_n(b'=', pad));
    debug_assert_eq!((out.len() - start) % 4, 0);
}

/// Strict alphabet; whitespace ignored; '=' only as trailing padding.
fn base64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let chars: Vec<u8> = text
        .iter()
        .copied()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let end = chars.iter().position(|&c| c == b'=').unwrap_or(chars.len());
    if chars[end..].iter().any(|&c| c != b'=') || end % 4 == 1 || chars.len() - end > 2 {
        return None;
    }
    unpack(&chars[..end], |c| lookup(B64, c))
}

/// Basename only, no control characters, never empty, '.' or '..'.
pub fn sanitize(name: &str, fallback: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let mut clean = clean.trim().to_string();
    while clean.len() > 255 {
        clean.pop();
    }
    if clean.is_empty() || clean == "." || clean == ".." {
        fallback.to_string()
    } else {
        clean
    }
}

fn source_stem(source: &Path) -> String {
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned());
    sanitize(stem.as_deref().unwrap_or(""), "gedecodeerd")
}

fn read_limited(path: &Path, c: &Control) -> io::Result<Vec<u8>> {
    let (file, meta) = open_regular(path)?;
    if meta.len() > LIMIT {
        return Err(error("Invoer groter dan 512 MiB"));
    }
    let mut input = file.take(LIMIT + 1);
    let mut data = Vec::with_capacity(meta.len() as usize);
    let mut buf = vec![0; 256 * 1024];
    loop {
        c.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        c.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    if data.len() as u64 > LIMIT {
        return Err(error("Invoer groter dan 512 MiB"));
    }
    Ok(data)
}

pub fn encode(
    source: &Path,
    destination_dir: &Path,
    format: Format,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<PathBuf> {
    c.check()?;
    let name = sanitize(
        &source
            .file_name()
            .ok_or_else(|| error("Ongeldige bronnaam"))?
            .to_string_lossy(),
        "bestand",
    );
    let destination =
        destination_dir.join(format!("{}.{}", source_stem(source), format.extension()));
    let (mut file, before) = open_regular(source)?;
    if before.len() > LIMIT {
        return Err(error("Invoer groter dan 512 MiB"));
    }
    free_target(&destination, protected)?;
    let mut temp = temp_in(&destination)?;
    let mut out = Vec::new();
    match format {
        Format::Mime => {
            let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
            write!(
                out,
                "MIME-Version: 1.0\nContent-Type: application/octet-stream; name=\"{quoted}\"\nContent-Transfer-Encoding: base64\nContent-Disposition: attachment; filename=\"{quoted}\"\n\n"
            )?;
        }
        Format::Uue | Format::Xxe => writeln!(out, "begin 644 {name}")?,
    }
    // 855 = lcm(57, 45): every chunk ends on a base64 (57 bytes) and uu/xx (45 bytes) line.
    let mut buf = vec![0; 855 * 300];
    let mut total = 0u64;
    loop {
        c.check()?;
        let mut n = 0;
        while n < buf.len() {
            let read = file.read(&mut buf[n..])?;
            if read == 0 {
                break;
            }
            n += read;
        }
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > LIMIT {
            return Err(error("Invoer groter dan 512 MiB"));
        }
        let (width, table) = match format {
            Format::Mime => (57, B64),
            Format::Uue => (45, &UU),
            Format::Xxe => (45, XX),
        };
        for line in buf[..n].chunks(width) {
            if format == Format::Mime {
                base64_encode(line, &mut out);
            } else {
                out.push(table[line.len()]);
                pack(line, table, &mut out);
            }
            out.push(b'\n');
        }
        temp.write_all(&out)?;
        out.clear();
        c.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    match format {
        Format::Mime => {}
        Format::Uue => out.extend_from_slice(b"`\nend\n"),
        Format::Xxe => out.extend_from_slice(b"+\nend\n"),
    }
    temp.write_all(&out)?;
    if total != before.len() || ops::file_version(&before) != ops::file_version(&file.metadata()?) {
        return Err(error("Bron gewijzigd tijdens coderen; niets gepubliceerd"));
    }
    c.check()?;
    publish(temp, &destination)?;
    c.items.fetch_add(1, Ordering::Relaxed);
    c.record(format!(
        "Gecodeerd: {} → {}",
        source.display(),
        destination.display()
    ));
    Ok(destination)
}

fn lines(data: &[u8]) -> Vec<&[u8]> {
    data.split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .collect()
}

/// One uu/xx body; `None` if any line disagrees with its length character.
fn decode_uu_lines(body: &[&[u8]], value: &dyn Fn(u8) -> Option<u8>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for line in body {
        let Some((&first, rest)) = line.split_first() else {
            continue;
        };
        let n = value(first)? as usize;
        if n == 0 {
            break;
        }
        let needed = n.div_ceil(3) * 4;
        let mut bytes = unpack(rest.get(..needed)?, value)?;
        bytes.truncate(n);
        out.extend(bytes);
    }
    Some(out)
}

/// All `begin MODE name` / `begin-base64 MODE name` blocks.
fn decode_begin_blocks(
    all: &[&[u8]],
    prefer_xx: bool,
    c: &Control,
) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    let mut i = 0;
    while i < all.len() {
        c.check()?;
        let line = String::from_utf8_lossy(all[i]);
        let (base64, rest) = if let Some(r) = line.strip_prefix("begin-base64 ") {
            (true, r)
        } else if let Some(r) = line.strip_prefix("begin ") {
            (false, r)
        } else {
            i += 1;
            continue;
        };
        let Some((_mode, name)) = rest
            .split_once(' ')
            .filter(|(m, _)| !m.is_empty() && m.bytes().all(|b| (b'0'..=b'7').contains(&b)))
        else {
            i += 1;
            continue;
        };
        let terminator: &[u8] = if base64 { b"====" } else { b"end" };
        let end = all[i + 1..]
            .iter()
            .position(|l| l.trim_ascii_end() == terminator)
            .map(|p| i + 1 + p)
            .ok_or_else(|| {
                error(format!(
                    "Blok '{}' heeft geen afsluitende regel",
                    line.trim()
                ))
            })?;
        let body = &all[i + 1..end];
        let data = if base64 {
            base64_decode(&body.concat())
        } else {
            let uu = |c| uu_value(c);
            let xx = |c| lookup(XX, c);
            let (first, second): (&dyn Fn(u8) -> Option<u8>, &dyn Fn(u8) -> Option<u8>) =
                if prefer_xx { (&xx, &uu) } else { (&uu, &xx) };
            decode_uu_lines(body, first).or_else(|| decode_uu_lines(body, second))
        }
        .ok_or_else(|| {
            error(format!(
                "Ongeldige gecodeerde gegevens in blok '{}'",
                line.trim()
            ))
        })?;
        files.push((name.to_string(), data));
        i = end + 1;
    }
    Ok(files)
}

/// Quote-aware `key=value` parameter from a header value such as `attachment; filename="a;b"`.
fn header_param(value: &str, key: &str) -> Option<String> {
    let mut parts = Vec::new();
    let (mut current, mut quoted, mut escaped) = (String::new(), false, false);
    for ch in value.chars() {
        match ch {
            _ if escaped => {
                current.push(ch);
                escaped = false;
            }
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => parts.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    parts.push(current);
    parts.iter().find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().to_string())
    })
}

fn is_header(line: &[u8]) -> bool {
    let Some(colon) = line.iter().position(|&b| b == b':') else {
        return false;
    };
    colon > 0
        && line[..colon]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

/// Base64 MIME parts (single message or multipart); filename from Content-Disposition or Content-Type.
fn decode_mime(all: &[&[u8]], c: &Control) -> io::Result<Vec<(Option<String>, Vec<u8>)>> {
    let mut files = Vec::new();
    let mut i = 0;
    while i < all.len() {
        c.check()?;
        if !is_header(all[i]) {
            i += 1;
            continue;
        }
        let mut headers: Vec<String> = Vec::new();
        while i < all.len() && !all[i].is_empty() {
            let text = String::from_utf8_lossy(all[i]).into_owned();
            match headers.last_mut() {
                Some(last) if text.starts_with([' ', '\t']) => last.push_str(&text),
                _ => headers.push(text),
            }
            i += 1;
        }
        let get = |name: &str| {
            headers.iter().find_map(|h| {
                let (k, v) = h.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case(name)
                    .then(|| v.trim().to_string())
            })
        };
        if !get("Content-Transfer-Encoding").is_some_and(|v| v.eq_ignore_ascii_case("base64")) {
            continue;
        }
        let filename = get("Content-Disposition")
            .and_then(|v| header_param(&v, "filename"))
            .or_else(|| get("Content-Type").and_then(|v| header_param(&v, "name")));
        i = (i + 1).min(all.len());
        let start = i;
        while i < all.len() && !all[i].trim_ascii().is_empty() && !all[i].starts_with(b"--") {
            i += 1;
        }
        let data = base64_decode(&all[start..i].concat())
            .ok_or_else(|| error("Ongeldige base64-gegevens in MIME-deel"))?;
        files.push((filename, data));
    }
    Ok(files)
}

fn crc16(data: &[u8]) -> u16 {
    // CRC-16/XMODEM (CCITT polynomial 0x1021, init 0), as used by BinHex 4.0.
    data.iter().fold(0u16, |mut crc, &b| {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                crc << 1 ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// BinHex 4.0 data fork. shortcut: the resource fork and Finder type/creator are dropped; write
/// them to `..namedfork/rsrc` if users need classic Mac files.
fn decode_binhex(data: &[u8], c: &Control) -> io::Result<(String, Vec<u8>, usize)> {
    let bad = |what: &str| error(format!("BinHex: {what}"));
    let marker = b"(This file must be converted with BinHex";
    let at = data
        .windows(marker.len())
        .position(|w| w == marker)
        .ok_or_else(|| bad("geen kop"))?;
    let after = &data[at..];
    let close = after
        .iter()
        .position(|&b| b == b')')
        .ok_or_else(|| bad("onvolledige kop"))?;
    let after = &after[close + 1..];
    let start = after
        .iter()
        .position(|&b| b == b':')
        .ok_or_else(|| bad("geen begin-':'"))?
        + 1;
    let len = after[start..]
        .iter()
        .position(|&b| b == b':')
        .ok_or_else(|| bad("geen eind-':'"))?;
    c.check()?;
    let chars: Vec<u8> = after[start..start + len]
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let packed = unpack(&chars, |b| lookup(HQX, b)).ok_or_else(|| bad("ongeldig teken"))?;
    // RLE90: 0x90 0x00 is a literal 0x90; 0x90 n repeats the previous byte to n copies in total.
    let mut raw = Vec::with_capacity(packed.len());
    let mut i = 0;
    while i < packed.len() {
        if packed[i] == 0x90 {
            let n = *packed.get(i + 1).ok_or_else(|| bad("afgebroken RLE"))?;
            if n == 0 {
                raw.push(0x90);
            } else {
                let previous = *raw.last().ok_or_else(|| bad("RLE zonder vorige byte"))?;
                raw.extend(std::iter::repeat_n(previous, n as usize - 1));
            }
            i += 2;
        } else {
            raw.push(packed[i]);
            i += 1;
        }
        if raw.len() as u64 > LIMIT {
            return Err(bad("uitvoer groter dan 512 MiB"));
        }
        if i % (1 << 20) == 0 {
            c.check()?;
        }
    }
    let short = || bad("afgebroken gegevens");
    let name_len = *raw.first().ok_or_else(short)? as usize;
    let header_end = 1 + name_len + 1 + 4 + 4 + 2 + 4 + 4;
    let header = raw.get(..header_end + 2).ok_or_else(short)?;
    let be32 = |o: usize| u32::from_be_bytes(header[o..o + 4].try_into().unwrap()) as usize;
    let be16 = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]);
    if crc16(&header[..header_end]) != be16(&header[header_end..]) {
        return Err(bad("CRC van de kop klopt niet"));
    }
    let name = String::from_utf8_lossy(&header[1..1 + name_len]).into_owned();
    let (dlen, rlen) = (be32(header_end - 8), be32(header_end - 4));
    let fork = raw
        .get(header_end + 2..header_end + 2 + dlen + 2)
        .ok_or_else(short)?;
    if crc16(&fork[..dlen]) != be16(&fork[dlen..]) {
        return Err(bad("CRC van de datafork klopt niet"));
    }
    let rstart = header_end + 2 + dlen + 2;
    let rsrc = raw.get(rstart..rstart + rlen + 2).ok_or_else(short)?;
    if crc16(&rsrc[..rlen]) != be16(&rsrc[rlen..]) {
        return Err(bad("CRC van de resourcefork klopt niet"));
    }
    Ok((name, fork[..dlen].to_vec(), rlen))
}

/// Auto-detects BinHex 4.0, uu/xx/begin-base64 blocks, MIME base64 parts or a plain base64 file.
/// Every target is checked before the first file is written; nothing is ever overwritten.
pub fn decode(
    source: &Path,
    destination_dir: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<Vec<PathBuf>> {
    c.check()?;
    let data = read_limited(source, c)?;
    let fallback = source_stem(source);
    let all = lines(&data);
    let mut decoded: Vec<(String, Vec<u8>)> = Vec::new();
    if data.windows(9).any(|w| w == b"(This fil") && data.windows(6).any(|w| w == b"BinHex") {
        let (name, bytes, rsrc) = decode_binhex(&data, c)?;
        if rsrc > 0 {
            c.record(format!(
                "BinHex: resourcefork van {rsrc} bytes niet geschreven (alleen datafork)"
            ));
        }
        decoded.push((sanitize(&name, &fallback), bytes));
    } else {
        let prefer_xx = source
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xxe"));
        for (name, bytes) in decode_begin_blocks(&all, prefer_xx, c)? {
            decoded.push((sanitize(&name, &fallback), bytes));
        }
        if decoded.is_empty() {
            for (index, (name, bytes)) in decode_mime(&all, c)?.into_iter().enumerate() {
                let numbered = if index == 0 {
                    fallback.clone()
                } else {
                    format!("{fallback}.{}", index + 1)
                };
                decoded.push((sanitize(name.as_deref().unwrap_or(""), &numbered), bytes));
            }
        }
        if decoded.is_empty()
            && let Some(bytes) = base64_decode(&data).filter(|_| !data.trim_ascii().is_empty())
        {
            decoded.push((fallback.clone(), bytes));
        }
    }
    if decoded.is_empty() {
        return Err(error(
            "Geen herkend MIME-, UUE-, XXE- of BinHex-formaat gevonden",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut targets = Vec::new();
    for (name, _) in &decoded {
        if !seen.insert(name.to_lowercase()) {
            return Err(error(format!(
                "Dubbele bestandsnaam in invoer: {name}; niets geschreven"
            )));
        }
        let target = destination_dir.join(name);
        free_target(&target, protected)?;
        targets.push(target);
    }
    for ((_, bytes), target) in decoded.iter().zip(&targets) {
        c.check()?;
        let mut temp = temp_in(target)?;
        temp.write_all(bytes)?;
        publish(temp, target)?;
        c.items.fetch_add(1, Ordering::Relaxed);
        c.record(format!("Gedecodeerd: {}", target.display()));
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    fn sample() -> Vec<u8> {
        let mut data: Vec<u8> = (0..=255u8).collect();
        data.extend(b"Hallo wereld \xF0\x9F\xA6\x80\n".repeat(20));
        data.extend([0x90, 0x90, 0, 0, 0, 0, 0x90]);
        data
    }

    fn dirs() -> io::Result<(tempfile::TempDir, PathBuf, PathBuf)> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let (src, out) = (root.join("bron"), root.join("uit"));
        fs::create_dir(&src)?;
        fs::create_dir(&out)?;
        Ok((temp, src, out))
    }

    #[test]
    fn roundtrip_every_format_and_size() -> io::Result<()> {
        let c = Control::default();
        for format in [Format::Mime, Format::Uue, Format::Xxe] {
            for len in [0, 1, 2, 3, 44, 45, 46, 57, 58, 855 * 300 + 7] {
                let (_t, src, out) = dirs()?;
                let source = src.join("data.bin");
                let bytes: Vec<u8> = sample().into_iter().cycle().take(len).collect();
                fs::write(&source, &bytes)?;
                let encoded = encode(&source, &src, format, &[], &c)?;
                assert_eq!(encoded, src.join(format!("data.{}", format.extension())));
                assert!(
                    fs::read(&encoded)?
                        .split(|&b| b == b'\n')
                        .all(|l| l.len() <= 76)
                );
                assert_eq!(
                    encode(&source, &src, format, &[], &c).unwrap_err().kind(),
                    io::ErrorKind::AlreadyExists
                );
                let decoded = decode(&encoded, &out, &[], &c)?;
                assert_eq!(decoded, vec![out.join("data.bin")], "{format:?} {len}");
                assert_eq!(fs::read(&decoded[0])?, bytes, "{format:?} {len}");
                // Refuses to overwrite on a second decode.
                assert_eq!(
                    decode(&encoded, &out, &[], &c).unwrap_err().kind(),
                    io::ErrorKind::AlreadyExists
                );
            }
        }
        Ok(())
    }

    #[test]
    fn interoperates_with_macos_uuencode_and_base64() -> io::Result<()> {
        let c = Control::default();
        let (_t, src, out) = dirs()?;
        let source = src.join("tekst.bin");
        fs::write(&source, sample())?;
        // Ours → uudecode.
        let uue = encode(&source, &src, Format::Uue, &[], &c)?;
        let system = Command::new("/usr/bin/uudecode")
            .arg("-p")
            .arg(&uue)
            .output()?;
        assert!(system.status.success());
        assert_eq!(system.stdout, sample());
        // uuencode (classic and -m) → ours.
        for (flag, name) in [(None, "klassiek.bin"), (Some("-m"), "basis64.bin")] {
            let mut cmd = Command::new("/usr/bin/uuencode");
            if let Some(flag) = flag {
                cmd.arg(flag);
            }
            let encoded = cmd.arg(&source).arg(name).output()?;
            assert!(encoded.status.success());
            let file = src.join(format!("{name}.uu"));
            fs::write(&file, encoded.stdout)?;
            assert_eq!(decode(&file, &out, &[], &c)?, vec![out.join(name)]);
            assert_eq!(fs::read(out.join(name))?, sample());
        }
        // base64 binary → ours (plain, unwrapped base64; name from the source stem).
        let plain = Command::new("/usr/bin/base64")
            .arg("-i")
            .arg(&source)
            .output()?;
        let file = src.join("los.txt");
        fs::write(&file, plain.stdout)?;
        assert_eq!(decode(&file, &out, &[], &c)?, vec![out.join("los")]);
        assert_eq!(fs::read(out.join("los"))?, sample());
        // Our MIME body → base64 -D.
        let mime = fs::read(encode(&source, &src, Format::Mime, &[], &c)?)?;
        let text = String::from_utf8(mime).unwrap();
        let (headers, body) = text.split_once("\n\n").unwrap();
        assert!(headers.contains("Content-Type: application/octet-stream; name=\"tekst.bin\""));
        let body_file = src.join("body");
        fs::write(&body_file, body)?;
        let system = Command::new("/usr/bin/base64")
            .arg("-D")
            .arg("-i")
            .arg(&body_file)
            .output()?;
        assert!(system.status.success());
        assert_eq!(system.stdout, sample());
        Ok(())
    }

    #[test]
    fn binhex_reference_sample_and_crc() -> io::Result<()> {
        assert_eq!(crc16(b"123456789"), 0x31C3);
        // Generated by Python 3.9 `binhex.binhex` (reference implementation with RLE90 and CRCs).
        let hqx = b"(This file must be converted with BinHex 4.0)\r:\"QKT,R4iG!!rN!J!N!89!*!%mQjKBT!!N!\"MN!`!!AKjHLjk!!!:\r";
        let expected = b"ab\x90\x90cccccccccccc\x00\x01xyz";
        let c = Control::default();
        let (_t, src, out) = dirs()?;
        let file = src.join("voorbeeld.hqx");
        fs::write(&file, hqx)?;
        assert_eq!(decode(&file, &out, &[], &c)?, vec![out.join("hi.txt")]);
        assert_eq!(fs::read(out.join("hi.txt"))?, expected);
        // A flipped data bit fails the data-fork CRC.
        let mut broken = hqx.to_vec();
        let at = broken.iter().rposition(|&b| b == b'm').unwrap();
        broken[at] = b'l';
        fs::write(&file, &broken)?;
        fs::remove_file(out.join("hi.txt"))?;
        let error = decode(&file, &out, &[], &c).unwrap_err().to_string();
        assert!(error.contains("CRC"), "{error}");
        assert!(!out.join("hi.txt").exists());
        Ok(())
    }

    #[test]
    fn mime_multipart_names_and_malicious_filenames() -> io::Result<()> {
        assert_eq!(sanitize("../../etc/passwd", "x"), "passwd");
        assert_eq!(sanitize("C:\\Windows\\evil.exe", "x"), "evil.exe");
        assert_eq!(sanitize("a\nb\x1b[31m.txt", "x"), "ab[31m.txt");
        for bad in ["", "..", ".", "/", "dir/..", " \t "] {
            assert_eq!(sanitize(bad, "reserve"), "reserve");
        }
        let c = Control::default();
        let (_t, src, out) = dirs()?;
        let mail = "From: a@b\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"XX\"\r\n\r\n--XX\r\nContent-Type: text/plain\r\n\r\nHallo\r\n--XX\r\nContent-Type: application/octet-stream;\r\n name=\"wordt-genegeerd\"\r\nContent-Disposition: attachment;\r\n\tfilename=\"../../a;b.txt\"\r\nContent-Transfer-Encoding: BASE64\r\n\r\nSGFs\r\nbG8=\r\n--XX\r\nContent-Type: application/octet-stream; name=\"..\"\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n--XX--\r\n";
        let file = src.join("post.eml");
        fs::write(&file, mail)?;
        assert_eq!(
            decode(&file, &out, &[], &c)?,
            vec![out.join("a;b.txt"), out.join("post.2")]
        );
        assert_eq!(fs::read(out.join("a;b.txt"))?, b"Hallo");
        assert_eq!(fs::read(out.join("post.2"))?, [0, 1, 2]);
        // uue with a path in its name lands as a basename in the destination.
        let uue = src.join("pad.uue");
        fs::write(&uue, "begin 644 /tmp/../../evil\n#86)C\n`\nend\n")?;
        assert_eq!(decode(&uue, &out, &[], &c)?, vec![out.join("evil")]);
        assert_eq!(fs::read(out.join("evil"))?, b"abc");
        // Hand-derived xxencode vector: "abc" → length '1', then 24,22,9,35 → "MK7X".
        let xxe = src.join("hand.xxe");
        fs::write(&xxe, "begin 644 hand\n1MK7X\n+\nend\n")?;
        assert_eq!(decode(&xxe, &out, &[], &c)?, vec![out.join("hand")]);
        assert_eq!(fs::read(out.join("hand"))?, b"abc");
        // A header block that runs to EOF must not panic.
        let eof = src.join("eof.eml");
        fs::write(&eof, "Content-Transfer-Encoding: base64")?;
        assert_eq!(decode(&eof, &out, &[], &c)?, vec![out.join("eof")]);
        assert_eq!(fs::read(out.join("eof"))?, b"");
        // Duplicate names and protected destinations write nothing.
        let dup = src.join("dubbel.uue");
        fs::write(
            &dup,
            "begin 644 x\n#86)C\n`\nend\nbegin 644 X\n#86)C\n`\nend\n",
        )?;
        assert!(decode(&dup, &out, &[], &c).is_err());
        assert!(!out.join("x").exists());
        assert!(decode(&uue, &src, std::slice::from_ref(&src), &c).is_err());
        // Garbage and truncated input are refused.
        let junk = src.join("junk.txt");
        fs::write(&junk, "dit is geen gecodeerd bestand!")?;
        assert!(decode(&junk, &out, &[], &c).is_err());
        fs::write(&junk, "begin 644 kapot\nM86)C\n")?;
        assert!(decode(&junk, &out, &[], &c).is_err());
        let cancelled = Control::default();
        cancelled.cancelled.store(true, Ordering::Relaxed);
        assert!(decode(&uue, &src, &[], &cancelled).is_err());
        Ok(())
    }
}
