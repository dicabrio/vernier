//! Restricted plugin policy, shared with the native executable integration check.
use std::{io, path::Path, process::Command};
fn error(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}
pub fn command(executable: &Path, selected: &Path) -> io::Result<Command> {
    scoped_command(executable, selected, false)
}
pub fn archive_command(private_root: &Path) -> io::Result<Command> {
    scoped_command(Path::new("/usr/bin/tar"), private_root, true)
}
pub fn decompress_command(private_root: &Path) -> io::Result<Command> {
    scoped_command(Path::new("/usr/bin/gzip"), private_root, true)
}
fn scoped_command(executable: &Path, selected: &Path, writable: bool) -> io::Result<Command> {
    let executable = executable.canonicalize()?;
    let selected = selected.canonicalize()?;
    let quote = |path: &Path| -> io::Result<String> {
        let text = path
            .to_str()
            .ok_or_else(|| error("Sandboxpaden moeten UTF-8 zijn"))?;
        if text.chars().any(char::is_control) {
            return Err(error("Geen controletekens in sandboxpaden"));
        }
        serde_json::to_string(text).map_err(|e| error(e.to_string()))
    };
    // macOS dyld opens the root directory; literal "/" does not grant recursive data access.
    let mut policy = String::from(
        "(version 1)(deny default)(allow process-fork)(allow sysctl-read)(allow file-read-metadata)(allow file-read* (literal \"/\") (literal \"/dev/urandom\") (literal \"/dev/random\"))",
    );
    for runtime in [
        "/usr/bin",
        "/usr/lib",
        "/usr/libexec",
        "/usr/share",
        "/bin",
        "/sbin",
        "/System/Library",
        "/Library/Developer/CommandLineTools",
        "/Applications/Xcode.app/Contents/Developer",
        "/System/Volumes/Preboot/Cryptexes/OS/System/Library",
    ] {
        policy.push_str(&format!(
            "(allow file-read* file-map-executable process-exec (subpath {}))",
            quote(Path::new(runtime))?
        ));
    }
    policy.push_str(&format!("(allow file-read* file-map-executable process-exec (literal {}))(allow file-read* (subpath {}))", quote(&executable)?, quote(&selected)?));
    if writable {
        policy.push_str(&format!(
            "(allow file-write* (subpath {}))",
            quote(&selected)?
        ));
    }
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", &policy, "--"]).arg(executable);
    command
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    Ok(command)
}
