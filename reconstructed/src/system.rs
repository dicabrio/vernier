//! macOS integration used by the Total Commander-style commands: volumes, Finder, clipboard,
//! printing, Terminal, network mounts and system information. Commands run without a shell
//! unless the user explicitly typed a shell command.
use crate::operations::{Control, error};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

/// Start a helper process without blocking the UI; it is reaped on a background thread.
pub fn spawn(mut command: Command) -> io::Result<()> {
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn run(program: &str, args: &[&str], c: &Control) -> io::Result<String> {
    let mut command = Command::new(program);
    command.args(args);
    crate::tools::command(command, b"", c)
}

pub fn open(path: &Path) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/open");
    command.arg(path);
    spawn(command)
}

pub fn open_url(url: &str) -> io::Result<()> {
    if !url.contains("://") && !url.starts_with("x-apple") && !url.starts_with("mailto:") {
        return Err(error("Ongeldige URL"));
    }
    let mut command = Command::new("/usr/bin/open");
    command.arg(url);
    spawn(command)
}

pub fn open_with(application: &str, path: &Path) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/open");
    command.args(["-a", application]).arg(path);
    spawn(command)
}

pub fn reveal(path: &Path) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/open");
    command.arg("-R").arg(path);
    spawn(command)
}

pub fn terminal(directory: &Path) -> io::Result<()> {
    open_with("Terminal", directory)
}

fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Run a user-typed shell command in a new Terminal window (Shift+Enter on the command line).
pub fn run_in_terminal(command_line: &str, directory: &Path) -> io::Result<()> {
    let script = format!(
        "tell application \"Terminal\" to do script {}\ntell application \"Terminal\" to activate",
        applescript_string(&format!("cd {} && {}", shell_quote(&directory.to_string_lossy()), command_line))
    );
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", &script]);
    spawn(command)
}

/// Finder "Get Info" window (cm_Properties, cm_Associate: change "Open with" there).
pub fn finder_info(path: &Path) -> io::Result<()> {
    let script = format!(
        "tell application \"Finder\"\nopen information window of (POSIX file {} as alias)\nactivate\nend tell",
        applescript_string(&path.to_string_lossy())
    );
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", &script]);
    spawn(command)
}

/// Home, the boot volume and every mounted volume — the macOS equivalent of TC's drive list.
pub fn volumes() -> Vec<(String, PathBuf)> {
    let mut list = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        list.push(("~ Thuismap".to_string(), PathBuf::from(home)));
    }
    list.push(("/ Opstartschijf".to_string(), PathBuf::from("/")));
    if let Ok(items) = std::fs::read_dir("/Volumes") {
        let mut volumes: Vec<_> = items
            .filter_map(Result::ok)
            .map(|item| item.path())
            .filter(|path| path.canonicalize().is_ok_and(|real| real != Path::new("/")))
            .collect();
        volumes.sort();
        for path in volumes {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            list.push((name, path));
        }
    }
    list
}

/// Network mounts from `mount` (smbfs/afpfs/nfs/webdav): (mount point, URL-ish source).
pub fn network_mounts() -> Vec<(PathBuf, String)> {
    let Ok(output) = Command::new("/sbin/mount").output() else {
        return vec![];
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (source, rest) = line.split_once(" on ")?;
            let (point, kind) = rest.split_once(" (")?;
            let kind = kind.split([',', ')']).next()?.trim();
            matches!(kind, "smbfs" | "afpfs" | "nfs" | "webdav")
                .then(|| (PathBuf::from(point), format!("{kind}:{source}")))
        })
        .collect()
}

/// `smb://server/share/relative` for files on SMB mounts (TC "UNC names"); otherwise the plain path.
pub fn network_name(path: &Path) -> String {
    for (point, source) in network_mounts() {
        if let Ok(relative) = path.strip_prefix(&point)
            && let Some(rest) = source.strip_prefix("smbfs://").or_else(|| source.strip_prefix("smbfs:"))
        {
            let rest = rest.trim_start_matches('/');
            let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
            let mut url = format!("smb://{rest}");
            if !relative.as_os_str().is_empty() {
                url.push('/');
                url.push_str(&relative.to_string_lossy());
            }
            return url;
        }
    }
    path.display().to_string()
}

