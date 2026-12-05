use crate::{
    files,
    operations::{self as ops, Control, error},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub enum View {
    Text(String),
    Image { size: [usize; 2], rgba: Vec<u8> },
}
pub fn view(path: &Path) -> io::Result<View> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(error("Viewer vereist een gewoon bestand"));
    }
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&extension.as_str()) {
        if fs::metadata(path)?.len() > 32 * 1024 * 1024 {
            return Err(error("Afbeelding groter dan 32 MiB"));
        }
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let pixels = reader
            .decode()
            .map_err(|e| error(e.to_string()))?
            .to_rgba8();
        return Ok(View::Image {
            size: [pixels.width() as usize, pixels.height() as usize],
            rgba: pixels.into_raw(),
        });
    }
    if let Ok((text, truncated)) = files::read_preview(path) {
        return Ok(View::Text(format!(
            "UTF-8{}\n\n{text}",
            if truncated {
                " — afgekapt op 256 KiB"
            } else {
                ""
            }
        )));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(files::PREVIEW_LIMIT as u64)
        .read_to_end(&mut bytes)?;
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        });
        let text: String = char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        return Ok(View::Text(format!(
            "UTF-16 (BOM), maximaal 256 KiB; ongeldige tekens vervangen\n\n{text}"
        )));
    }
    let mut text =
        String::from("Hexviewer — maximaal de eerste 16 KiB; bestand wordt niet uitgevoerd\n\n");
    for (line, chunk) in bytes[..bytes.len().min(16 * 1024)].chunks(16).enumerate() {
        text.push_str(&format!(
            "{:08x}  {:48}  {}\n",
            line * 16,
            chunk
                .iter()
                .map(|b| format!("{b:02x} "))
                .collect::<String>(),
            chunk
                .iter()
                .map(|b| if b.is_ascii_graphic() || *b == b' ' {
                    *b as char
                } else {
                    '.'
                })
                .collect::<String>()
        ));
    }
    Ok(View::Text(text))
}

pub fn zip_list(path: &Path, c: &Control) -> io::Result<String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?).map_err(|e| error(e.to_string()))?;
    let mut result = format!("ZIP: {} items\n", zip.len());
    for index in 0..zip.len().min(10_000) {
        c.check()?;
        let file = zip.by_index_raw(index).map_err(|e| error(e.to_string()))?;
        result.push_str(&format!("{:>12}  {}\n", file.size(), crate::encoding::zip_name(file.name_raw())));
        if result.len() > 1024 * 1024 {
            result.push_str("\nLijst afgekapt op 1 MiB\n");
            break;
        }
    }
    if zip.len() > 10_000 {
        result.push_str("\nAlleen de eerste 10.000 items getoond\n");
    }
    Ok(result)
}

// No Debug/Serialize: this value must never enter reports or settings.
#[derive(Clone)]
pub struct ZipPassword(std::sync::Arc<zeroize::Zeroizing<String>>);
impl ZipPassword {
    pub fn new(value: &str) -> io::Result<Self> {
        if value.is_empty() || value.len() > 1024 {
            return Err(error("ZIP-wachtwoord vereist 1–1024 bytes"));
        }
        Ok(Self(std::sync::Arc::new(zeroize::Zeroizing::new(
            value.into(),
        ))))
    }
    pub fn text(&self) -> &str {
        &self.0
    }
}

pub fn zip_create(
    sources: &[PathBuf],
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
    password: Option<&ZipPassword>,
) -> io::Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    c.check()?;
    if sources.is_empty() {
        return Err(error("Selecteer bestanden/mappen"));
    }
    if password.is_some_and(|p| p.text().chars().count() < 12) {
        return Err(error(
            "Gebruik minimaal 12 tekens voor een nieuwe versleutelde ZIP",
        ));
    }
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error("ZIP-doel bestaat al; kies een andere naam"));
    }
    let target_parent = destination.parent().unwrap().canonicalize()?;
    for source in sources {
        if target_parent.starts_with(source.canonicalize()?) {
            return Err(error(
                "Archief mag niet binnen een geselecteerde bronmap liggen",
            ));
        }
    }
    let temp = tempfile::NamedTempFile::new_in(&target_parent)?;
    let mut writer = zip::ZipWriter::new(temp);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let options = if let Some(password) = password {
        options.with_aes_encryption(zip::AesMode::Aes256, password.text())
    } else {
        options
    };
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut files = 0;
    for source in sources {
        for path in ops::walk(source, c)? {
            c.check()?;
            let meta = fs::symlink_metadata(&path)?;
            if !meta.is_file() && !meta.is_dir() {
                return Err(error("ZIP maken volgt geen symlinks/speciale bestanden"));
            }
            let name = path
                .strip_prefix(source.parent().unwrap())
                .unwrap()
                .to_str()
                .ok_or_else(|| error("ZIP vereist UTF-8-namen"))?;
            if !names.insert(name.to_lowercase()) {
                return Err(error("Dubbele archiefnaam"));
            }
            if names.len() > 100_000 {
                return Err(error("Meer dan 100.000 archiefitems"));
            }
            if meta.is_dir() {
                writer
                    .add_directory(format!("{name}/"), options.unix_permissions(0o755))
                    .map_err(|e| error(e.to_string()))?;
            } else {
                writer
                    .start_file(name, options)
                    .map_err(|e| error(e.to_string()))?;
                if meta.len() > 512 * 1024 * 1024 || meta.len() > 4 * 1024 * 1024 * 1024 - total {
                    return Err(error("ZIP-limiet: 512 MiB/bestand, 4 GiB totaal"));
                }
                let mut input = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&path)?;
                let version = ops::file_version(&meta);
                if version != ops::file_version(&input.metadata()?) {
                    return Err(error("ZIP-bron gewijzigd"));
                }
                let mut bounded = (&mut input).take(meta.len());
                let mut written = 0;
                let mut buffer = vec![0; 256 * 1024];
                loop {
                    c.check()?;
                    let n = bounded.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    writer.write_all(&buffer[..n])?;
                    written += n as u64;
                    c.bytes.fetch_add(n as u64, Ordering::Relaxed);
                }
                if written != meta.len()
                    || version != ops::file_version(&input.metadata()?)
                    || version != ops::file_version(&fs::symlink_metadata(&path)?)
                {
                    return Err(error("ZIP-bron gewijzigd tijdens lezen"));
                }
                total += written;
                files += 1;
            }
        }
    }
    if password.is_some() && files == 0 {
        return Err(error(
            "Een versleutelde ZIP vereist minimaal één bestand; mapnamen zijn niet versleuteld",
        ));
    }
    let temp = writer.finish().map_err(|e| error(e.to_string()))?;
    temp.as_file().sync_all()?;
    c.check()?;
    temp.persist_noclobber(destination).map_err(|e| e.error)?;
    Ok(format!("ZIP gemaakt: {}", destination.display()))
}

