#[path = "../src/sandbox.rs"]
mod sandbox;
use std::{fs, io, os::unix::fs::PermissionsExt, path::Path, process::Command};

#[test]
fn archive_sandbox_writes_only_its_private_root() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("private");
    fs::create_dir(&root)?;
    fs::write(root.join("data"), "allowed")?;
    fs::write(temp.path().join("secret"), "private")?;
    let output = sandbox::archive_command(&root)?
        .arg("-cf")
        .arg(root.join("good.tar"))
        .arg("-C")
        .arg(&root)
        .arg("data")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = sandbox::archive_command(&root)?
        .arg("-cf")
        .arg(root.join("denied.tar"))
        .arg("-C")
        .arg(temp.path())
        .arg("secret")
        .output()?;
    assert!(!output.status.success());
    let escape = temp.path().join("escape.tar");
    let output = sandbox::archive_command(&root)?
        .arg("-cf")
        .arg(&escape)
        .arg("-C")
        .arg(&root)
        .arg("data")
        .output()?;
    assert!(!output.status.success());
    assert!(!escape.exists());
    assert_eq!(fs::read(temp.path().join("secret"))?, b"private");
    // Decompressor: reads/writes inside its root only.
    let packed = Command::new("/usr/bin/gzip")
        .arg("-c")
        .arg(root.join("data"))
        .output()?
        .stdout;
    fs::write(root.join("data.gz"), &packed)?;
    fs::write(temp.path().join("outside.gz"), &packed)?;
    let output = sandbox::decompress_command(&root)?
        .args(["-d", "-f"])
        .arg(root.join("data.gz"))
        .output()?;
    assert!(output.status.success());
    let output = sandbox::decompress_command(&root)?
        .args(["-d", "-f"])
        .arg(temp.path().join("outside.gz"))
        .output()?;
    assert!(!output.status.success());
    assert!(!temp.path().join("outside").exists());
    Ok(())
}

#[test]
fn native_example_and_sandbox_scope() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let selected = temp.path().join("é-selected");
    let secret = temp.path().join("secret");
    let marker = temp.path().join("must-not-write");
    fs::write(&selected, "selected")?;
    fs::write(&secret, "private")?;
    let binary = Path::new(env!("CARGO_BIN_EXE_vernier"));
    let output = sandbox::command(binary, &selected)?
        .arg(&selected)
        .arg("--smoke-test")
        .env("VERNIER_PLUGIN_API", "1")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let info: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(info["size"], 8);
    assert_eq!(info["type"], "file");
    assert!(info["permissions"].is_string());
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let script = temp.path().join("scope.py");
    let python = Path::new("/Library/Developer/CommandLineTools/usr/bin/python3");
    let script_text = format!(
        "#!{}\nimport socket,sys\nfrom pathlib import Path\nassert Path(sys.argv[1]).read_text() == 'selected'\nfor path,operation in [({},'read'), ({},'write'), (sys.argv[1],'write')]:\n    try:\n        if operation == 'read': Path(path).read_text()\n        else: Path(path).write_text('forbidden')\n    except PermissionError: pass\n    else: raise AssertionError('sandbox allowed '+operation+' '+path)\ntry:\n    socket.create_connection(('127.0.0.1',{}), timeout=1)\nexcept PermissionError: pass\nelse: raise AssertionError('network allowed')\nprint('scope denied correctly')\n",
        python.display(),
        serde_json::to_string(&secret.to_string_lossy())?,
        serde_json::to_string(&marker.to_string_lossy())?,
        listener.local_addr()?.port()
    );
    fs::write(&script, script_text)?;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
    let output = sandbox::command(&script, &selected)?
        .arg(&selected)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("scope denied correctly"));
    assert!(!marker.exists());
    assert_eq!(fs::read_to_string(selected)?, "selected");
    assert_eq!(fs::read_to_string(secret)?, "private");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let output = Command::new(binary)
        .env("VERNIER_PLUGIN_API", "2")
        .output()?;
    assert!(!output.status.success());
    Ok(())
}
