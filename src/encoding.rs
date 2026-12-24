//! Text encodings for the viewer (TC Lister: ANSI/OEM/UTF-8/UTF-16) and for
//! ZIP entry names without the UTF-8 flag (cm_ChangeArchiveEncoding; the ZIP
//! spec defaults such names to CP437). Decoding only; tables generated from
//! macOS iconv. Undefined Windows-1252 bytes map to the C1 control (WHATWG).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Latin1,
    Windows1252,
    Cp437,
    Cp850,
    MacRoman,
}

pub const ALL: &[Encoding] = &[
    Encoding::Utf8,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::Latin1,
    Encoding::Windows1252,
    Encoding::Cp437,
    Encoding::Cp850,
    Encoding::MacRoman,
];

/// Single-byte code pages offered for ZIP names without the UTF-8 flag (UTF-16 cannot hold `/`).
pub const ZIP_NAME_CHOICES: &[Encoding] = &[Encoding::Cp437, Encoding::Cp850, Encoding::Windows1252, Encoding::Latin1, Encoding::MacRoman];

/// Index into [`ZIP_NAME_CHOICES`]; process-wide so listing and extraction always agree.
static ZIP_NAMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_zip_names(index: usize) {
    ZIP_NAMES.store(index.min(ZIP_NAME_CHOICES.len() - 1), std::sync::atomic::Ordering::Relaxed);
}

/// A ZIP member name: valid UTF-8 as is (flagged, ASCII or unflagged UTF-8), otherwise the chosen code page.
pub fn zip_name(raw: &[u8]) -> String {
    zip_name_with(raw, ZIP_NAME_CHOICES[ZIP_NAMES.load(std::sync::atomic::Ordering::Relaxed)])
}

/// C1 controls (Latin-1/Windows-1252 0x80–0x9F) become U+FFFD, so the name check does not reject the archive.
pub fn zip_name_with(raw: &[u8], encoding: Encoding) -> String {
    match std::str::from_utf8(raw) {
        Ok(text) => text.to_owned(),
        Err(_) => decode(raw, encoding).chars().map(|c| if ('\u{80}'..='\u{9f}').contains(&c) { '\u{fffd}' } else { c }).collect(),
    }
}

pub fn label(encoding: Encoding) -> &'static str {
    match encoding {
        Encoding::Utf8 => "UTF-8",
        Encoding::Utf16Le => "UTF-16 LE",
        Encoding::Utf16Be => "UTF-16 BE",
        Encoding::Latin1 => "ISO-8859-1 (Latin-1)",
        Encoding::Windows1252 => "Windows-1252 (ANSI)",
        Encoding::Cp437 => "CP437 (DOS/OEM, VS)",
        Encoding::Cp850 => "CP850 (DOS/OEM, West-Europa)",
        Encoding::MacRoman => "Mac OS Roman",
    }
}

/// BOM first, then valid UTF-8, else Windows-1252. A multibyte character cut
/// off at the end of a truncated preview still counts as UTF-8 when the valid
/// part already contains non-ASCII text.
pub fn detect(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        return Encoding::Utf8;
    }
    if bytes.starts_with(&[0xff, 0xfe]) {
        return Encoding::Utf16Le;
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return Encoding::Utf16Be;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => Encoding::Utf8,
        Err(e) if e.error_len().is_none() && !bytes[..e.valid_up_to()].is_ascii() => Encoding::Utf8,
        Err(_) => Encoding::Windows1252,
    }
}

/// Lossy decode; a matching BOM is stripped, invalid sequences become U+FFFD.
pub fn decode(bytes: &[u8], encoding: Encoding) -> String {
    let table = match encoding {
        Encoding::Utf8 => {
            let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
            return String::from_utf8_lossy(bytes).into_owned();
        }
        Encoding::Utf16Le => return utf16(bytes, true),
        Encoding::Utf16Be => return utf16(bytes, false),
        Encoding::Latin1 => return bytes.iter().map(|&b| b as char).collect(),
        Encoding::Windows1252 => &WINDOWS_1252,
        Encoding::Cp437 => &CP437,
        Encoding::Cp850 => &CP850,
        Encoding::MacRoman => &MAC_ROMAN,
    };
    bytes
        .iter()
        .map(|&b| {
            if b < 0x80 {
                b as char
            } else {
                table[b as usize - 0x80]
            }
        })
        .collect()
}

