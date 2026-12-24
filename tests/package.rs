use std::{fs, io, process::Command};

#[test]
fn distribution_requires_credentials_and_publication_does_not_clobber() -> io::Result<()> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/package-app.sh");
    assert!(
        Command::new("/bin/sh")
            .args(["-n", script])
            .status()?
            .success()
    );
    let result = Command::new("/bin/sh")
        .arg(script)
        .env_remove("DEVELOPER_ID_APPLICATION")
        .env_remove("NOTARY_PROFILE")
        .output()?;
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("DEVELOPER_ID_APPLICATION"));
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("archive");
    let target = temp.path().join("target");
    let directory = temp.path().join("directory");
    fs::write(&source, "complete archive")?;
    fs::create_dir(&directory)?;
    assert!(
        !Command::new("/bin/link")
            .arg(&source)
            .arg(&directory)
            .output()?
            .status
            .success()
    );
    assert_eq!(fs::read_dir(directory)?.count(), 0);
    assert!(
        Command::new("/bin/link")
            .arg(&source)
            .arg(&target)
            .status()?
            .success()
    );
    fs::remove_file(&source)?;
    fs::write(&source, "replacement archive")?;
    assert!(
        !Command::new("/bin/link")
            .arg(&source)
            .arg(&target)
            .output()?
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(target)?, "complete archive");
    Ok(())
}
