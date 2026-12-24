//! File attributes: cm_SetAttrib, cm_EditPermissionInfo, cm_EditOwnerInfo and
//! TC's `OPENATTRIBUTES` parameters, mapped onto macOS.
//!
//! TC -> macOS: `r` read-only = all write bits off (`+r`) or owner write on
//! (`-r`; never makes files group/world-writable). `h` and `s` both map to
//! UF_HIDDEN: macOS has no separate system attribute. `a` (archive) and `c`
//! (compressed) do not exist on macOS and are refused with an error rather
//! than silently ignored. Symbolic links are never changed: they are refused
//! as targets, skipped during recursion, and every syscall is a no-follow
//! variant (lchmod, lchflags, lchown, utimensat AT_SYMLINK_NOFOLLOW).

use crate::{
    files,
    operations::{Control, error},
};
use std::{
    ffi::{CStr, CString},
    fs, io,
    os::{
        macos::fs::MetadataExt as _,
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    /// Permission bits as (set, clear): new = (old & !clear) | set.
    /// An explicit octal mode is `(mode, 0o7777)`.
    pub mode: Option<(u32, u32)>,
    /// UF_HIDDEN (Finder-verborgen).
    pub hidden: Option<bool>,
    /// UF_IMMUTABLE (`uchg`, Finder "Geschermd").
    pub locked: Option<bool>,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    /// User or group name, or a numeric id.
    pub owner: Option<String>,
    pub group: Option<String>,
    /// Include everything below selected directories (TC `+f`).
    pub recursive: bool,
}

#[derive(Clone, Debug)]
pub struct Info {
    /// `ls`-style, e.g. `drwxr-xr-x`.
    pub mode: String,
    /// Permission bits including setuid/setgid/sticky (`& 0o7777`).
    pub octal: u32,
    pub owner: String,
    pub group: String,
    pub hidden: bool,
    pub locked: bool,
    pub modified: SystemTime,
    pub accessed: SystemTime,
    pub created: Option<SystemTime>,
    /// ACL entries as `ls -le` prints them, e.g. `0: group:everyone allow read`.
    pub acl: Vec<String>,
    pub xattrs: Vec<String>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// Parse TC `OPENATTRIBUTES` parameters (without the command word), e.g.
/// `+f -r +h +d31.12.2024 +t23:59:00`. Flags may be space-separated or joined
/// (`+h-r`). The date is local time; `+d` alone means 00:00:00, `+t` needs `+d`.
pub fn parse_tc(params: &str) -> io::Result<Change> {
    let mut change = Change::default();
    let (mut date, mut time) = (None, None);
    let mut chars = params.chars().peekable();
    while let Some(sign) = chars.next() {
        if sign.is_whitespace() {
            continue;
        }
        let on = match sign {
            '+' => true,
            '-' => false,
            _ => return Err(invalid(format!("Verwacht + of - vóór '{sign}'"))),
        };
        let flag = chars
            .next()
            .ok_or_else(|| invalid("Kenmerkletter ontbreekt na + of -"))?;
        match flag.to_ascii_lowercase() {
            'f' => change.recursive = on,
            'r' => change.mode = Some(if on { (0, 0o222) } else { (0o200, 0) }),
            'h' | 's' => change.hidden = Some(on),
            'a' => {
                return Err(invalid(
                    "Het archiefkenmerk (a) bestaat niet op macOS; laat +a/-a weg",
                ));
            }
            'c' => {
                return Err(invalid(
                    "Comprimeren (c) wordt op macOS niet ondersteund als kenmerk",
                ));
            }
            letter @ ('d' | 't') => {
                if !on {
                    return Err(invalid(format!("Gebruik +{letter}, niet -{letter}")));
                }
                let mut value = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || c == '+' || c == '-' {
                        break;
                    }
                    value.push(c);
                    chars.next();
                }
                if letter == 'd' {
                    date = Some(numbers(&value, '.', 3, 3, "datum (DD.MM.JJJJ)")?);
                } else {
                    time = Some(numbers(&value, ':', 2, 3, "tijd (UU:MM[:SS])")?);
                }
            }
            other => return Err(invalid(format!("Onbekend kenmerk '{sign}{other}'"))),
        }
    }
    match (date, time) {
        (Some(d), t) => {
            let t = t.unwrap_or(vec![0, 0]);
            change.modified = Some(local_time(
                d[2],
                d[1],
                d[0],
                t[0],
                t[1],
                t.get(2).copied().unwrap_or(0),
            )?)
        }
        (None, Some(_)) => return Err(invalid("+t vereist ook een datum (+dDD.MM.JJJJ)")),
        (None, None) => {}
    }
    Ok(change)
}

fn numbers(value: &str, sep: char, min: usize, max: usize, what: &str) -> io::Result<Vec<i32>> {
    let parts: Vec<i32> = value
        .split(sep)
        .map(|p| {
            p.parse()
                .map_err(|_| invalid(format!("Ongeldige {what}: '{value}'")))
        })
        .collect::<io::Result<_>>()?;
    if parts.len() < min || parts.len() > max {
        return Err(invalid(format!("Ongeldige {what}: '{value}'")));
    }
    Ok(parts)
}

/// Local wall-clock time via mktime; rejects impossible dates (31.02) and
/// times that do not exist locally (DST gap) because mktime normalises them.
fn local_time(year: i32, month: i32, day: i32, h: i32, m: i32, s: i32) -> io::Result<SystemTime> {
    // SAFETY: tm is plain data; mktime only reads/normalises it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday) = (year - 1900, month - 1, day);
    (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (h, m, s, -1);
    let t = unsafe { libc::mktime(&mut tm) };
    let same = (
        tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec,
    ) == (year - 1900, month - 1, day, h, m, s);
    if !same || year < 1970 || t < 0 {
        return Err(invalid(format!(
            "Ongeldige datum/tijd: {day:02}.{month:02}.{year} {h:02}:{m:02}:{s:02}"
        )));
    }
    Ok(UNIX_EPOCH + Duration::from_secs(t as u64))
}

pub fn describe(path: &Path) -> io::Result<Info> {
    let meta = fs::symlink_metadata(path)?;
    Ok(Info {
        mode: mode_string(meta.mode()),
        octal: meta.mode() & 0o7777,
        owner: user_name(meta.uid()),
        group: group_name(meta.gid()),
        hidden: meta.st_flags() & libc::UF_HIDDEN != 0,
        locked: meta.st_flags() & libc::UF_IMMUTABLE != 0,
        modified: meta.modified()?,
        accessed: meta.accessed()?,
        created: meta.created().ok(),
        acl: acl(path),
        xattrs: xattrs(path)?,
    })
}

fn mode_string(mode: u32) -> String {
    let mut s = String::from(match mode & libc::S_IFMT as u32 {
        m if m == libc::S_IFDIR as u32 => 'd',
        m if m == libc::S_IFLNK as u32 => 'l',
        m if m == libc::S_IFIFO as u32 => 'p',
        m if m == libc::S_IFSOCK as u32 => 's',
        m if m == libc::S_IFCHR as u32 => 'c',
        m if m == libc::S_IFBLK as u32 => 'b',
        _ => '-',
    });
    for (shift, special, on, off) in [
        (6, 0o4000, 's', 'S'),
        (3, 0o2000, 's', 'S'),
        (0, 0o1000, 't', 'T'),
    ] {
        let bits = mode >> shift;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(match (bits & 1 != 0, mode & special != 0) {
            (true, true) => on,
            (false, true) => off,
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    s
}

fn user_name(uid: u32) -> String {
    // SAFETY: getpwuid_r writes into our buffers; pw_name points into buf.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut buf = [0 as libc::c_char; 4096];
        let mut out = std::ptr::null_mut();
        if libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut out) == 0
            && !out.is_null()
        {
            return CStr::from_ptr(pwd.pw_name).to_string_lossy().into_owned();
        }
    }
    uid.to_string()
}

fn group_name(gid: u32) -> String {
    // SAFETY: as in user_name.
    unsafe {
        let mut grp: libc::group = std::mem::zeroed();
        let mut buf = [0 as libc::c_char; 4096];
        let mut out = std::ptr::null_mut();
        if libc::getgrgid_r(gid, &mut grp, buf.as_mut_ptr(), buf.len(), &mut out) == 0
            && !out.is_null()
        {
            return CStr::from_ptr(grp.gr_name).to_string_lossy().into_owned();
        }
    }
    gid.to_string()
}

fn user_id(name: &str) -> io::Result<u32> {
    if let Ok(id) = name.parse() {
        return Ok(id);
    }
    let c = CString::new(name).map_err(|_| invalid("Ongeldige gebruikersnaam"))?;
    // SAFETY: as in user_name.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut buf = [0 as libc::c_char; 4096];
        let mut out = std::ptr::null_mut();
        if libc::getpwnam_r(c.as_ptr(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut out) == 0
            && !out.is_null()
        {
            return Ok(pwd.pw_uid);
        }
    }
    Err(invalid(format!("Onbekende gebruiker '{name}'")))
}

fn group_id(name: &str) -> io::Result<u32> {
    if let Ok(id) = name.parse() {
        return Ok(id);
    }
    let c = CString::new(name).map_err(|_| invalid("Ongeldige groepsnaam"))?;
    // SAFETY: as in user_name.
    unsafe {
        let mut grp: libc::group = std::mem::zeroed();
        let mut buf = [0 as libc::c_char; 4096];
        let mut out = std::ptr::null_mut();
        if libc::getgrnam_r(c.as_ptr(), &mut grp, buf.as_mut_ptr(), buf.len(), &mut out) == 0
            && !out.is_null()
        {
            return Ok(grp.gr_gid);
        }
    }
    Err(invalid(format!("Onbekende groep '{name}'")))
}

/// shortcut: parses `/bin/ls -lde` instead of acl_get_link_np/acl_to_text; upgrade if ls output changes.
fn acl(path: &Path) -> Vec<String> {
    Command::new("/bin/ls")
        .arg("-lde")
        .arg("--")
        .arg(path)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .skip(1)
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn cpath(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| invalid("Pad bevat een NUL-teken"))
}

fn xattrs(path: &Path) -> io::Result<Vec<String>> {
    let c = cpath(path)?;
    // SAFETY: size query with a null buffer, then a read into a buffer of that size.
    let size =
        unsafe { libc::listxattr(c.as_ptr(), std::ptr::null_mut(), 0, libc::XATTR_NOFOLLOW) };
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buf = vec![0u8; size as usize];
    let read = unsafe {
        libc::listxattr(
            c.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::XATTR_NOFOLLOW,
        )
    };
    if read < 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(read as usize);
    Ok(buf
        .split(|&b| b == 0)
        .filter(|n| !n.is_empty())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .collect())
}

fn os(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Apply `change` to every path (and, with `recursive`, everything below it).
/// Children are changed before their directory, so removing permissions from
/// a directory does not block its contents. Returns a per-item report; when
/// any item fails or the job is cancelled the report is returned as the error.
pub fn apply(
    paths: &[PathBuf],
    change: &Change,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    if change.mode.is_none()
        && change.hidden.is_none()
        && change.locked.is_none()
        && change.modified.is_none()
        && change.accessed.is_none()
        && change.owner.is_none()
        && change.group.is_none()
    {
        return Err(invalid("Geen kenmerkwijziging opgegeven"));
    }
    let uid = change
        .owner
        .as_deref()
        .map(user_id)
        .transpose()?
        .unwrap_or(u32::MAX);
    let gid = change
        .group
        .as_deref()
        .map(group_id)
        .transpose()?
        .unwrap_or(u32::MAX);
    let mut report = Vec::new();
    let (mut changed, mut failed) = (0, 0);
    'outer: for path in paths {
        let targets = match targets(path, change.recursive, protected, &mut report, c) {
            Ok(t) => t,
            Err(e) => {
                failed += 1;
                report.push(format!("Fout: {}: {e}", path.display()));
                continue;
            }
        };
        for target in targets.iter().rev() {
            if let Err(e) = c.check() {
                report.push(e.to_string());
                failed += 1;
                break 'outer;
            }
            c.status(format!("Kenmerken: {}", target.display()));
            match apply_one(target, change, uid, gid) {
                Ok(()) => {
                    changed += 1;
                    c.items.fetch_add(1, Ordering::Relaxed);
                    report.push(format!("OK: {}", target.display()));
                }
                Err(e) => {
                    failed += 1;
                    report.push(format!("Fout: {}: {e}", target.display()));
                }
            }
        }
    }
    report.push(format!("{changed} gewijzigd, {failed} fout(en)"));
    let text = report.join("\n");
    c.record(&text);
    if failed == 0 {
        Ok(text)
    } else {
        Err(error(text))
    }
}

fn targets(
    path: &Path,
    recursive: bool,
    protected: &[PathBuf],
    report: &mut Vec<String>,
    c: &Control,
) -> io::Result<Vec<PathBuf>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(invalid("Symbolische links worden niet gewijzigd"));
    }
    files::mutable(path, protected)?;
    let mut out = vec![path.to_path_buf()];
    if recursive && meta.is_dir() {
        walk(path, &mut out, report, c)?;
    }
    Ok(out)
}

fn walk(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    report: &mut Vec<String>,
    c: &Control,
) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        c.check()?;
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            report.push(format!(
                "Overgeslagen (symbolische link): {}",
                entry.path().display()
            ));
            continue;
        }
        out.push(entry.path());
        if kind.is_dir() {
            walk(&entry.path(), out, report, c)?;
        }
    }
    Ok(())
}