const WRITE_FILES: &str = r#"function run(argv){ObjC.import("AppKit");var pb=$.NSPasteboard.generalPasteboard;pb.clearContents;var a=[];for(var i=0;i<argv.length;i++){a.push($.NSURL.fileURLWithPath(argv[i]))};return pb.writeObjects($(a))}"#;
const READ_FILES: &str = r#"ObjC.import("AppKit");var items=$.NSPasteboard.generalPasteboard.pasteboardItems;var o=[];for(var i=0;i<items.count;i++){var s=ObjC.unwrap(items.objectAtIndex(i).stringForType("public.file-url"));if(s){o.push(ObjC.unwrap($.NSURL.URLWithString(s).path))}};o.join("\n")"#;

/// Put file references on the macOS pasteboard so Finder can paste them (cm_CopyToClipboard).
pub fn clipboard_set_files(paths: &[PathBuf], c: &Control) -> io::Result<()> {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", WRITE_FILES]).args(paths);
    crate::tools::command(command, b"", c).map(|_| ())
}

/// File references copied in Finder (or by Vernier) — cm_PasteFromClipboard.
pub fn clipboard_files(c: &Control) -> io::Result<Vec<PathBuf>> {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", READ_FILES]);
    Ok(crate::tools::command(command, b"", c)?
        .lines()
        .filter(|l| l.starts_with('/'))
        .map(PathBuf::from)
        .collect())
}

pub fn clipboard_text(c: &Control) -> io::Result<String> {
    run("/usr/bin/pbpaste", &[], c)
}

pub fn print_files(paths: &[PathBuf], c: &Control) -> io::Result<String> {
    let mut command = Command::new("/usr/bin/lp");
    command.arg("--").args(paths);
    crate::tools::command(command, b"", c)
}

pub fn print_text(title: &str, text: &str, c: &Control) -> io::Result<String> {
    let mut command = Command::new("/usr/bin/lp");
    command.args(["-t", title]);
    crate::tools::command(command, text.as_bytes(), c)
}

/// Run a shell command with administrator rights via the standard macOS password prompt.
pub fn admin(shell: &str, c: &Control) -> io::Result<String> {
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_string(shell)
    );
    run("/usr/bin/osascript", &["-e", &script], c)
}

pub fn quote(text: &str) -> String {
    shell_quote(text)
}

/// Run a user-typed shell command in `directory` with the usual 120 s / 4 MiB limits.
pub fn shell(command_line: &str, directory: &Path, c: &Control) -> io::Result<String> {
    let mut command = Command::new("/bin/zsh");
    command.args(["-c", command_line]).current_dir(directory);
    crate::tools::command(command, b"", c)
}

pub fn lsof(path: &Path, c: &Control) -> io::Result<String> {
    let mut command = Command::new("/usr/sbin/lsof");
    command.arg("--").arg(path);
    match crate::tools::command(command, b"", c) {
        Ok(text) => Ok(text),
        Err(_) => Ok("Geen proces heeft dit bestand geopend (of geen toegang tot andere gebruikers).".into()),
    }
}

pub fn system_info(c: &Control) -> String {
    let mut text = String::new();
    for (title, program, args) in [
        ("macOS", "/usr/bin/sw_vers", vec![]),
        ("Kernel", "/usr/bin/uname", vec!["-a"]),
        ("Model / CPU / geheugen", "/usr/sbin/sysctl", vec!["hw.model", "machdep.cpu.brand_string", "hw.ncpu", "hw.memsize"]),
        ("Schijven", "/bin/df", vec!["-h"]),
        ("Uptime", "/usr/bin/uptime", vec![]),
    ] {
        text.push_str(&format!("== {title} ==\n"));
        text.push_str(&run(program, &args, c).unwrap_or_else(|e| e.to_string()));
        text.push('\n');
    }
    text
}

