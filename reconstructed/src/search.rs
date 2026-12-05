use crate::operations::{self as ops, Control, error};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Pattern {
    #[default]
    Literal,
    Wildcard,
    Regex,
}

#[derive(Clone, Default)]
pub struct Options {
    pub content_regex: bool,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub after: Option<SystemTime>,
    pub before: Option<SystemTime>,
    /// Also search member names (and contents) inside supported archives.
    pub archives: bool,
}

pub fn date(value: &str, end_exclusive: bool) -> io::Result<Option<SystemTime>> {
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() != 10
        || !value.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return Err(error("Datum moet YYYY-MM-DD zijn (UTC)"));
    }
    let value = std::ffi::CString::new(value)?;
    // Native UTC conversion avoids timezone/DST ambiguity; reject normalized invalid dates.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::strptime(value.as_ptr(), c"%Y-%m-%d".as_ptr(), &mut tm) }.is_null() {
        return Err(error("Ongeldige datum"));
    }
    let expected = (tm.tm_year, tm.tm_mon, tm.tm_mday);
    let seconds = unsafe { libc::timegm(&mut tm) };
    if seconds == -1 || expected != (tm.tm_year, tm.tm_mon, tm.tm_mday) {
        return Err(error("Ongeldige kalenderdatum"));
    }
    let seconds = seconds + if end_exclusive { 86400 } else { 0 };
    let date = if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))
    };
    date.map(Some).ok_or_else(|| error("Datum buiten bereik"))
}

pub fn name_matcher(name: &str, pattern: Pattern) -> io::Result<regex::Regex> {
    let expression = match pattern {
        Pattern::Literal => regex::escape(name),
        Pattern::Regex => name.to_owned(),
        Pattern::Wildcard => {
            let mut expression = String::from("(?s:\\A");
            for ch in name.chars() {
                match ch {
                    '*' => expression.push_str(".*"),
                    '?' => expression.push('.'),
                    _ => expression.push_str(&regex::escape(&ch.to_string())),
                }
            }
            expression.push_str("\\z)");
            expression
        }
    };
    regex::RegexBuilder::new(&expression)
        .case_insensitive(pattern != Pattern::Regex)
        .size_limit(1024 * 1024)
        .dfa_size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|e| error(format!("Ongeldige/te complexe regex: {e}")))
}

fn content_matches(
    path: &Path,
    matcher: &regex::bytes::Regex,
    needle_length: usize,
    whole: bool,
    c: &Control,
) -> io::Result<Option<bool>> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(error("Inhoud zoeken vereist gewone bestanden"));
    }
    const LIMIT: u64 = 16 * 1024 * 1024;
    if whole && before.len() > LIMIT {
        return Ok(None);
    }
    let mut input = (&file).take(before.len().saturating_add(1));
    let mut buffer = vec![0; 256 * 1024 + needle_length];
    let mut keep = 0;
    let mut all = Vec::new();
    let matched = loop {
        c.check()?;
        let n = input.read(&mut buffer[keep..])?;
        c.bytes.fetch_add(n as u64, Ordering::Relaxed);
        if n == 0 {
            break whole && matcher.is_match(&all);
        }
        let end = keep + n;
        if whole {
            all.extend_from_slice(&buffer[..end]);
            if all.len() as u64 > LIMIT {
                return Err(error("Bestand groeide tijdens regexzoeken"));
            }
        } else {
            if matcher.is_match(&buffer[..end]) {
                break true;
            }
            keep = needle_length.saturating_sub(1).min(end);
            buffer.copy_within(end - keep..end, 0);
        }
    };
    c.check()?;
    if ops::file_version(&before) != ops::file_version(&file.metadata()?) {
        return Err(error(
            "Bestand gewijzigd tijdens inhoudszoeken; probeer opnieuw",
        ));
    }
    Ok(Some(matched))
}

