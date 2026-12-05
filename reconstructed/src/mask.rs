//! Total Commander file masks: `*.txt *.md;"a b?.c" | *.bak` (include list, `|`, exclude list).
//! A part ending in `/` only matches folders. `*.*` matches every name, including names without a dot.
use crate::search::{Pattern, name_matcher};
use std::io;

#[derive(Clone, Debug, Default)]
pub struct Mask {
    include: Vec<(regex::Regex, bool)>,
    exclude: Vec<(regex::Regex, bool)>,
}

fn parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => quoted = !quoted,
            ' ' | ';' if !quoted => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn compile(text: &str) -> io::Result<Vec<(regex::Regex, bool)>> {
    parts(text)
        .into_iter()
        .take(256)
        .map(|part| {
            let folder = part.ends_with('/') || part.ends_with('\\');
            let part = part.trim_end_matches(['/', '\\']);
            let part = if part == "*.*" { "*" } else { part };
            name_matcher(part, Pattern::Wildcard).map(|regex| (regex, folder))
        })
        .collect()
}

impl Mask {
    pub fn new(spec: &str) -> io::Result<Self> {
        let (include, exclude) = spec.split_once('|').unwrap_or((spec, ""));
        let mut mask = Self {
            include: compile(include)?,
            exclude: compile(exclude)?,
        };
        if mask.include.is_empty() {
            mask.include = compile("*")?;
        }
        Ok(mask)
    }

    pub fn matches(&self, name: &str, directory: bool) -> bool {
        let hit = |list: &[(regex::Regex, bool)]| {
            list.iter()
                .any(|(regex, folder)| (!folder || directory) && regex.is_match(name))
        };
        hit(&self.include) && !hit(&self.exclude)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn include_exclude_quotes_and_folders() {
        let mask = Mask::new("*.txt;*.MD \"a b?.c\" | secret*").unwrap();
        assert!(mask.matches("x.TXT", false));
        assert!(mask.matches("read.md", false));
        assert!(mask.matches("a bX.c", false));
        assert!(!mask.matches("secret.txt", false));
        assert!(!mask.matches("x.rs", false));
        assert!(Mask::new("*.*").unwrap().matches("Makefile", false));
        assert!(Mask::new("").unwrap().matches("anything", true));
        let folders = Mask::new("src/").unwrap();
        assert!(folders.matches("src", true));
        assert!(!folders.matches("src", false));
        assert!(Mask::new("| *.o").unwrap().matches("main.c", false));
        assert!(!Mask::new("| *.o").unwrap().matches("main.o", false));
    }
}
