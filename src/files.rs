use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Protect supplied reverse-engineering artifacts, including paths through aliases.
pub fn protected_roots() -> Vec<PathBuf> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    ["target", "original", "extracted"]
        .iter()
        .filter_map(|name| project.join(name).canonicalize().ok())
        .collect()
}

pub fn writable(path: &Path, protected: &[PathBuf]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Bestemming heeft geen bovenliggende map"))?
        .canonicalize()?;
    let resolved = parent.join(
        path.file_name()
            .ok_or_else(|| invalid("Ongeldige bestandsnaam"))?,
    );
    if protected.iter().any(|root| resolved.starts_with(root)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Originele analysebestanden zijn alleen-lezen in deze app",
        ));
    }
    Ok(())
}

pub fn mutable(path: &Path, protected: &[PathBuf]) -> io::Result<()> {
    writable(path, protected)?;
    let canonical = path.canonicalize()?;
    if protected
        .iter()
        .any(|root| root.starts_with(&canonical) || canonical.starts_with(root))
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Deze bewerking raakt beschermde analysebestanden",
        ));
    }
    Ok(())
}

fn regular(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(invalid(
            "Alleen gewone bestanden worden ondersteund; geen mappen of symbolische links",
        ));
    }
    Ok(metadata)
}

fn child_path(directory: &Path, name: &str) -> io::Result<PathBuf> {
    let mut components = Path::new(name).components();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\0')
        || !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(invalid("Geef één bestandsnaam op, zonder pad, '.' of '..'"));
    }
    Ok(directory.join(name))
}

pub fn rename_target(source: &Path, name: &str) -> io::Result<PathBuf> {
    child_path(
        source.parent().ok_or_else(|| invalid("Ongeldig bronpad"))?,
        name,
    )
}

pub fn create_directory(
    directory: &Path,
    name: &str,
    protected: &[PathBuf],
) -> io::Result<PathBuf> {
    let destination = child_path(directory, name)?;
    writable(&destination, protected)?;
    fs::create_dir(&destination)?;
    Ok(destination)
}

pub const PREVIEW_LIMIT: usize = 256 * 1024;