pub fn version_info(path: &Path, c: &Control) -> String {
    let mut text = String::new();
    let plist = path.join("Contents/Info.plist");
    if plist.is_file() {
        for key in ["CFBundleName", "CFBundleShortVersionString", "CFBundleVersion", "CFBundleIdentifier", "NSHumanReadableCopyright"] {
            if let Ok(value) = run("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", &plist.to_string_lossy()], c) {
                text.push_str(&format!("{key}: {}", value));
            }
        }
    }
    text.push_str(&run("/usr/bin/file", &["-b", "--", &path.to_string_lossy()], c).unwrap_or_default());
    text.push_str(
        &run("/usr/bin/mdls", &["-name", "kMDItemVersion", "-name", "kMDItemKind", "--", &path.to_string_lossy()], c)
            .unwrap_or_default(),
    );
    if text.trim().is_empty() {
        text = "Geen versie-informatie gevonden".into();
    }
    text
}

pub fn volume_info(path: &Path, c: &Control) -> io::Result<String> {
    run("/usr/sbin/diskutil", &["info", &path.to_string_lossy()], c)
}

pub fn unmount(path: &Path, c: &Control) -> io::Result<String> {
    run("/usr/sbin/diskutil", &["unmount", &path.to_string_lossy()], c)
}

pub fn eject(path: &Path, c: &Control) -> io::Result<String> {
    run("/usr/sbin/diskutil", &["eject", &path.to_string_lossy()], c)
}

pub fn rename_volume(path: &Path, name: &str, c: &Control) -> io::Result<String> {
    if name.trim().is_empty() || name.contains(['/', ':']) {
        return Err(error("Ongeldige volumenaam"));
    }
    run("/usr/sbin/diskutil", &["rename", &path.to_string_lossy(), name], c)
}

/// File sharing via the system `sharing` tool (needs administrator rights).
pub fn share_directory(path: &Path, share: bool, c: &Control) -> io::Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let shell = if share {
        format!("/usr/sbin/sharing -a {} -S {}", shell_quote(&path.to_string_lossy()), shell_quote(&name))
    } else {
        format!("/usr/sbin/sharing -r {}", shell_quote(&name))
    };
    admin(&shell, c)
}

/// AirDrop / Mail / Berichten through NSSharingService (cm_ModernShare).
pub fn share(paths: &[PathBuf], service: &str, c: &Control) -> io::Result<String> {
    let id = match service {
        "airdrop" => "com.apple.share.AirDrop.send",
        "mail" => "com.apple.share.Mail.compose",
        "messages" => "com.apple.messages.ShareExtension",
        _ => return Err(error("Onbekende deeldienst")),
    };
    let script = format!(
        r#"function run(argv){{ObjC.import("AppKit");var s=$.NSSharingService.sharingServiceNamed("{id}");if(!s||s.isNil()){{return "niet beschikbaar"}};var a=[];for(var i=0;i<argv.length;i++){{a.push($.NSURL.fileURLWithPath(argv[i]))}};if(!s.canPerformWithItems($(a))){{return "kan deze items niet delen"}};s.performWithItems($(a));delay(1);return "gestart"}}"#
    );
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", &script]).args(paths);
    crate::tools::command(command, b"", c)
}

pub fn make_alias(source: &Path, directory: &Path, c: &Control) -> io::Result<String> {
    let script = format!(
        "tell application \"Finder\" to make new alias file at (POSIX file {} as alias) to (POSIX file {} as alias)",
        applescript_string(&directory.to_string_lossy()),
        applescript_string(&source.to_string_lossy())
    );
    run("/usr/bin/osascript", &["-e", &script], c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volumes_quoting_and_shell_limits() {
        let volumes = volumes();
        assert!(volumes.iter().any(|(_, p)| p == Path::new("/")));
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(applescript_string("x\"y\\"), "\"x\\\"y\\\\\"");
        let c = Control::default();
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(shell("pwd -P", temp.path(), &c).unwrap().trim(), temp.path().canonicalize().unwrap().to_str().unwrap());
        assert!(shell("exit 3", temp.path(), &c).is_err());
        assert!(network_name(Path::new("/tmp/x")).starts_with('/'));
        assert!(open_url("not a url").is_err());
    }
}