pub fn run(
    root: &Path,
    name: &str,
    pattern: Pattern,
    content: &str,
    options: &Options,
    c: &Control,
) -> io::Result<(String, Vec<PathBuf>)> {
    if !root.is_absolute() {
        return Err(error("Zoekmap moet absoluut zijn"));
    }
    if name.chars().count() > 256 || content.len() > 4096 {
        return Err(error(
            "Zoeknaam maximaal 256 codepoints; inhoudspatroon maximaal 4096 bytes",
        ));
    }
    if matches!((options.min_size, options.max_size), (Some(a), Some(b)) if a > b)
        || matches!((options.after, options.before), (Some(a), Some(b)) if a >= b)
    {
        return Err(error("Ongeldig grootte-/datumbereik"));
    }
    let names = name_matcher(name, pattern)?;
    let contents = regex::bytes::RegexBuilder::new(&if options.content_regex {
        content.to_owned()
    } else {
        regex::escape(content)
    })
    .size_limit(1024 * 1024)
    .dfa_size_limit(2 * 1024 * 1024)
    .build()
    .map_err(|e| error(format!("Ongeldige/te complexe inhoudsregex: {e}")))?;
    let mut paths = Vec::new();
    let mut skipped = 0;
    let mut members: Vec<String> = Vec::new();
    let mut unreadable = 0;
    for path in ops::walk(root, c)? {
        c.check()?;
        c.status(format!("Zoeken: {}", path.display()));
        c.items.fetch_add(1, Ordering::Relaxed);
        if options.archives && crate::archive::supported(&path) && fs::symlink_metadata(&path)?.is_file() {
            match archive_hits(&path, &names, name.is_empty(), &contents, content, options, &mut skipped, c) {
                Ok(hits) if !hits.is_empty() => {
                    members.extend(hits.iter().map(|m| format!("{} → {m}", path.display())));
                    if !paths.contains(&path) {
                        paths.push(path.clone());
                    }
                }
                Ok(_) => {}
                Err(e) if c.check().is_err() => return Err(e),
                Err(_) => unreadable += 1,
            }
            if members.len() >= 10_000 {
                break;
            }
        }
        if !name.is_empty()
            && !names.is_match(&path.file_name().unwrap_or_default().to_string_lossy())
        {
            continue;
        }
        let meta = fs::symlink_metadata(&path)?;
        if (options.min_size.is_some() || options.max_size.is_some())
            && (!meta.is_file()
                || options.min_size.is_some_and(|min| meta.len() < min)
                || options.max_size.is_some_and(|max| meta.len() > max))
        {
            continue;
        }
        if options.after.is_some() || options.before.is_some() {
            let modified = meta.modified()?;
            if options.after.is_some_and(|min| modified < min)
                || options.before.is_some_and(|max| modified >= max)
            {
                continue;
            }
        }
        if !content.is_empty() {
            if !meta.is_file() {
                continue;
            }
            match content_matches(&path, &contents, content.len(), options.content_regex, c)? {
                Some(true) => {}
                Some(false) => continue,
                None => {
                    skipped += 1;
                    continue;
                }
            }
        }
        if !paths.contains(&path) {
            paths.push(path);
        }
        if paths.len() == 10_000 {
            break;
        }
    }
    let archive_report = if options.archives {
        format!(
            "\n\nIn archieven: {} treffers{}; {} archieven niet leesbaar (versleuteld/niet ondersteund/te groot). Datumfilters gelden niet voor archiefleden.\n{}",
            members.len(),
            if members.len() >= 10_000 { " (afgekapt op 10.000)" } else { "" },
            unreadable,
            members.join("\n")
        )
    } else {
        String::new()
    };
    Ok((
        format!(
            "{} resultaten (maximaal 10.000). Grootte: gewone bestanden, bytes inclusief grenzen; wijzigingsdatum: UTC. Letterlijke naam/wildcards zijn hoofdletterongevoelig; regex standaard hoofdlettergevoelig, gebruik (?i) indien gewenst. Inhoud is standaard letterlijk/hoofdlettergevoelig. {} bestanden NIET op regexinhoud onderzocht wegens de limiet van 16 MiB. Geen globale snapshot; links worden niet gevolgd.",
            paths.len(),
            skipped
        ) + &archive_report,
        paths,
    ))
}

