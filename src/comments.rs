//! `descript.ion` file comments as used by Total Commander (cm_EditComment, comment column).
use crate::{files, operations::error};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "descript.ion";
const LIMIT: u64 = 1024 * 1024;

fn parse_line(line: &str) -> Option<(String, String)> {
    let line = line.trim_end_matches('\r');
    if let Some(rest) = line.strip_prefix('"') {
        let (name, comment) = rest.split_once('"')?;
        return Some((name.to_string(), comment.trim_start().to_string()));
    }
    let (name, comment) = line.split_once(' ')?;
    Some((name.to_string(), comment.to_string()))
}

/// Comments keyed by lowercase file name (TC matches names case-insensitively).
pub fn load(directory: &Path) -> BTreeMap<String, String> {
    let path = directory.join(FILE);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return BTreeMap::new();
    };
    if !meta.is_file() || meta.len() > LIMIT {
        return BTreeMap::new();
    }
    let Ok(bytes) = fs::read(&path) else {
        return BTreeMap::new();
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(parse_line)
        .map(|(name, comment)| (name.to_lowercase(), comment))
        .collect()
}

/// Set or (with an empty comment) remove the comment of `file`, rewriting descript.ion atomically.
pub fn set(file: &Path, comment: &str, protected: &[PathBuf]) -> io::Result<PathBuf> {
    if comment.contains(['\n', '\r']) {
        return Err(error("Commentaar moet op één regel staan"));
    }
    let directory = file
        .parent()
        .ok_or_else(|| error("Bestand heeft geen map"))?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| error("Bestandsnaam moet UTF-8 zijn"))?;
    if name.contains('"') {
        return Err(error("Namen met aanhalingstekens kunnen geen commentaar krijgen"));
    }
    let target = directory.join(FILE);
    files::writable(&target, protected)?;
    let mut lines = Vec::new();
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if !meta.is_file() || meta.len() > LIMIT {
            return Err(error("descript.ion is geen gewoon bestand of groter dan 1 MiB"));
        }
        let bytes = fs::read(&target)?;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        for line in String::from_utf8_lossy(bytes).lines() {
            match parse_line(line) {
                Some((other, _)) if other.eq_ignore_ascii_case(name) => {}
                _ if line.trim().is_empty() => {}
                _ => lines.push(line.trim_end_matches('\r').to_string()),
            }
        }
    }
    if !comment.is_empty() {
        lines.push(if name.contains(' ') {
            format!("\"{name}\" {comment}")
        } else {
            format!("{name} {comment}")
        });
    }
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    for line in &lines {
        writeln!(temp, "{line}")?;
    }
    temp.as_file().sync_all()?;
    if lines.is_empty() {
        drop(temp);
        if target.exists() {
            trash::delete(&target).map_err(|e| error(e.to_string()))?;
        }
    } else {
        temp.persist(&target).map_err(|e| e.error)?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn set_replace_and_quoted_names_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.txt");
        let b = temp.path().join("met spatie.txt");
        fs::write(&a, "").unwrap();
        fs::write(&b, "").unwrap();
        fs::write(temp.path().join(FILE), "\u{feff}other.txt blijft\r\n").unwrap();
        set(&a, "eerste", &[]).unwrap();
        set(&a, "tweede", &[]).unwrap();
        set(&b, "quoted", &[]).unwrap();
        let comments = load(temp.path());
        assert_eq!(comments["a.txt"], "tweede");
        assert_eq!(comments["met spatie.txt"], "quoted");
        assert_eq!(comments["other.txt"], "blijft");
        set(&a, "", &[]).unwrap();
        assert!(!load(temp.path()).contains_key("a.txt"));
        assert!(set(&a, "twee\nregels", &[]).is_err());
        assert!(set(&a, "x", &[temp.path().canonicalize().unwrap()]).is_err());
    }
}
