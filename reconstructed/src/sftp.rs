//! Bounded SFTP v3 directory listing over the system OpenSSH transport; no shell commands.
use crate::{
    operations::{Control, error},
    tools::Remote,
};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.wait();
    }
}
fn nonblocking(fd: std::os::fd::RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
struct Session<'a> {
    input: std::process::ChildStdin,
    output: std::process::ChildStdout,
    errors: fs::File,
    deadline: Instant,
    control: &'a Control,
}
impl Session<'_> {
    fn check(&self) -> io::Result<()> {
        self.control.check()?;
        if Instant::now() >= self.deadline || self.errors.metadata()?.len() > 4 * 1024 * 1024 {
            return Err(error("SFTP tijd-/uitvoerlimiet bereikt"));
        }
        Ok(())
    }
    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        if packet.len() > 1024 * 1024 {
            return Err(error("SFTP-pakket te groot"));
        }
        let mut bytes = (packet.len() as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(packet);
        let mut sent = 0;
        while sent < bytes.len() {
            self.check()?;
            match self.input.write(&bytes[sent..]) {
                Ok(0) => return Err(error("SFTP-invoer gesloten")),
                Ok(n) => sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    fn exact(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        let mut read = 0;
        while read < bytes.len() {
            self.check()?;
            match self.output.read(&mut bytes[read..]) {
                Ok(0) => return Err(error("SFTP-antwoord afgebroken")),
                Ok(n) => read += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    fn receive(&mut self) -> io::Result<Vec<u8>> {
        let mut length = [0; 4];
        self.exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        if length == 0 || length > 1024 * 1024 {
            return Err(error("Ongeldige SFTP-pakketlengte"));
        }
        let mut packet = vec![0; length];
        self.exact(&mut packet)?;
        Ok(packet)
    }
    fn request(&mut self, kind: u8, id: u32, argument: &[u8]) -> io::Result<Vec<u8>> {
        let mut packet = vec![kind];
        packet.extend_from_slice(&id.to_be_bytes());
        packet.extend_from_slice(&(argument.len() as u32).to_be_bytes());
        packet.extend_from_slice(argument);
        self.send(&packet)?;
        let response = self.receive()?;
        if response.get(1..5) != Some(id.to_be_bytes().as_slice()) {
            return Err(error("SFTP-antwoordnummer klopt niet"));
        }
        Ok(response)
    }
}
struct Packet<'a>(&'a [u8]);
impl<'a> Packet<'a> {
    fn take(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let bytes = self
            .0
            .get(..length)
            .ok_or_else(|| error("Afgebroken SFTP-veld"))?;
        self.0 = &self.0[length..];
        Ok(bytes)
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn string(&mut self) -> io::Result<&'a [u8]> {
        let length = self.u32()? as usize;
        self.take(length)
    }
}
fn names(packet: &[u8], listing: &mut String, count: &mut usize) -> io::Result<()> {
    let mut packet = Packet(packet);
    let amount = packet.u32()? as usize;
    if amount == 0 || amount > 10_002 {
        return Err(error("Ongeldig aantal SFTP-namen"));
    }
    for _ in 0..amount {
        let name =
            std::str::from_utf8(packet.string()?).map_err(|_| error("SFTP-naam is geen UTF-8"))?;
        packet.string()?; // The untrusted human-readable longname is deliberately ignored.
        let flags = packet.u32()?;
        if flags & !0x8000000f != 0 {
            return Err(error("Onbekende SFTP v3-attributen"));
        }
        let size = if flags & 1 != 0 {
            format!(
                "size={};",
                u64::from_be_bytes(packet.take(8)?.try_into().unwrap())
            )
        } else {
            String::new()
        };
        if flags & 2 != 0 {
            packet.take(8)?;
        }
        let mode = if flags & 4 != 0 {
            packet.u32()? & 0o170000
        } else {
            0
        };
        let modified = if flags & 8 != 0 {
            packet.u32()?;
            format!("modify={};", packet.u32()?)
        } else {
            String::new()
        };
        if flags & 0x80000000 != 0 {
            let extensions = packet.u32()?;
            if extensions > 64 {
                return Err(error("Te veel SFTP-attributen"));
            }
            for _ in 0..extensions {
                packet.string()?;
                packet.string()?;
            }
        }
        if name == "." || name == ".." {
            continue;
        }
        if name.is_empty()
            || name.len() > 4096
            || name.chars().any(char::is_control)
            || name.contains(['/', '\\', ':'])
        {
            return Err(error("Onveilige SFTP-naam"));
        }
        *count += 1;
        if *count > 10_000 {
            return Err(error("Meer dan 10.000 SFTP-items"));
        }
        listing.push_str(&format!(
            "type={};{size}{modified} {name}\r\n",
            match mode {
                0o040000 => "dir",
                0o100000 => "file",
                _ => "unsupported",
            }
        ));
        if listing.len() > 4 * 1024 * 1024 {
            return Err(error("SFTP-lijst groter dan 4 MiB"));
        }
    }
    if !packet.0.is_empty() {
        return Err(error("Onverwachte SFTP-pakketrest"));
    }
    Ok(())
}
fn listing(mut command: Command, path: &str, control: &Control) -> io::Result<String> {
    control.check()?;
    let mut errors = tempfile::tempfile()?;
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(errors.try_clone()?))
        .process_group(0)
        .spawn()?;
    let mut process = Process(child);
    let input = process.0.stdin.take().unwrap();
    let output = process.0.stdout.take().unwrap();
    nonblocking(input.as_raw_fd())?;
    nonblocking(output.as_raw_fd())?;
    let mut session = Session {
        input,
        output,
        errors: errors.try_clone()?,
        deadline: Instant::now() + Duration::from_secs(120),
        control,
    };
    let result = (|| {
        session.send(&[1, 0, 0, 0, 3])?;
        let version = session.receive()?;
        if version.get(..5) != Some(&[2, 0, 0, 0, 3]) {
            return Err(error("Server biedt geen SFTP v3"));
        }
        let response = session.request(11, 1, path.as_bytes())?;
        if response[0] != 102 {
            return Err(error("SFTP-map openen geweigerd"));
        }
        let mut packet = Packet(&response[5..]);
        let handle = packet.string()?.to_vec();
        if handle.is_empty() || handle.len() > 65_536 || !packet.0.is_empty() {
            return Err(error("Ongeldig SFTP-mapantwoord"));
        }
        let mut result = String::new();
        let mut count = 0;
        for id in 2..=10_003 {
            let response = session.request(12, id, &handle)?;
            if response[0] == 101 {
                if Packet(&response[5..]).u32()? != 1 {
                    return Err(error("SFTP-map lezen geweigerd"));
                }
                let response = session.request(4, id + 1, &handle)?;
                if response[0] != 101 || Packet(&response[5..]).u32()? != 0 {
                    return Err(error("SFTP-map sluiten mislukt"));
                }
                return Ok(result);
            }
            if response[0] != 104 {
                return Err(error("Onverwacht SFTP-mapantwoord"));
            }
            names(&response[5..], &mut result, &mut count)?;
        }
        Err(error("Te veel SFTP-antwoorden"))
    })();
    drop(session);
    drop(process);
    result.map_err(|e| {
        let _ = errors.rewind();
        let mut details = String::new();
        let _ = errors.take(16 * 1024).read_to_string(&mut details);
        error(format!("{e}\n{details}"))
    })
}
pub fn list(remote: &Remote, control: &Control) -> io::Result<String> {
    crate::tools::validate_remote(remote)?;
    let mut command = Command::new("/usr/bin/ssh");
    command.args([
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oConnectTimeout=10",
        "-oClearAllForwardings=yes",
        "-T",
    ]);
    if let Some(port) = remote.port {
        command.args(["-p", &port.to_string()]);
    }
    command.args(["-s", "--", &remote.server, "sftp"]);
    listing(command, &remote.path, control)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_and_oversized_protocol_processes_are_stopped() {
        let mut oversized = Command::new("/bin/sh");
        oversized.args(["-c", "printf '\\377\\377\\377\\377'; sleep 30"]);
        let started = Instant::now();
        assert!(
            listing(oversized, "/", &Control::default())
                .unwrap_err()
                .to_string()
                .contains("pakketlengte")
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        let control = std::sync::Arc::new(Control::default());
        let cancel = control.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancel
                .cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let mut stalled = Command::new("/bin/sh");
        stalled.args(["-c", "sleep 30"]);
        let started = Instant::now();
        assert!(listing(stalled, "/", &control).is_err());
        thread.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn structured_local_server_handles_spaces_unicode_links_and_bad_packets() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        fs::write(temp.path().join("é space.txt"), "data")?;
        fs::write(temp.path().join(".hidden"), "")?; // Listed; the browser filters dot entries in its view.
        fs::create_dir(temp.path().join("folder"))?;
        std::os::unix::fs::symlink("é space.txt", temp.path().join("link"))?;
        let c = Control::default();
        let result = listing(
            Command::new("/usr/libexec/sftp-server"),
            temp.path().to_str().unwrap(),
            &c,
        )?;
        assert!(result.contains("type=file;size=4;modify="));
        assert!(result.contains(" é space.txt"));
        assert!(result.contains(" .hidden\r\n"));
        assert!(result.contains("type=dir;"));
        assert!(result.contains("type=unsupported;"));
        assert!(
            listing(
                Command::new("/usr/libexec/sftp-server"),
                temp.path().join("missing").to_str().unwrap(),
                &c
            )
            .is_err()
        );
        for bytes in [&[][..], &[0, 0, 0, 1][..], &[255, 255, 255, 255][..]] {
            assert!(names(bytes, &mut String::new(), &mut 0).is_err());
        }
        c.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(listing(Command::new("/usr/libexec/sftp-server"), "/", &c).is_err());
        assert_eq!(fs::read_to_string(temp.path().join("é space.txt"))?, "data");
        Ok(())
    }
}