pub(crate) fn zip_encryption_complete(
    entry: &zip::read::ZipFile<'_, fs::File>,
    mut file: &fs::File,
) -> io::Result<()> {
    // Decoder EOF is not necessarily cipher EOF (trailing data, or empty Stored AES).
    // The archive reads an unbuffered try_clone sharing this descriptor's offset.
    if entry.encrypted()
        && Some(file.stream_position()?) != entry.data_start().checked_add(entry.compressed_size())
    {
        return Err(error(
            "Versleutelde ZIP-data niet volledig geverifieerd; lege AES-Stored-leden worden niet ondersteund",
        ));
    }
    Ok(())
}

pub fn zip_extract(
    source: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    zip_extract_selected(source, destination, protected, c, None, None)
}

pub fn zip_extract_selected(
    source: &Path,
    destination: &Path,
    protected: &[PathBuf],
    c: &Control,
    selection: Option<(&[PathBuf], ops::FileVersion)>,
    password: Option<&ZipPassword>,
) -> io::Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    c.check()?;
    if selection.is_some_and(|(paths, _)| {
        paths.is_empty()
            || paths.iter().any(|p| {
                p.as_os_str().is_empty()
                    || p.components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
            })
    }) {
        return Err(error("Ongeldige archiefselectie"));
    }
    files::writable(destination, protected)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error(
            "Uitpakken vereist een nieuwe doelmap; bestaande bestanden worden nooit overschreven",
        ));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)?;
    let before = file.metadata()?;
    if !before.is_file()
        || selection.is_some_and(|(_, version)| version != ops::file_version(&before))
    {
        return Err(error(
            "Archief gewijzigd of geen gewoon bestand; opnieuw openen",
        ));
    }
    let mut zip = zip::ZipArchive::new(file.try_clone()?).map_err(|e| error(e.to_string()))?;
    let selected: BTreeMap<_, _> = selection
        .into_iter()
        .flat_map(|(paths, _)| {
            paths
                .iter()
                .enumerate()
                .map(|(index, path)| (path.as_path(), index))
        })
        .collect();
    let mut matched = BTreeSet::new();
    if zip.len() > 100_000 {
        return Err(error("Archief bevat meer dan 100.000 items"));
    }
    let stage = tempfile::tempdir_in(destination.parent().unwrap())?;
    let mut total = 0_u64;
    let mut seen = BTreeSet::new();
    for index in 0..zip.len() {
        c.check()?;
        let entry = zip.by_index_raw(index).map_err(|e| error(e.to_string()))?;
        let name = crate::archive::name(&entry)?;
        let key = name.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            return Err(error("Dubbele naam in archief"));
        }
        if selection.is_some() {
            let matches: Vec<_> = name
                .ancestors()
                .filter_map(|path| selected.get(&path).copied())
                .collect();
            if matches.is_empty() {
                continue;
            }
            matched.extend(matches);
        }
        if entry.size() > 512 * 1024 * 1024 {
            return Err(error("Archieflid groter dan 512 MiB"));
        }
        drop(entry);
        let mut entry = match password {
            Some(password) => zip.by_index_decrypt(index, password.text().as_bytes()),
            None => zip.by_index(index),
        }
        .map_err(|e| error(e.to_string()))?;
        let path = stage.path().join(name);
        if entry.is_dir() {
            if entry.size() != 0 || entry.read(&mut [0u8; 1])? != 0 {
                return Err(error("ZIP-map bevat onverwachte data"));
            }
            zip_encryption_complete(&entry, &file)?;
            fs::create_dir_all(&path)?;
            continue;
        }
        fs::create_dir_all(path.parent().unwrap())?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let mut buffer = vec![0; 256 * 1024];
        let mut written = 0;
        loop {
            c.check()?;
            let n = entry.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            written += n as u64;
            if total > 4 * 1024 * 1024 * 1024 || written > 512 * 1024 * 1024 {
                return Err(error(
                    "Uitpaklimiet overschreden (4 GiB totaal / 512 MiB per bestand)",
                ));
            }
            output.write_all(&buffer[..n])?;
            c.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        if written != entry.size() {
            return Err(error("Onjuiste uitgepakte bestandsgrootte"));
        }
        zip_encryption_complete(&entry, &file)?;
        output.sync_all()?;
    }
    if selection.is_some_and(|(paths, _)| matched.len() != paths.len()) {
        return Err(error("Archiefselectie niet volledig gevonden"));
    }
    if ops::file_version(&before) != ops::file_version(&file.metadata()?) {
        return Err(error("Archief gewijzigd tijdens uitpakken"));
    }
    c.check()?;
    files::move_file(stage.path(), destination, protected)?;
    Ok(format!("ZIP uitgepakt: {}", destination.display()))
}

/// Only owned children are terminated; output is bounded and no shell interpolation is used.
pub fn command(command: Command, input: &[u8], c: &Control) -> io::Result<String> {
    command_timeout(command, input, c, 120)
}

/// [`command`] with a longer time limit, for conversions of large local archives.
pub fn command_timeout(command: Command, input: &[u8], c: &Control, seconds: u64) -> io::Result<String> {
    let (status, out, err) = command_result(command, input, c, seconds)?;
    if !status.success() {
        return Err(error(format!(
            "Externe taak mislukt ({status}): {err}{out}"
        )));
    }
    Ok(format!("{out}{err}"))
}