fn utf16(bytes: &[u8], little: bool) -> String {
    let bom: &[u8] = if little { &[0xff, 0xfe] } else { &[0xfe, 0xff] };
    let bytes = bytes.strip_prefix(bom).unwrap_or(bytes);
    let (pairs, rest) = bytes.as_chunks::<2>();
    let units = pairs.iter().map(|&p| {
        if little {
            u16::from_le_bytes(p)
        } else {
            u16::from_be_bytes(p)
        }
    });
    let mut text: String = char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if !rest.is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

// Bytes 0x80..=0xFF; 0x00..=0x7F is ASCII in every table.
const CP437: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{00a0}',
];
const CP850: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', 'ø', '£', 'Ø', '×', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '®', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', 'Á', 'Â', 'À', '©',
    '╣', '║', '╗', '╝', '¢', '¥', '┐', '└', '┴', '┬', '├', '─', '┼', 'ã', 'Ã', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '¤', 'ð', 'Ð', 'Ê', 'Ë', 'È', 'ı', 'Í', 'Î', 'Ï', '┘', '┌', '█', '▄', '¦', 'Ì',
    '▀', 'Ó', 'ß', 'Ô', 'Ò', 'õ', 'Õ', 'µ', 'þ', 'Þ', 'Ú', 'Û', 'Ù', 'ý', 'Ý', '¯', '´',
    '\u{00ad}', '±', '‗', '¾', '¶', '§', '÷', '¸', '°', '¨', '·', '¹', '³', '²', '■', '\u{00a0}',
];
const MAC_ROMAN: [char; 128] = [
    'Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', 'ê', 'ë', 'í',
    'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú', 'ù', 'û', 'ü', '†', '°', '¢', '£', '§', '•',
    '¶', 'ß', '®', '©', '™', '´', '¨', '≠', 'Æ', 'Ø', '∞', '±', '≤', '≥', '¥', 'µ', '∂', '∑', '∏',
    'π', '∫', 'ª', 'º', 'Ω', 'æ', 'ø', '¿', '¡', '¬', '√', 'ƒ', '≈', '∆', '«', '»', '…',
    '\u{00a0}', 'À', 'Ã', 'Õ', 'Œ', 'œ', '–', '—', '“', '”', '‘', '’', '÷', '◊', 'ÿ', 'Ÿ', '⁄',
    '€', '‹', '›', '\u{fb01}', '\u{fb02}', '‡', '·', '‚', '„', '‰', 'Â', 'Ê', 'Á', 'Ë', 'È', 'Í',
    'Î', 'Ï', 'Ì', 'Ó', 'Ô', '\u{f8ff}', 'Ò', 'Ú', 'Û', 'Ù', 'ı', 'ˆ', '˜', '¯', '˘', '˙', '˚',
    '¸', '˝', '˛', 'ˇ',
];
const WINDOWS_1252: [char; 128] = [
    '€', '\u{0081}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{008d}', 'Ž',
    '\u{008f}', '\u{0090}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{009d}',
    'ž', 'Ÿ', '\u{00a0}', '¡', '¢', '£', '¤', '¥', '¦', '§', '¨', '©', 'ª', '«', '¬', '\u{00ad}',
    '®', '¯', '°', '±', '²', '³', '´', 'µ', '¶', '·', '¸', '¹', 'º', '»', '¼', '½', '¾', '¿', 'À',
    'Á', 'Â', 'Ã', 'Ä', 'Å', 'Æ', 'Ç', 'È', 'É', 'Ê', 'Ë', 'Ì', 'Í', 'Î', 'Ï', 'Ð', 'Ñ', 'Ò', 'Ó',
    'Ô', 'Õ', 'Ö', '×', 'Ø', 'Ù', 'Ú', 'Û', 'Ü', 'Ý', 'Þ', 'ß', 'à', 'á', 'â', 'ã', 'ä', 'å', 'æ',
    'ç', 'è', 'é', 'ê', 'ë', 'ì', 'í', 'î', 'ï', 'ð', 'ñ', 'ò', 'ó', 'ô', 'õ', 'ö', '÷', 'ø', 'ù',
    'ú', 'û', 'ü', 'ý', 'þ', 'ÿ',
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_known_characters() {
        assert_eq!(decode(&[0x81, 0xc9, 0xe1], Encoding::Cp437), "ü╔ß");
        assert_eq!(decode(&[0x9b, 0xd5], Encoding::Cp850), "øı");
        assert_eq!(
            decode(&[0x8a, 0xdb, 0xf0], Encoding::MacRoman),
            "ä€\u{f8ff}"
        );
        assert_eq!(
            decode(&[0x80, 0x81, 0xe9], Encoding::Windows1252),
            "€\u{81}é"
        );
        assert_eq!(decode(&[0x80, 0xe9], Encoding::Latin1), "\u{80}é");
        assert_eq!(decode(b"abc", Encoding::Cp437), "abc");
        assert_eq!(ALL.len(), 8);
        assert!(ALL.iter().all(|&e| !label(e).is_empty()));
    }

    #[test]
    fn detection_and_utf() {
        let le = [0xff, 0xfe, b'A', 0, 0xac, 0x20];
        assert_eq!(detect(&le), Encoding::Utf16Le);
        assert_eq!(decode(&le, Encoding::Utf16Le), "A€");
        let be = [0xfe, 0xff, 0, b'A', 0x20];
        assert_eq!(detect(&be), Encoding::Utf16Be);
        assert_eq!(decode(&be, Encoding::Utf16Be), "A\u{fffd}");
        assert_eq!(detect(&[0xef, 0xbb, 0xbf, b'x']), Encoding::Utf8);
        assert_eq!(decode(&[0xef, 0xbb, 0xbf, b'x'], Encoding::Utf8), "x");
        assert_eq!(detect("héé".as_bytes()), Encoding::Utf8);
        // Cut-off multibyte tail after real UTF-8 stays UTF-8; a lone ANSI é does not.
        assert_eq!(detect(&"éé".as_bytes()[..3]), Encoding::Utf8);
        assert_eq!(detect(b"caf\xe9"), Encoding::Windows1252);
        assert_eq!(detect(&[b'c', 0xe9, b'!']), Encoding::Windows1252);
        assert_eq!(decode(&[b'c', 0xe9, b'!'], Encoding::Utf8), "c\u{fffd}!");
    }
}