fn timespec(time: Option<SystemTime>) -> io::Result<libc::timespec> {
    Ok(match time {
        None => libc::timespec {
            tv_sec: 0,
            tv_nsec: libc::UTIME_OMIT,
        },
        Some(t) => {
            let d = t
                .duration_since(UNIX_EPOCH)
                .map_err(|_| invalid("Tijdstempels vóór 1970 worden niet ondersteund"))?;
            libc::timespec {
                tv_sec: d.as_secs() as libc::time_t,
                tv_nsec: d.subsec_nanos() as libc::c_long,
            }
        }
    })
}

fn apply_one(path: &Path, change: &Change, uid: u32, gid: u32) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(invalid("Symbolische links worden niet gewijzigd"));
    }
    let c = cpath(path)?;
    let old_flags = meta.st_flags();
    let mut flags = old_flags;
    for (value, bit) in [
        (change.hidden, libc::UF_HIDDEN),
        (change.locked, libc::UF_IMMUTABLE),
    ] {
        match value {
            Some(true) => flags |= bit,
            Some(false) => flags &= !bit,
            None => {}
        }
    }
    let set_flags = || os(unsafe { libc::lchflags(c.as_ptr(), flags) });
    // A locked item must be unlocked before anything else; locking happens last.
    let unlock_first = old_flags & libc::UF_IMMUTABLE != 0;
    if flags != old_flags && unlock_first {
        set_flags()?;
    }
    if uid != u32::MAX || gid != u32::MAX {
        os(unsafe { libc::lchown(c.as_ptr(), uid, gid) }).map_err(|e| {
            if e.raw_os_error() == Some(libc::EPERM) {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Eigenaar of groep wijzigen is niet toegestaan; alleen een beheerder mag dit \
                     (of kies een groep waarvan u lid bent). Voer de bewerking uit met beheerdersrechten.",
                )
            } else {
                e
            }
        })?;
    }
    if let Some((set, clear)) = change.mode {
        let mode = (meta.mode() & 0o7777 & !clear) | (set & 0o7777);
        os(unsafe { libc::lchmod(c.as_ptr(), mode as libc::mode_t) })?;
    }
    if change.modified.is_some() || change.accessed.is_some() {
        let times = [timespec(change.accessed)?, timespec(change.modified)?];
        os(unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                c.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })?;
    }
    if flags != old_flags && !unlock_first {
        set_flags()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(paths: &[PathBuf], change: &Change) -> io::Result<String> {
        apply(paths, change, &[], &Control::default())
    }

    #[test]
    fn chmod_roundtrip_and_tc_readonly() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("a.txt");
        fs::write(&file, "x")?;
        let paths = [file.clone()];
        run(
            &paths,
            &Change {
                mode: Some((0o640, 0o7777)),
                ..Default::default()
            },
        )?;
        let info = describe(&file)?;
        assert_eq!((info.octal, info.mode.as_str()), (0o640, "-rw-r-----"));
        run(&paths, &parse_tc("+r")?)?;
        assert_eq!(describe(&file)?.octal, 0o440);
        run(&paths, &parse_tc("-r")?)?;
        assert_eq!(describe(&file)?.octal, 0o640);
        assert_eq!(mode_string(libc::S_IFDIR as u32 | 0o1755), "drwxr-xr-t");
        assert_eq!(mode_string(0o4644), "-rwSr--r--");
        Ok(())
    }

    #[test]
    fn hidden_and_locked_flags() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("h");
        fs::write(&file, "x")?;
        let paths = [file.clone()];
        run(&paths, &parse_tc("+h")?)?;
        assert!(describe(&file)?.hidden);
        let ls = Command::new("/bin/ls").arg("-lO").arg(&file).output()?;
        assert!(String::from_utf8_lossy(&ls.stdout).contains("hidden"));
        run(&paths, &parse_tc("-s")?)?;
        assert!(!describe(&file)?.hidden);

        run(
            &paths,
            &Change {
                locked: Some(true),
                ..Default::default()
            },
        )?;
        assert!(describe(&file)?.locked);
        assert!(
            run(&paths, &parse_tc("+r")?).is_err(),
            "chmod on a locked file fails"
        );
        // Unlocking and chmod together: unlock goes first.
        run(
            &paths,
            &Change {
                locked: Some(false),
                mode: Some((0o600, 0o7777)),
                ..Default::default()
            },
        )?;
        let info = describe(&file)?;
        assert!(!info.locked && info.octal == 0o600);
        Ok(())
    }

    #[test]
    fn modification_time_from_tc_date() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("t");
        fs::write(&file, "x")?;
        let change = parse_tc("+d01.02.2024 +t12:30:15")?;
        run(&[file.clone()], &change)?;
        let mtime = fs::metadata(&file)?.modified()?;
        assert_eq!(Some(mtime), change.modified);
        let secs = mtime.duration_since(UNIX_EPOCH).unwrap().as_secs() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&secs, &mut tm) };
        assert_eq!(
            (
                tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec
            ),
            (124, 1, 1, 12, 30, 15)
        );
        let atime = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        run(
            &[file.clone()],
            &Change {
                accessed: Some(atime),
                ..Default::default()
            },
        )?;
        let info = describe(&file)?;
        assert_eq!((info.accessed, info.modified), (atime, mtime));
        Ok(())
    }

    #[test]
    fn recursive_skips_symlinks_and_refuses_symlink_targets() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("d");
        fs::create_dir_all(dir.join("sub"))?;
        fs::write(dir.join("sub/f"), "x")?;
        let outside = temp.path().join("outside");
        fs::write(&outside, "x")?;
        std::os::unix::fs::symlink(&outside, dir.join("link"))?;
        let report = run(&[dir.clone()], &parse_tc("+f +h")?)?;
        assert!(
            report.contains("Overgeslagen (symbolische link)"),
            "{report}"
        );
        for p in [&dir, &dir.join("sub"), &dir.join("sub/f")] {
            assert!(describe(p)?.hidden, "{}", p.display());
        }
        assert!(!describe(&outside)?.hidden);

        let err = run(&[dir.join("link")], &parse_tc("+h")?).unwrap_err();
        assert!(err.to_string().contains("Symbolische links"), "{err}");
        assert!(!describe(&outside)?.hidden && !describe(&dir.join("link"))?.hidden);
        Ok(())
    }

    #[test]
    fn protected_roots_and_cancellation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let guarded = temp.path().join("guarded");
        fs::create_dir(&guarded)?;
        fs::write(guarded.join("f"), "x")?;
        let protected = [guarded.canonicalize()?];
        let change = parse_tc("+h")?;
        let c = Control::default();
        for target in [
            guarded.join("f"),
            guarded.clone(),
            temp.path().to_path_buf(),
        ] {
            let err = apply(&[target], &change, &protected, &c).unwrap_err();
            assert!(err.to_string().contains("analysebestanden"), "{err}");
        }
        assert!(!describe(&guarded.join("f"))?.hidden);

        c.cancelled.store(true, Ordering::Relaxed);
        let err = apply(&[guarded.join("f")], &change, &[], &c).unwrap_err();
        assert!(err.to_string().contains("Geannuleerd"), "{err}");
        assert!(!describe(&guarded.join("f"))?.hidden);
        Ok(())
    }

    #[test]
    fn owner_group_acl_and_xattrs() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("o");
        fs::write(&file, "x")?;
        let info = describe(&file)?;
        let me = Change {
            owner: Some(info.owner.clone()),
            group: Some(info.group.clone()),
            ..Default::default()
        };
        run(&[file.clone()], &me)?;
        if unsafe { libc::getuid() } != 0 {
            let err = run(
                &[file.clone()],
                &Change {
                    owner: Some("root".into()),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(err.to_string().contains("beheerder"), "{err}");
        }
        assert!(
            run(
                &[file.clone()],
                &Change {
                    owner: Some("geen-gebruiker-xyz".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );

        assert!(
            Command::new("/usr/bin/xattr")
                .args(["-w", "nl.vernier.test", "1"])
                .arg(&file)
                .status()?
                .success()
        );
        assert!(
            Command::new("/bin/chmod")
                .args(["+a", "everyone allow read"])
                .arg(&file)
                .status()?
                .success()
        );
        let info = describe(&file)?;
        assert!(
            info.xattrs.contains(&"nl.vernier.test".to_string()),
            "{:?}",
            info.xattrs
        );
        assert!(
            info.acl.iter().any(|l| l.contains("everyone allow read")),
            "{:?}",
            info.acl
        );
        assert!(info.created.is_some());
        Ok(())
    }

    #[test]
    fn parse_tc_cases() -> io::Result<()> {
        let c = parse_tc("+f -r +h")?;
        assert!(c.recursive && c.mode == Some((0o200, 0)) && c.hidden == Some(true));
        let c = parse_tc("+H-s+R")?;
        assert!(c.hidden == Some(false) && c.mode == Some((0, 0o222)) && !c.recursive);
        assert!(parse_tc("+d29.02.2024")?.modified.is_some());
        assert_eq!(parse_tc("")?, Change::default());
        for bad in [
            "+a",
            "-a",
            "+c",
            "+x",
            "r",
            "+",
            "-d01.01.2024",
            "+d31.02.2024",
            "+d1.2",
            "+t12:00",
            "+d01.01.2024 +t25:00",
            "+d01.01.1960",
            "+dxx",
        ] {
            assert!(parse_tc(bad).is_err(), "{bad} should be rejected");
        }
        assert!(
            parse_tc("+a")
                .unwrap_err()
                .to_string()
                .contains("archiefkenmerk")
        );
        Ok(())
    }
}