fn command_result(
    mut command: Command,
    input: &[u8],
    c: &Control,
    seconds: u64,
) -> io::Result<(std::process::ExitStatus, String, String)> {
    use std::os::unix::process::CommandExt;
    c.check()?;
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut stdin = tempfile::tempfile()?;
    stdin.write_all(input)?;
    stdin.rewind()?;
    command
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stderr.try_clone()?))
        .process_group(0);
    let mut child = command.spawn()?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if c.cancelled.load(Ordering::Relaxed)
            || start.elapsed() > Duration::from_secs(seconds)
            || stdout.metadata()?.len() + stderr.metadata()?.len() > 4 * 1024 * 1024
        {
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
            return Err(error(
                format!("Externe taak geannuleerd of tijd-/uitvoerlimiet bereikt ({seconds} s / 4 MiB)"),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if stdout.metadata()?.len() + stderr.metadata()?.len() > 4 * 1024 * 1024 {
        return Err(error(
            "Externe taak produceerde meer dan 4 MiB; uitvoer niet als volledig resultaat getoond",
        ));
    }
    stdout.rewind()?;
    stderr.rewind()?;
    let mut out = String::new();
    let mut err = String::new();
    stdout.take(4 * 1024 * 1024).read_to_string(&mut out)?;
    stderr.take(4 * 1024 * 1024).read_to_string(&mut err)?;
    Ok((status, out, err))
}

fn text_snapshots(paths: &[&Path], c: &Control) -> io::Result<(tempfile::TempDir, Vec<PathBuf>)> {
    use std::os::unix::fs::OpenOptionsExt;
    let directory = tempfile::tempdir()?;
    let mut snapshots = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        c.check()?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let before = file.metadata()?;
        if !before.is_file() || before.len() > 1024 * 1024 {
            return Err(error(
                "Tekstvergelijking/merge vereist gewone UTF-8-bestanden van maximaal 1 MiB",
            ));
        }
        let mut text = String::new();
        (&file).take(1024 * 1024 + 1).read_to_string(&mut text)?;
        if ops::file_version(&before) != ops::file_version(&file.metadata()?) {
            return Err(error("Bestand gewijzigd tijdens lezen; probeer opnieuw"));
        }
        let snapshot = directory.path().join(index.to_string());
        let document = crate::editor::Document::from_text(snapshot.clone(), text)?;
        fs::write(&snapshot, document.text)?;
        snapshots.push(snapshot);
    }
    Ok((directory, snapshots))
}

pub fn text_diff(left: &Path, right: &Path, c: &Control) -> io::Result<String> {
    let (_directory, snapshots) = text_snapshots(&[left, right], c)?;
    let mut cmd = Command::new("/usr/bin/diff");
    cmd.env("LC_ALL", "C")
        .args(["-u", "-L", "Bron", "-L", "Doel", "--"])
        .args(&snapshots);
    let (status, out, err) = command_result(cmd, &[], c, 120)?;
    if !matches!(status.code(), Some(0 | 1)) || !err.is_empty() {
        return Err(error(format!(
            "Tekstvergelijking mislukt ({status}): {err}"
        )));
    }
    Ok(if status.success() {
        "Teksten zijn bytegelijk.".into()
    } else {
        out
    })
}

pub fn text_merge(
    left: &Path,
    base: &Path,
    right: &Path,
    c: &Control,
) -> io::Result<(String, bool)> {
    let (_directory, snapshots) = text_snapshots(&[left, base, right], c)?;
    let mut cmd = Command::new("/usr/bin/diff3");
    cmd.env("LC_ALL", "C")
        .args(["-m", "-L", "Bron", "-L", "Basis", "-L", "Doel", "--"])
        .args(&snapshots);
    let (status, out, err) = command_result(cmd, &[], c, 120)?;
    if !matches!(status.code(), Some(0 | 1)) || !err.is_empty() {
        return Err(error(format!("Driewegmerge mislukt ({status}): {err}")));
    }
    Ok((out, !status.success()))
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Protocol {
    Sftp,
    Ftps,
    Ftp,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RemoteAction {
    List,
    Browse,
    Download,
    Upload,
    Mkdir,
    /// Append to an existing, smaller local partial file (FTP REST / SFTP reget).
    Resume,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    Binary,
    Ascii,
    Auto,
}
/// FTP(S) only; SFTP has no ASCII mode and always transfers binary.
#[derive(Clone, PartialEq, Eq)]
pub struct Transfer {
    pub mode: TransferMode,
    /// Comma-separated extensions that Auto transfers as ASCII.
    pub ascii_extensions: String,
}
impl Default for Transfer {
    fn default() -> Self {
        Self {
            mode: TransferMode::Binary,
            ascii_extensions: "txt,htm,html,css,js,xml,csv,ini,sh,bat".into(),
        }
    }
}
impl Transfer {
    pub fn ascii_for(&self, path: &str) -> bool {
        match self.mode {
            TransferMode::Binary => false,
            TransferMode::Ascii => true,
            TransferMode::Auto => Path::new(path).extension().is_some_and(|extension| {
                let extension = extension.to_string_lossy().to_lowercase();
                self.ascii_extensions.split(',').any(|item| {
                    item.trim()
                        .trim_start_matches('.')
                        .eq_ignore_ascii_case(&extension)
                })
            }),
        }
    }
}
#[derive(Clone)]
pub struct Remote {
    pub protocol: Protocol,
    pub server: String,
    pub port: Option<std::num::NonZeroU16>,
    pub use_netrc: bool,
    pub ca_file: Option<PathBuf>,
    pub path: String,
    pub action: RemoteAction,
    pub local: PathBuf,
    /// Boxed so `Work`/`Dialog` stay small (clippy large_enum_variant).
    pub transfer: Box<Transfer>,
}
pub(crate) fn quote_sftp(text: &str) -> io::Result<String> {
    if text.contains(['\n', '\r', '\0']) || text.contains(['*', '?', '[', ']']) {
        return Err(error("SFTP-pad bevat control- of wildcardtekens"));
    }
    Ok(format!(
        "\"{}\"",
        text.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
fn sftp_batch(
    action: RemoteAction,
    local: &Path,
    transfer: &str,
    destination: &str,
) -> io::Result<String> {
    let path = quote_sftp(transfer)?;
    let local = || {
        quote_sftp(local.to_str().ok_or_else(|| {
            error("SFTP vereist een UTF-8 lokaal pad; geen verliesgevende padconversie")
        })?)
    };
    Ok(match action {
        RemoteAction::Browse => {
            return Err(error(
                "SFTP-bladeren gebruikt de gestructureerde protocolroute",
            ));
        }
        RemoteAction::List => format!("ls -la {path}\n"),
        RemoteAction::Mkdir => format!("mkdir {path}\n"),
        RemoteAction::Download => format!("get {path} {}\n", local()?),
        RemoteAction::Resume => format!("reget {path} {}\n", local()?),
        RemoteAction::Upload => format!(
            "put {} {path}\nrename {path} {}\n",
            local()?,
            quote_sftp(destination)?
        ),
    })
}

pub fn validate_remote(remote: &Remote) -> io::Result<()> {
    if matches!(remote.action, RemoteAction::Browse | RemoteAction::Mkdir)
        && !remote.path.ends_with('/')
    {
        return Err(error(
            "Bladeren vereist een map eindigend op /; FTP(S) moet MLSD ondersteunen",
        ));
    }
    if remote.server.is_empty()
        || !remote
            .server
            .chars()
            .all(|x| x.is_ascii_alphanumeric() || "@._-".contains(x))
        || remote.server.starts_with('-')
    {
        return Err(error(
            "Server moet host of user@host zijn, zonder opties/pad/wachtwoord",
        ));
    }
    if !remote.path.starts_with('/') || remote.path.chars().any(char::is_control) {
        return Err(error(
            "Gebruik een absoluut extern pad zonder controletekens",
        ));
    }
    if matches!(remote.action, RemoteAction::Upload | RemoteAction::Resume)
        && (remote.path.ends_with('/') || Path::new(&remote.path).file_name().is_none())
    {
        return Err(error(
            "Upload/hervatten vereist een extern bestandspad, geen map",
        ));
    }
    if remote.protocol != Protocol::Sftp && remote.server.contains('@') {
        return Err(error(
            "FTP/FTPS: alleen hostnaam, geen gebruikersnaam of wachtwoord",
        ));
    }
    if remote
        .ca_file
        .as_ref()
        .is_some_and(|p| remote.protocol != Protocol::Ftps || !p.is_absolute())
    {
        return Err(error("CA-bundel vereist FTPS en een absoluut pad"));
    }
    Ok(())
}

pub fn remote(remote: &Remote, protected: &[PathBuf], c: &Control) -> io::Result<String> {
    remote_inner(remote, protected, c, None)
}
pub(crate) fn download_exact(
    remote: &Remote,
    size: u64,
    protected: &[PathBuf],
    c: &Control,
) -> io::Result<String> {
    if remote.action != RemoteAction::Download {
        return Err(error("Begrensde download vereist Download"));
    }
    remote_inner(remote, protected, c, Some(size))
}
fn limit_download(command: &mut Command, expected: Option<u64>) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    if let Some(size) = expected {
        let mut limits = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limits) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let limit = size.max(4 * 1024 * 1024).min(limits.rlim_max);
        // Only the child is limited; the 4 MiB floor also accommodates command diagnostics.
        unsafe {
            command.pre_exec(move || {
                let limits = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limits) != 0
                    || libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR
                {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    Ok(())
}
/// Current remote size of a regular file, from a fresh parent listing (MLSD / SFTP v3).
fn remote_file_size(remote: &Remote, c: &Control) -> io::Result<u64> {
    let (parent, name) = remote
        .path
        .rsplit_once('/')
        .ok_or_else(|| error("Geen externe bovenliggende map"))?;
    let mut listing = remote.clone();
    listing.path = format!("{parent}/");
    let browser = crate::remote_browser::Browser::load(listing, c)?;
    browser
        .entries
        .iter()
        .find(|entry| entry.name == name && entry.directory == Some(false))
        .and_then(|entry| entry.size)
        .ok_or_else(|| error("Extern bestand ontbreekt of heeft geen bekende grootte; niet hervat"))
}
/// Only an explicitly chosen, regular, strictly smaller local file may be appended to.
pub(crate) fn resume_guard(
    local: &Path,
    remote_size: u64,
    protected: &[PathBuf],
) -> io::Result<u64> {
    files::writable(local, protected)?;
    let meta = fs::symlink_metadata(local)
        .map_err(|e| error(format!("Gedeeltelijk lokaal bestand niet gevonden: {e}")))?;
    if !meta.is_file() {
        return Err(error(
            "Hervatten vereist een gewoon lokaal bestand (geen link of map)",
        ));
    }
    if meta.len() >= remote_size {
        return Err(error(format!(
            "Lokaal bestand ({} bytes) is niet kleiner dan extern ({remote_size} bytes); hervatten geweigerd, niets gewijzigd",
            meta.len()
        )));
    }
    Ok(meta.len())
}
fn remote_inner(
    remote: &Remote,
    protected: &[PathBuf],
    c: &Control,
    expected: Option<u64>,
) -> io::Result<String> {
    validate_remote(remote)?;
    let resume = if remote.action == RemoteAction::Resume {
        let size = remote_file_size(remote, c)?;
        let partial = resume_guard(&remote.local, size, protected)?;
        c.status(format!(
            "Hervatten vanaf {partial} van {size} bytes: {}",
            remote.path
        ));
        Some(size)
    } else {
        None
    };
    // REST offsets and size checks are byte-exact, so planned/bounded transfers stay binary.
    let ascii = remote.protocol != Protocol::Sftp
        && expected.is_none()
        && matches!(remote.action, RemoteAction::Download | RemoteAction::Upload)
        && remote.transfer.ascii_for(&remote.path);
    if remote.action == RemoteAction::Browse && remote.protocol == Protocol::Sftp {
        return Ok(format!(
            "Netwerktaak voltooid\n{}",
            crate::sftp::list(remote, c)?
        ));
    }
    let ca = if let Some(path) = &remote.ca_file {
        Some(
            text_snapshots(&[path], c)
                .map_err(|e| error(format!("CA-bundel niet gelezen: {e}")))?,
        )
    } else {
        None
    };
    let mut download = None;
    if remote.action == RemoteAction::Download {
        files::writable(&remote.local, protected)?;
        if fs::symlink_metadata(&remote.local).is_ok() {
            return Err(error("Downloadbestemming bestaat al"));
        }
        download = Some(tempfile::NamedTempFile::new_in(
            remote
                .local
                .parent()
                .ok_or_else(|| error("Geen lokale doelmap"))?,
        )?);
    }
    if remote.action == RemoteAction::Upload && !fs::symlink_metadata(&remote.local)?.is_file() {
        return Err(error("Upload vereist een gewoon bestand"));
    }
    let upload = if remote.action == RemoteAction::Upload {
        let snapshot = tempfile::Builder::new()
            .prefix("vernier-upload-")
            .rand_bytes(24)
            .tempdir()?;
        let local = snapshot.path().join("payload");
        ops::copy_one(&remote.local, &local, ops::Conflict::Stop, protected, c)?;
        let stage = Path::new(&remote.path)
            .parent()
            .ok_or_else(|| error("Geen externe doelmap"))?
            .join(format!(
                ".{}.part",
                snapshot.path().file_name().unwrap().to_string_lossy()
            ))
            .to_string_lossy()
            .into_owned();
        c.status(format!(
            "Upload naar staging {}:{stage}; daarna publiceren",
            remote.server
        ));
        c.record(format!(
            "Upload-staging: {stage}; publicatiedoel: {}",
            remote.path
        ));
        Some((snapshot, local, stage))
    } else {
        None
    };
    let local = upload
        .as_ref()
        .map(|(_, local, _)| local.as_path())
        .or_else(|| download.as_ref().map(|t| t.path()))
        .unwrap_or(&remote.local);
    let transfer_path = upload
        .as_ref()
        .map(|(_, _, stage)| stage.as_str())
        .unwrap_or(&remote.path);
    let result = if remote.protocol == Protocol::Sftp {
        let mut cmd = Command::new("/usr/bin/sftp");
        if let Some(port) = remote.port {
            cmd.args(["-P", &port.to_string()]);
        }
        cmd.args([
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=10",
            "-b",
            "-",
            "--",
            &remote.server,
        ]);
        let batch = sftp_batch(remote.action, local, transfer_path, &remote.path)?;
        limit_download(&mut cmd, expected.or(resume))?;
        command(cmd, batch.as_bytes(), c)
    } else {
        // .netrc/anonymous authentication; no passwords saved or placed in process arguments.
        let encoded: String = transfer_path
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        let port = remote.port.map(|p| format!(":{p}")).unwrap_or_default();
        // FTP URLs need a second slash for an absolute path rather than the login directory.
        let url = format!("ftp://{}{port}/{encoded}", remote.server);
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "10",
            "--max-time",
            "110",
            "--proto",
            "=ftp",
            "--url",
            &url,
        ]);
        if remote.use_netrc {
            cmd.arg("--netrc");
        }
        if remote.server == "localhost"
            || remote
                .server
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        {
            cmd.args(["--noproxy", "*"]);
        }
        if remote.protocol == Protocol::Ftps {
            cmd.arg("--ssl-reqd");
            if let Some((_, snapshots)) = &ca {
                cmd.arg("--cacert").arg(&snapshots[0]);
            }
        }
        match remote.action {
            RemoteAction::Browse => { cmd.args(["--request", "MLSD"]); }
            RemoteAction::Mkdir => { cmd.arg("--quote").arg(format!("MKD {}", remote.path)); cmd.arg("--head"); }
            RemoteAction::List => {
                cmd.arg("--list-only");
            }
            RemoteAction::Download => {
                cmd.arg("--output").arg(local);
            }
            RemoteAction::Resume => {
                cmd.args(["--continue-at", "-", "--output"]).arg(local);
            }
            RemoteAction::Upload => {
                cmd.arg("--upload-file").arg(local);
                // curl runs "-" quote commands only after a successful transfer.
                cmd.arg("--quote").arg(format!("-RNFR {transfer_path}"));
                cmd.arg("--quote").arg(format!("-RNTO {}", remote.path));
            }
        }
        if ascii {
            cmd.arg("--use-ascii");
        }
        limit_download(&mut cmd, expected.or(resume))?;
        command(cmd, &[], c)
    }.map_err(|e| if let Some((_, _, stage)) = &upload { error(format!("{e}\nUpload niet bevestigd. Controleer staging {stage} en einddoel {}: bij een verloren antwoord na hernoemen kan publicatie al gebeurd zijn. Geen automatische verwijdering of rollback.", remote.path)) } else { e })?;
    if upload.is_some() {
        c.record(format!("Server bevestigde publicatie: {}", remote.path));
    }
    if let Some(size) = resume {
        // The partial stays in place on any failure: it was the user's explicit choice.
        let file = fs::OpenOptions::new().append(true).open(&remote.local)?;
        file.sync_all()?;
        let local = file.metadata()?.len();
        let now = remote_file_size(remote, c)?;
        if local != size || now != size {
            return Err(error(format!(
                "Hervatten onvolledig of extern gewijzigd: lokaal {local}, extern vooraf {size}, nu {now} bytes; lokaal bestand niet verwijderd"
            )));
        }
        c.record(format!(
            "Hervatten voltooid en grootte gecontroleerd: {}",
            remote.local.display()
        ));
    }
    if let Some(temp) = download {
        if expected.is_some_and(|size| {
            temp.as_file()
                .metadata()
                .map(|m| m.len() != size)
                .unwrap_or(true)
        }) {
            return Err(error("Downloadgrootte wijkt af van het bevestigde plan"));
        }
        temp.as_file().sync_all()?;
        c.check()?;
        temp.persist_noclobber(&remote.local).map_err(|e| e.error)?;
    }
    Ok(format!("Netwerktaak voltooid\n{result}"))
}

pub fn example_plugin() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/nonexistent-vernier"))
}

pub fn file_info(path: &Path) -> io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    if !path.is_absolute() {
        return Err(error("Plugin vereist een absoluut geselecteerd pad"));
    }
    let meta = fs::symlink_metadata(path)?;
    let target = if meta.is_symlink() {
        Some(fs::read_link(path)?.to_string_lossy().into_owned())
    } else {
        None
    };
    serde_json::to_string_pretty(&serde_json::json!({
        "path": path.to_string_lossy(), "size": meta.len(),
        "type": if meta.is_symlink() { "symlink" } else if meta.is_dir() { "directory" } else if meta.is_file() { "file" } else { "special" },
        "permissions": format!("{:04o}", meta.mode() & 0o7777),
        "uid": meta.uid(), "gid": meta.gid(), "device": meta.dev(), "inode": meta.ino(),
        "modified_unix": meta.mtime(), "modified_nanoseconds": meta.mtime_nsec(), "symlink_target": target,
    })).map_err(|e| error(e.to_string()))
}

pub fn plugin(
    executable: &Path,
    selected: &Path,
    restricted: bool,
    c: &Control,
) -> io::Result<String> {
    let executable = executable.canonicalize()?;
    if !executable.is_file()
        || executable
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(error(
            "Selecteer een vertrouwde native executable/script; geen Windows EXE",
        ));
    }
    let selected = selected.canonicalize()?;
    let mut cmd = if restricted {
        crate::sandbox::command(&executable, &selected)?
    } else {
        Command::new(&executable)
    };
    cmd.arg(selected).env("VERNIER_PLUGIN_API", "1");
    command(cmd, &[], c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_limit_applies_only_to_the_child() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("bounded");
        let mut before = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut before) },
            0
        );
        let mut cmd = Command::new("/bin/dd");
        cmd.arg("if=/dev/zero")
            .arg(format!("of={}", path.display()))
            .args(["bs=65536", "count=80"]);
        limit_download(&mut cmd, Some(1))?;
        assert!(command(cmd, &[], &Control::default()).is_err());
        assert!(fs::metadata(path)?.len() <= 4 * 1024 * 1024);
        let mut after = before;
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut after) },
            0
        );
        assert_eq!(
            (before.rlim_cur, before.rlim_max),
            (after.rlim_cur, after.rlim_max)
        );
        Ok(())
    }

    #[test]
    fn sftp_never_lossily_converts_local_paths_or_validates_unused_names() {
        use std::os::unix::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_vec(b"local-\xff".to_vec()));
        assert!(sftp_batch(RemoteAction::List, &path, "/", "/").is_ok());
        assert!(sftp_batch(RemoteAction::Download, &path, "/file", "/file").is_err());
        assert!(sftp_batch(RemoteAction::Upload, &path, "/stage", "/file").is_err());
    }

    #[test]
    fn local_sftp_staging_publishes_only_after_complete_put() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("local");
        let stage = temp.path().join(".stage");
        let target = temp.path().join("target");
        fs::write(&source, b"complete\0\xff")?;
        let batch = sftp_batch(
            RemoteAction::Upload,
            &source,
            stage.to_str().unwrap(),
            target.to_str().unwrap(),
        )?;
        let run = |batch: &str| {
            let mut cmd = Command::new("/usr/bin/sftp");
            cmd.args(["-D", "/usr/libexec/sftp-server", "-b", "-"]);
            command(cmd, batch.as_bytes(), &Control::default())
        };
        let directory = temp.path().join("directory é space");
        let mkdir = sftp_batch(
            RemoteAction::Mkdir,
            &source,
            &format!("{}/", directory.display()),
            "/unused",
        )?;
        run(&mkdir)?;
        fs::write(directory.join("keep"), "keep")?;
        assert!(run(&mkdir).is_err());
        assert_eq!(fs::read_to_string(directory.join("keep"))?, "keep");
        run(&batch)?;
        assert!(!stage.exists());
        assert_eq!(fs::read(&target)?, b"complete\0\xff");
        let missing = temp.path().join("missing");
        let batch = sftp_batch(
            RemoteAction::Upload,
            &missing,
            stage.to_str().unwrap(),
            target.to_str().unwrap(),
        )?;
        assert!(run(&batch).is_err());
        assert_eq!(fs::read(&target)?, b"complete\0\xff");
        assert!(!stage.exists());
        assert!(sftp_batch(RemoteAction::Upload, &source, "/stage", "/bad\nname").is_err());
        Ok(())
    }

    #[test]
    fn local_sftp_reget_resumes_partial_and_guard_refuses_unrelated_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let remote = temp.path().join("remote.bin");
        let partial = temp.path().join("partial.bin");
        let payload: Vec<u8> = (0..70_000u32).map(|i| (i % 253) as u8).collect();
        fs::write(&remote, &payload)?;
        fs::write(&partial, [0x55; 999])?;
        assert_eq!(resume_guard(&partial, payload.len() as u64, &[])?, 999);
        let batch = sftp_batch(
            RemoteAction::Resume,
            &partial,
            remote.to_str().unwrap(),
            "/unused",
        )?;
        assert!(batch.starts_with("reget "));
        let mut cmd = Command::new("/usr/bin/sftp");
        cmd.args([
            "-F",
            "/dev/null",
            "-D",
            "/usr/libexec/sftp-server",
            "-b",
            "-",
        ]);
        command(cmd, batch.as_bytes(), &Control::default())?;
        let mut expected = vec![0x55; 999];
        expected.extend_from_slice(&payload[999..]);
        assert_eq!(fs::read(&partial)?, expected);
        let size = payload.len() as u64;
        assert!(resume_guard(&partial, size, &[]).is_err()); // Equal.
        assert!(resume_guard(&partial, size - 1, &[]).is_err()); // Larger.
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&partial, &link)?;
        assert!(resume_guard(&link, size + 1, &[]).is_err());
        assert!(resume_guard(temp.path(), size, &[]).is_err());
        assert!(resume_guard(&partial, size + 1, &[temp.path().canonicalize()?]).is_err());
        assert_eq!(fs::read(&partial)?, expected);
        Ok(())
    }

    #[test]
    fn auto_transfer_mode_uses_configured_text_extensions() {
        let mut transfer = Transfer::default();
        assert!(!transfer.ascii_for("/a.txt"));
        transfer.mode = TransferMode::Auto;
        assert!(transfer.ascii_for("/dir/INDEX.HTML") && transfer.ascii_for("/x.csv"));
        assert!(!transfer.ascii_for("/x.bin") && !transfer.ascii_for("/txt"));
        transfer.ascii_extensions = " .log , md".into();
        assert!(
            transfer.ascii_for("/a.log")
                && transfer.ascii_for("/b.md")
                && !transfer.ascii_for("/a.txt")
        );
        transfer.mode = TransferMode::Ascii;
        assert!(transfer.ascii_for("/x.bin"));
    }

    #[test]
    fn cancel_kills_running_command_and_its_children_promptly() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let pid_file = temp.path().join("pid");
        let control = std::sync::Arc::new(Control::default());
        let cancel = control.clone();
        let watched = pid_file.clone();
        let thread = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !fs::read_to_string(&watched).is_ok_and(|pid| pid.ends_with('\n'))
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.cancelled.store(true, Ordering::Relaxed);
        });
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg("sleep 30 & echo $! > \"$0\"; wait")
            .arg(&pid_file);
        let started = Instant::now();
        assert!(command(cmd, &[], &control).is_err());
        thread.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(8));
        let pid: i32 = fs::read_to_string(&pid_file)?.trim().parse().unwrap();
        // The orphaned grandchild is reaped by launchd shortly after SIGKILL.
        let deadline = Instant::now() + Duration::from_secs(3);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < deadline,
                "grandchild {pid} survived cancellation"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    fn cancelled_external_command_never_starts() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let marker = temp.path().join("must-not-exist");
        let c = Control::default();
        c.cancelled.store(true, Ordering::Relaxed);
        let mut cmd = Command::new("/usr/bin/touch");
        cmd.arg(&marker);
        assert!(command(cmd, &[], &c).is_err());
        assert!(!marker.exists());
        Ok(())
    }

    #[test]
    fn local_sftp_transport_and_image_viewer() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source with spaces.txt");
        let remote = temp.path().join("remote.txt");
        let downloaded = temp.path().join("download.txt");
        fs::write(&source, "SFTP round trip")?;
        let mut cmd = Command::new("/usr/bin/sftp");
        cmd.args([
            "-F",
            "/dev/null",
            "-D",
            "/usr/libexec/sftp-server",
            "-b",
            "-",
        ]);
        let batch = format!(
            "put {} {}\nget {} {}\n",
            quote_sftp(&source.to_string_lossy())?,
            quote_sftp(&remote.to_string_lossy())?,
            quote_sftp(&remote.to_string_lossy())?,
            quote_sftp(&downloaded.to_string_lossy())?
        );
        command(cmd, batch.as_bytes(), &Control::default())?;
        assert_eq!(fs::read(&source)?, fs::read(downloaded)?);
        let png = temp.path().join("pixel.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&png)
            .map_err(|e| error(e.to_string()))?;
        assert!(matches!(view(&png)?, View::Image { size: [2, 2], rgba } if rgba.len() == 16));
        let plugin_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/file_info.py");
        assert!(plugin(&plugin_path, &source, false, &Control::default())?.contains("permissions"));
        Ok(())
    }

    #[test]
    fn zip_links_and_cancelled_extraction_are_not_published() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("link.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive)?);
        zip.add_symlink("escape", "/tmp", zip::write::SimpleFileOptions::default())
            .map_err(|e| error(e.to_string()))?;
        zip.finish().map_err(|e| error(e.to_string()))?;
        let target = temp.path().join("out");
        assert!(zip_extract(&archive, &target, &[], &Control::default()).is_err());
        assert!(!target.exists());
        let c = Control::default();
        c.cancelled.store(true, Ordering::Relaxed);
        assert!(zip_extract(&archive, &target, &[], &c).is_err());
        assert!(!target.exists());
        Ok(())
    }

    #[test]
    fn encrypted_zip_requires_cipher_eof_not_just_decoder_eof() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let password = ZipPassword::new("public-fixture-password")?;
        for empty_stored in [false, true] {
            let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            let method = if empty_stored {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            writer.start_file(
                "payload",
                zip::write::SimpleFileOptions::default()
                    .compression_method(method)
                    .with_aes_encryption(zip::AesMode::Aes256, password.text()),
            )?;
            if !empty_stored {
                writer.write_all(b"payload")?;
            }
            let mut data = writer.finish()?.into_inner();
            if !empty_stored {
                let mut zip = zip::ZipArchive::new(io::Cursor::new(&data))?;
                let entry = zip.by_index_raw(0)?;
                let compressed = entry.compressed_size() as u32;
                let end = (entry.data_start() + entry.compressed_size()) as usize;
                drop(entry);
                drop(zip);
                let central =
                    u32::from_le_bytes(data[data.len() - 6..data.len() - 2].try_into().unwrap())
                        as usize;
                let padding = 1024 * 1024;
                data.splice(end..end, std::iter::repeat_n(0, padding));
                data[18..22].copy_from_slice(&(compressed + padding as u32).to_le_bytes());
                data[central + padding + 20..central + padding + 24]
                    .copy_from_slice(&(compressed + padding as u32).to_le_bytes());
                let eocd = data.len() - 22;
                data[eocd + 16..eocd + 20]
                    .copy_from_slice(&((central + padding) as u32).to_le_bytes());
            }
            let source = temp.path().join("unverified.zip");
            fs::write(&source, data)?;
            let target = temp.path().join("output");
            let error = zip_extract_selected(
                &source,
                &target,
                &[],
                &Control::default(),
                None,
                Some(&password),
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("niet volledig geverifieerd"),
                "{error}"
            );
            assert!(!target.exists());
            assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        }
        Ok(())
    }

    #[test]
    fn encrypted_zip_roundtrip_authentication_and_preservation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        fs::create_dir(source.join("empty"))?;
        fs::write(source.join("payload.txt"), "private fixture payload")?;
        fs::write(source.join("zero.txt"), "")?;
        let password = ZipPassword::new("public-fixture-password")?;
        assert!(ZipPassword::new("").is_err());
        assert!(ZipPassword::new(&"x".repeat(1025)).is_err());
        let c = Control::default();
        let archive = temp.path().join("encrypted.zip");
        zip_create(
            std::slice::from_ref(&source),
            &archive,
            &[],
            &c,
            Some(&password),
        )?;
        let original = fs::read(&archive)?;
        let target = temp.path().join("output");
        assert!(zip_extract(&archive, &target, &[], &c).is_err());
        assert!(!target.exists());
        let wrong = ZipPassword::new("wrong fixture password")?;
        let count = fs::read_dir(temp.path())?.count();
        assert!(zip_extract_selected(&archive, &target, &[], &c, None, Some(&wrong)).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_dir(temp.path())?.count(), count);
        zip_extract_selected(&archive, &target, &[], &c, None, Some(&password))?;
        assert_eq!(
            fs::read_to_string(target.join("source/payload.txt"))?,
            "private fixture payload"
        );
        assert!(target.join("source/empty").is_dir());
        assert_eq!(fs::metadata(target.join("source/zero.txt"))?.len(), 0);
        assert!(zip_extract_selected(&archive, &target, &[], &c, None, Some(&password)).is_err());
        assert!(
            zip_create(
                std::slice::from_ref(&source),
                &archive,
                &[],
                &c,
                Some(&password)
            )
            .is_err()
        );
        assert_eq!(fs::read(&archive)?, original);
        // Damage the authentication tag, including the encrypted empty member.
        for member in ["source/payload.txt", "source/zero.txt"] {
            let mut reader = zip::ZipArchive::new(fs::File::open(&archive)?)?;
            let entry = reader.by_name_decrypt(member, password.text().as_bytes())?;
            let end = (entry.data_start() + entry.compressed_size()) as usize;
            let mut broken = original.clone();
            broken[end - 1] ^= 1;
            let bad = temp.path().join("damaged.zip");
            fs::write(&bad, broken)?;
            let destination = temp.path().join("damaged-output");
            assert!(
                zip_extract_selected(&bad, &destination, &[], &c, None, Some(&password)).is_err()
            );
            assert!(!destination.exists());
        }
        let cancelled = Control::default();
        cancelled.cancelled.store(true, Ordering::Relaxed);
        let rejected = temp.path().join("rejected.zip");
        assert!(
            zip_create(
                std::slice::from_ref(&source),
                &rejected,
                &[],
                &cancelled,
                Some(&password)
            )
            .is_err()
        );
        assert!(!rejected.exists());
        let weak = ZipPassword::new("weak")?;
        assert!(
            zip_create(
                std::slice::from_ref(&source),
                &rejected,
                &[],
                &c,
                Some(&weak)
            )
            .is_err()
        );
        assert!(zip_create(&[source.join("empty")], &rejected, &[], &c, Some(&password)).is_err());
        assert!(!rejected.exists());
        assert!(
            zip_extract_selected(
                &archive,
                &temp.path().join("protected"),
                &[temp.path().canonicalize()?],
                &c,
                None,
                Some(&password)
            )
            .is_err()
        );
        // Public fixture password only; production never sends secrets to commands.
        let native = temp.path().join("native");
        fs::create_dir(&native)?;
        let result = Command::new("/usr/bin/tar")
            .args(["-xf"])
            .arg(&archive)
            .arg("-C")
            .arg(&native)
            .args(["--passphrase", "public-fixture-password"])
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read_to_string(native.join("source/payload.txt"))?,
            "private fixture payload"
        );
        let native_aes = temp.path().join("native-aes.zip");
        let result = Command::new("/usr/bin/tar")
            .env("COPYFILE_DISABLE", "1")
            .arg("-cf")
            .arg(&native_aes)
            .args([
                "--format",
                "zip",
                "--options",
                "zip:encryption=aes256",
                "--passphrase",
                "public-fixture-password",
                "-C",
            ])
            .arg(&source)
            .args(["payload.txt", "zero.txt", "empty"])
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let native_out = temp.path().join("native-aes-output");
        zip_extract_selected(&native_aes, &native_out, &[], &c, None, Some(&password))?;
        assert_eq!(
            fs::read_to_string(native_out.join("payload.txt"))?,
            "private fixture payload"
        );
        assert_eq!(fs::metadata(native_out.join("zero.txt"))?.len(), 0);
        assert!(native_out.join("empty").is_dir());
        let legacy = temp.path().join("legacy.zip");
        assert!(
            Command::new("/usr/bin/zip")
                .current_dir(&source)
                .args(["-q", "-P", "public-fixture-password"])
                .arg(&legacy)
                .arg("payload.txt")
                .status()?
                .success()
        );
        let legacy_out = temp.path().join("legacy-output");
        zip_extract_selected(&legacy, &legacy_out, &[], &c, None, Some(&password))?;
        assert_eq!(
            fs::read_to_string(legacy_out.join("payload.txt"))?,
            "private fixture payload"
        );
        assert_eq!(
            fs::read_to_string(source.join("payload.txt"))?,
            "private fixture payload"
        );
        Ok(())
    }

    #[test]
    fn zip_roundtrip_and_traversal_rejection() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        fs::create_dir(&source)?;
        fs::write(source.join("hello.txt"), "abc")?;
        let archive = temp.path().join("test.zip");
        let c = Control::default();
        zip_create(std::slice::from_ref(&source), &archive, &[], &c, None)?;
        assert!(zip_list(&archive, &c)?.contains("hello.txt"));
        let dest = temp.path().join("unpacked");
        zip_extract(&archive, &dest, &[], &c)?;
        assert_eq!(fs::read_to_string(dest.join("source/hello.txt"))?, "abc");
        assert!(zip_extract(&archive, &dest, &[], &c).is_err());
        let bad = temp.path().join("bad.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&bad)?);
        writer
            .start_file("../escape", zip::write::SimpleFileOptions::default())
            .map_err(|e| error(e.to_string()))?;
        writer.write_all(b"bad")?;
        writer.finish().map_err(|e| error(e.to_string()))?;
        let target = temp.path().join("bad-out");
        assert!(zip_extract(&bad, &target, &[], &c).is_err());
        assert!(!target.exists());
        assert!(!temp.path().join("escape").exists());
        Ok(())
    }
    #[test]
    fn viewers_plugin_and_remote_validation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("data");
        fs::write(&path, [0xff, 0xfe, b'A', 0])?;
        assert!(matches!(view(&path)?, View::Text(t) if t.contains("UTF-16") && t.contains('A')));
        fs::write(&path, [0, 1, 2])?;
        assert!(matches!(view(&path)?, View::Text(t) if t.contains("00000000")));
        let c = Control::default();
        assert!(plugin(Path::new("/usr/bin/wc"), &path, true, &c)?.contains('3'));
        let invalid = Remote {
            protocol: Protocol::Sftp,
            server: "-oProxyCommand=bad".into(),
            port: None,
            use_netrc: false,
            ca_file: None,
            path: "/x".into(),
            action: RemoteAction::List,
            local: path,
            transfer: Default::default(),
        };
        assert!(remote(&invalid, &[], &c).is_err());
        assert!(quote_sftp("x\nrm /foo").is_err());
        Ok(())
    }
}