pub fn read_preview(path: &Path) -> io::Result<(String, bool)> {
    use std::io::Read;
    regular(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(PREVIEW_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > PREVIEW_LIMIT;
    bytes.truncate(PREVIEW_LIMIT);
    if let Err(error) = std::str::from_utf8(&bytes) {
        if truncated && error.error_len().is_none() {
            bytes.truncate(error.valid_up_to());
        } else {
            return Err(invalid(
                "Geen UTF-8-tekstbestand; binaire bestanden en andere encoderingen worden niet weergegeven",
            ));
        }
    }
    if bytes
        .iter()
        .any(|b| *b < 32 && !matches!(*b, b'\n' | b'\r' | b'\t'))
    {
        return Err(invalid(
            "Bestand bevat binaire controletekens; tekstvoorbeeld geweigerd",
        ));
    }
    Ok((
        String::from_utf8(bytes).map_err(|_| invalid("Ongeldige UTF-8"))?,
        truncated,
    ))
}

#[cfg(test)]
fn copy_file(
    source: &Path,
    destination: &Path,
    overwrite: bool,
    protected: &[PathBuf],
) -> io::Result<u64> {
    regular(source)?;
    crate::operations::copy_tree(
        source,
        destination,
        if overwrite {
            crate::operations::Conflict::Replace
        } else {
            crate::operations::Conflict::Stop
        },
        protected,
        &crate::operations::Control::default(),
    )?;
    Ok(fs::metadata(source)?.len())
}

pub fn rename_file(source: &Path, name: &str, protected: &[PathBuf]) -> io::Result<PathBuf> {
    let destination = rename_target(source, name)?;
    if source == destination {
        let meta = fs::symlink_metadata(source)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(invalid("Geen gewoon bestand of map"));
        }
        mutable(source, protected)?;
        return Ok(destination);
    }
    move_file(source, &destination, protected)?;
    Ok(destination)
}

pub fn move_file(source: &Path, destination: &Path, protected: &[PathBuf]) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(invalid(
            "Symbolische links en speciale bestanden worden niet verplaatst",
        ));
    }
    mutable(source, protected)?;
    writable(destination, protected)?;
    if source.canonicalize()?
        == destination
            .parent()
            .ok_or_else(|| invalid("Ongeldige bestemming"))?
            .canonicalize()?
            .join(
                destination
                    .file_name()
                    .ok_or_else(|| invalid("Ongeldige naam"))?,
            )
    {
        return Err(invalid("Bron en bestemming zijn hetzelfde bestand"));
    }
    if metadata.is_dir()
        && destination
            .parent()
            .unwrap()
            .canonicalize()?
            .starts_with(source.canonicalize()?)
    {
        return Err(invalid(
            "Een map kan niet naar zichzelf of een eigen submap worden verplaatst",
        ));
    }
    // RENAME_EXCL refuses replacement atomically, including case-insensitive collisions.
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let from =
            CString::new(source.as_os_str().as_bytes()).map_err(|_| invalid("NUL in pad"))?;
        let to =
            CString::new(destination.as_os_str().as_bytes()).map_err(|_| invalid("NUL in pad"))?;
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        if result != 0 {
            let error = io::Error::last_os_error();
            return Err(error);
        }
    }
    #[cfg(not(target_os = "macos"))]
    return Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Deze versie is voor macOS",
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkdir_and_move_refuse_collisions_and_protected_paths() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let target = create_directory(&root, "Nieuwe map 🦀", &[])?;
        assert!(target.is_dir());
        assert!(create_directory(&root, "Nieuwe map 🦀", &[]).is_err());
        assert!(create_directory(&root, "../buiten", &[]).is_err());
        assert!(create_directory(&root, "beschermd", std::slice::from_ref(&root)).is_err());
        let source = root.join("bron");
        let dest = target.join("bron");
        fs::write(&source, b"bron")?;
        fs::write(&dest, b"doel")?;
        assert!(move_file(&source, &dest, &[]).is_err());
        assert_eq!(fs::read(&source)?, b"bron");
        assert_eq!(fs::read(&dest)?, b"doel");
        assert!(move_file(&source, &target.join("nieuw"), std::slice::from_ref(&root)).is_err());
        assert!(move_file(&source, &source, &[]).is_err());
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&target, &alias)?;
        assert!(create_directory(&alias, "nieuw", std::slice::from_ref(&target)).is_err());
        let new_path = target.join("verplaatst");
        move_file(&source, &new_path, &[])?;
        assert!(!source.exists());
        assert_eq!(fs::read(new_path)?, b"bron");
        Ok(())
    }

    #[test]
    fn preview_is_read_only_bounded_utf8_and_rejects_binary() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("tekst");
        fs::write(&path, "Hallo 🦀\n")?;
        assert_eq!(read_preview(&path)?, ("Hallo 🦀\n".into(), false));
        let long = format!("{}🦀", "x".repeat(PREVIEW_LIMIT - 1));
        fs::write(&path, &long)?;
        let (text, truncated) = read_preview(&path)?;
        assert!(truncated);
        assert_eq!(text.len(), PREVIEW_LIMIT - 1);
        assert_eq!(fs::read_to_string(&path)?, long);
        for data in [&b"a\0b"[..], &b"\xff"[..], &b"\x1b[31m"[..]] {
            fs::write(&path, data)?;
            assert!(read_preview(&path).is_err());
        }
        fs::write(&path, b"")?;
        assert_eq!(read_preview(&path)?, (String::new(), false));
        assert!(read_preview(temp.path()).is_err());
        Ok(())
    }

    #[test]
    fn copy_and_rename_preserve_data_and_refuse_collisions() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let a = directory.path().join("bron.txt");
        let b = directory.path().join("kopie.txt");
        fs::write(&a, "één twee drie")?;
        assert_eq!(copy_file(&a, &b, false, &[])?, "één twee drie".len() as u64);
        assert_eq!(fs::read(&a)?, fs::read(&b)?);
        fs::write(&a, "nieuw")?;
        assert_eq!(
            copy_file(&a, &b, false, &[]).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&b)?, "één twee drie");
        copy_file(&a, &b, true, &[])?;
        assert_eq!(fs::read_to_string(&b)?, "nieuw");
        assert!(copy_file(&a, &a, true, &[]).is_err());
        assert!(rename_file(&a, "kopie.txt", &[]).is_err());
        assert!(a.exists());
        let renamed = rename_file(&b, "andere naam 🦀.txt", &[])?;
        assert!(!b.exists());
        assert_eq!(fs::read_to_string(renamed)?, "nieuw");
        Ok(())
    }

    #[test]
    fn rejects_unsafe_names_links_and_protected_paths() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let source = root.join("bron");
        fs::write(&source, "veilig")?;
        for name in ["", ".", "..", "../weg", "/tmp/weg", "a/b", "a\0b"] {
            assert!(rename_target(&source, name).is_err());
        }
        assert!(rename_file(&source, "nieuw", std::slice::from_ref(&root)).is_err());
        assert!(
            copy_file(
                &source,
                &root.join("kopie"),
                false,
                std::slice::from_ref(&root)
            )
            .is_err()
        );
        let link = root.join("link");
        std::os::unix::fs::symlink(&source, &link)?;
        assert!(copy_file(&source, &link, true, &[]).is_err());
        assert!(copy_file(&link, &root.join("kopie"), false, &[]).is_err());
        let hardlink = root.join("hardlink");
        fs::hard_link(&source, &hardlink)?;
        assert!(copy_file(&source, &hardlink, true, &[]).is_err());
        assert_eq!(fs::read_to_string(&source)?, "veilig");
        assert!(copy_file(&root, &root.join("mapkopie"), false, &[]).is_err());
        Ok(())
    }
}