/// Matching member paths inside one archive. Encrypted or >16 MiB members count as skipped for content.
#[allow(clippy::too_many_arguments)]
fn archive_hits(
    path: &Path,
    names: &regex::Regex,
    any_name: bool,
    contents: &regex::bytes::Regex,
    content: &str,
    options: &Options,
    skipped: &mut usize,
    c: &Control,
) -> io::Result<Vec<String>> {
    let browser = crate::archive::Browser::load(path, c)?;
    if options.after.is_some() || options.before.is_some() {
        return Ok(vec![]);
    }
    let mut candidates = vec![];
    for entry in browser.entries() {
        c.check()?;
        if entry.directory
            || !(any_name || names.is_match(&entry.path.file_name().unwrap_or_default().to_string_lossy()))
            || options.min_size.is_some_and(|min| entry.size < min)
            || options.max_size.is_some_and(|max| entry.size > max)
        {
            continue;
        }
        candidates.push(entry);
    }
    if content.is_empty() {
        return Ok(candidates.iter().map(|e| e.path.display().to_string()).collect());
    }
    let (readable, unreadable): (Vec<_>, Vec<_>) = candidates.into_iter().partition(|e| !e.encrypted && e.size <= 16 * 1024 * 1024);
    *skipped += unreadable.len();
    // Every read of a non-ZIP archive converts the whole file; skip content search in very large ones.
    if !readable.is_empty() && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && fs::metadata(path)?.len() > 1 << 30 {
        *skipped += readable.len();
        return Ok(vec![]);
    }
    let (_temporary, files) = crate::archive::materialize_many(&browser.source, &readable, c)?;
    let mut hits = vec![];
    for (entry, file) in readable.iter().zip(files) {
        match content_matches(&file, contents, content.len(), options.content_regex, c)? {
            Some(true) => hits.push(entry.path.display().to_string()),
            Some(false) => {}
            None => *skipped += 1,
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regex_size_dates_and_large_content_are_explicit() -> io::Result<()> {
        assert!(date("2023-02-29", false).is_err());
        assert!(date("2024-13-01", false).is_err());
        assert!(date("2024-1-01", false).is_err());
        assert_eq!(date("1970-01-01", false)?, Some(UNIX_EPOCH));
        let day = date("2024-02-29", false)?.unwrap();
        assert_eq!(
            date("2024-02-29", true)?
                .unwrap()
                .duration_since(day)
                .unwrap(),
            Duration::from_secs(86400)
        );
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("A.TXT");
        fs::write(&file, "abc")?;
        fs::File::open(&file)?
            .set_times(fs::FileTimes::new().set_modified(day + Duration::from_secs(3600)))?;
        let options = Options {
            min_size: Some(3),
            max_size: Some(3),
            after: Some(day),
            before: date("2024-02-29", true)?,
            ..Default::default()
        };
        let (_, found) = run(
            temp.path(),
            r"(?i)^a\.txt$",
            Pattern::Regex,
            "",
            &options,
            &Control::default(),
        )?;
        assert_eq!(found, vec![file.clone()]);
        assert!(
            run(
                temp.path(),
                "[",
                Pattern::Regex,
                "",
                &options,
                &Control::default()
            )
            .is_err()
        );
        let mut content = vec![b'x'; 256 * 1024 - 2];
        content.extend_from_slice(b"ab\ncd");
        fs::write(&file, content)?;
        let options = Options {
            content_regex: true,
            ..Default::default()
        };
        assert_eq!(
            run(
                temp.path(),
                "*.txt",
                Pattern::Wildcard,
                "(?s)ab.cd",
                &options,
                &Control::default()
            )?
            .1,
            vec![file.clone()]
        );
        fs::File::create(&file)?.set_len(16 * 1024 * 1024 + 1)?;
        let (report, found) = run(
            temp.path(),
            "*.txt",
            Pattern::Wildcard,
            "a",
            &options,
            &Control::default(),
        )?;
        assert!(found.is_empty());
        assert!(report.contains("1 bestanden NIET"));
        // Names and contents inside archives.
        let inner = temp.path().join("binnen.md");
        fs::write(&inner, "geheim woord")?;
        let zip = temp.path().join("pak.zip");
        crate::tools::zip_create(std::slice::from_ref(&inner), &zip, &[], &Control::default(), None)?;
        fs::remove_file(&inner)?;
        let options = Options { archives: true, ..Default::default() };
        let (report, found) = run(temp.path(), "*.md", Pattern::Wildcard, "woord", &options, &Control::default())?;
        assert_eq!(found, vec![zip.clone()]);
        assert!(report.contains("pak.zip → binnen.md"), "{report}");
        let (_, found) = run(temp.path(), "*.md", Pattern::Wildcard, "afwezig", &options, &Control::default())?;
        assert!(found.is_empty());
        // TAR.GZ with several members: one decode pass, only the matching member reported.
        let dir = temp.path().join("t");
        fs::create_dir(&dir)?;
        for (n, text) in [("een.md", "niets"), ("twee.md", "geheim woord"), ("drie.txt", "woord")] {
            fs::write(dir.join(n), text)?;
        }
        let tgz = temp.path().join("pak.tgz");
        crate::tar_archive::create(&[dir.join("een.md"), dir.join("twee.md"), dir.join("drie.txt")], &tgz, &[], &Control::default())?;
        fs::remove_dir_all(&dir)?;
        let (report, found) = run(temp.path(), "*.md", Pattern::Wildcard, "woord", &options, &Control::default())?;
        assert!(found.contains(&tgz), "{report}");
        assert!(report.contains("pak.tgz → twee.md") && !report.contains("pak.tgz → een.md") && !report.contains("drie.txt"), "{report}");
        Ok(())
    }
}
