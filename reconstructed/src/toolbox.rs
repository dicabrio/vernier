use crate::{
    files,
    operations::error,
    tools::{Protocol, Remote, RemoteAction},
    work::Work,
};
use eframe::egui;
use std::{io, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Search,
    Compare,
    Rename,
    Archive,
    Checksums,
    Resume,
    Network,
    Plugins,
}
use zeroize::Zeroize;

pub struct Toolbox {
    page: Page,
    name: String,
    pattern: crate::search::Pattern,
    content_regex: bool,
    search_archives: bool,
    min_size: String,
    max_size: String,
    after: String,
    before: String,
    content: String,
    find: String,
    replace: String,
    prefix: String,
    number: bool,
    rename_regex: bool,
    output: String,
    expected: String,
    checksum_mode: u8,
    resume_name: String,
    resume_forget: bool,
    resume_tree: bool,
    checksum_name: String,
    archive_mode: usize,
    zip_password_enabled: bool,
    zip_password: zeroize::Zeroizing<String>,
    sync_mode: crate::sync::Mode,
    merge_base: String,
    merge_name: String,
    pub connections: Vec<crate::settings::Connection>,
    profile_name: String,
    protocol: Protocol,
    server: String,
    port: String,
    use_netrc: bool,
    ca_file: String,
    remote: String,
    remote_action: RemoteAction,
    local_name: String,
    executable: String,
    trusted: bool,
    restricted: bool,
    pub error: String,
    pub open: bool,
}
impl Default for Toolbox {
    fn default() -> Self {
        Self {
            page: Page::Search,
            name: String::new(),
            pattern: crate::search::Pattern::Literal,
            content_regex: false,
            search_archives: false,
            min_size: String::new(),
            max_size: String::new(),
            after: String::new(),
            before: String::new(),
            content: String::new(),
            find: String::new(),
            replace: String::new(),
            prefix: String::new(),
            number: false,
            rename_regex: false,
            output: "archief.zip".into(),
            expected: String::new(),
            checksum_mode: 0,
            resume_name: String::new(),
            resume_forget: false,
            resume_tree: false,
            checksum_name: "SHA256SUMS".into(),
            archive_mode: 0,
            zip_password_enabled: false,
            zip_password: zeroize::Zeroizing::new(String::new()),
            sync_mode: crate::sync::Mode::Update,
            merge_base: String::new(),
            merge_name: "samengevoegd.txt".into(),
            connections: Vec::new(),
            profile_name: String::new(),
            protocol: Protocol::Sftp,
            server: String::new(),
            port: String::new(),
            use_netrc: false,
            ca_file: String::new(),
            remote: "/".into(),
            remote_action: RemoteAction::List,
            local_name: "download.dat".into(),
            executable: String::new(),
            trusted: false,
            restricted: true,
            error: String::new(),
            open: true,
        }
    }
}
impl Toolbox {
    fn archive_password(&self) -> io::Result<Option<crate::tools::ZipPassword>> {
        if !self.zip_password_enabled {
            return Ok(None);
        }
        if self.archive_mode == 1 && self.zip_password.chars().count() < 12 {
            return Err(error(
                "Gebruik minimaal 12 tekens voor een nieuwe versleutelde ZIP",
            ));
        }
        crate::tools::ZipPassword::new(&self.zip_password).map(Some)
    }
    fn save_profile(&mut self) -> io::Result<()> {
        let profile = crate::settings::Connection {
            name: self.profile_name.trim().into(),
            protocol: self.protocol,
            server: self.server.clone(),
            port: if self.port.trim().is_empty() {
                None
            } else {
                Some(
                    self.port
                        .trim()
                        .parse()
                        .map_err(|_| error("Poort moet tussen 1 en 65535 liggen"))?,
                )
            },
            path: self.remote.clone(),
            use_netrc: self.use_netrc,
            ca_file: (self.protocol == Protocol::Ftps && !self.ca_file.is_empty())
                .then(|| PathBuf::from(&self.ca_file)),
        };
        profile.validate()?;
        if self
            .connections
            .iter()
            .any(|p| p.name.to_lowercase() == profile.name.to_lowercase())
        {
            return Err(error(
                "Profielnaam bestaat al; kies een nieuwe naam of verwijder eerst het oude profiel",
            ));
        }
        if self.connections.len() >= 128 {
            return Err(error("Maximaal 128 profielen"));
        }
        self.connections.push(profile);
        Ok(())
    }
    fn load_profile(&mut self, index: usize) {
        let p = &self.connections[index];
        self.profile_name = p.name.clone();
        self.protocol = p.protocol;
        self.server = p.server.clone();
        self.port = p.port.map(|p| p.to_string()).unwrap_or_default();
        self.remote = p.path.clone();
        self.use_netrc = p.use_netrc;
        self.ca_file = p
            .ca_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.remote_action = RemoteAction::List;
    }
    fn build(
        &self,
        directory: &std::path::Path,
        other: &std::path::Path,
        sources: &[PathBuf],
        other_file: Option<PathBuf>,
    ) -> io::Result<(Work, bool)> {
        let one = || {
            if sources.len() == 1 {
                Ok(sources[0].clone())
            } else {
                Err(error("Selecteer precies één item"))
            }
        };
        let named = |name: &str| files::rename_target(&other.join("placeholder"), name);
        Ok(match self.page {
            Page::Resume => {
                let name = if self.resume_name.is_empty() {
                    one()?
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or_else(|| error("Geen UTF-8-bronnaam"))?
                        .to_owned()
                } else {
                    self.resume_name.clone()
                };
                let destination = named(&name)?;
                (
                    match (self.resume_tree, self.resume_forget) {
                        (true, true) => Work::ResumeTreeForget(destination),
                        (true, false) => Work::ResumeTree(one()?, destination),
                        (false, true) => Work::ResumeForget(destination),
                        (false, false) => Work::ResumeCopy(one()?, destination),
                    },
                    true,
                )
            }
            Page::Search => {
                (
                    Work::Search {
                        root: directory.into(),
                        name: self.name.clone(),
                        pattern: self.pattern,
                        options: crate::search::Options {
                            content_regex: self.content_regex,
                            archives: self.search_archives,
                            min_size: if self.min_size.is_empty() {
                                None
                            } else {
                                Some(self.min_size.parse().map_err(|_| {
                                    error("Minimumgrootte moet een aantal bytes zijn")
                                })?)
                            },
                            max_size: if self.max_size.is_empty() {
                                None
                            } else {
                                Some(self.max_size.parse().map_err(|_| {
                                    error("Maximumgrootte moet een aantal bytes zijn")
                                })?)
                            },
                            after: crate::search::date(&self.after, false)?,
                            before: crate::search::date(&self.before, true)?,
                        },
                        content: self.content.clone(),
                    },
                    false,
                )
            }
            Page::Compare if self.archive_mode == 1 => (
                Work::TextCompare(
                    one()?,
                    other_file.ok_or_else(|| {
                        error("Selecteer ook rechts/aan de overkant één tekstbestand")
                    })?,
                ),
                false,
            ),
            Page::Compare if self.archive_mode == 2 => {
                let base = PathBuf::from(&self.merge_base);
                if !base.is_absolute() {
                    return Err(error(
                        "Geef het absolute pad van de gemeenschappelijke basisversie",
                    ));
                }
                (
                    Work::TextMerge {
                        left: one()?,
                        base,
                        right: other_file.ok_or_else(|| {
                            error("Selecteer een tekstbestand in het andere paneel")
                        })?,
                        output: files::rename_target(
                            &directory.join("placeholder"),
                            &self.merge_name,
                        )?,
                    },
                    false,
                )
            }
            Page::Compare => (
                Work::Compare(directory.into(), other.into(), self.sync_mode),
                false,
            ),
            Page::Rename => {
                if sources.is_empty() {
                    return Err(error("Selecteer items voor het hernoemplan"));
                }
                (
                    Work::RenamePreview {
                        sources: sources.to_vec(),
                        find: self.find.clone(),
                        replace: self.replace.clone(),
                        prefix: self.prefix.clone(),
                        number: self.number,
                        regex: self.rename_regex,
                    },
                    false,
                )
            }
            Page::Archive => match self.archive_mode {
                0 => {
                    let path = one()?;
                    (
                        if crate::tar_archive::supported(&path) {
                            Work::TarList(path)
                        } else {
                            Work::ZipList(path)
                        },
                        false,
                    )
                }
                1 => {
                    if sources.is_empty() {
                        return Err(error("Selecteer bestanden/mappen"));
                    }
                    let destination = named(&self.output)?;
                    let work = if crate::seven_archive::supported(&destination) {
                        if self.zip_password_enabled {
                            return Err(error(
                                "7z ondersteunt hier geen wachtwoord; kies ZIP voor encryptie",
                            ));
                        }
                        Work::SevenCreate(sources.to_vec(), destination)
                    } else if crate::tar_archive::supported(&destination) {
                        if self.zip_password_enabled {
                            return Err(error("TAR ondersteunt hier geen wachtwoord"));
                        }
                        Work::TarCreate(sources.to_vec(), destination)
                    } else {
                        if !self.output.to_ascii_lowercase().ends_with(".zip") {
                            return Err(error("Kies .zip, .tar, .tar.gz, .tgz of .7z"));
                        }
                        Work::ZipCreate(sources.to_vec(), destination, self.archive_password()?)
                    };
                    (work, true)
                }
                _ => {
                    let path = one()?;
                    let destination = named(&self.output)?;
                    (
                        if crate::rar_archive::supported(&path) {
                            if self.zip_password_enabled {
                                return Err(error(
                                    "Wachtwoorden worden voor RAR/ISO/CAB/LHA/XAR/CPIO/gz/bz2/xz niet ondersteund",
                                ));
                            }
                            Work::RarExtract(path, destination)
                        } else if crate::seven_archive::supported(&path) {
                            if self.zip_password_enabled {
                                return Err(error(
                                    "Versleutelde 7z: open het archief in de archiefbrowser (F3) en stel daar het wachtwoord in",
                                ));
                            }
                            Work::SevenExtract(path, destination)
                        } else if crate::tar_archive::supported(&path) {
                            if self.zip_password_enabled {
                                return Err(error("TAR ondersteunt hier geen wachtwoord"));
                            }
                            Work::TarExtract(path, destination)
                        } else {
                            Work::ZipExtract(path, destination, self.archive_password()?)
                        },
                        true,
                    )
                }
            },
            Page::Checksums if self.checksum_mode == 1 => {
                if sources.is_empty() {
                    return Err(error("Selecteer bestanden of mappen"));
                }
                (
                    Work::ChecksumList {
                        root: directory.into(),
                        sources: sources.to_vec(),
                        destination: files::rename_target(
                            &directory.join("placeholder"),
                            &self.checksum_name,
                        )?,
                    },
                    true,
                )
            }
            Page::Checksums if self.checksum_mode == 2 => (Work::VerifyChecksums(one()?), false),
            Page::Checksums => {
                if sources.is_empty() {
                    return Err(error("Selecteer bestanden"));
                }
                (
                    Work::Checksums {
                        sources: sources.to_vec(),
                        expected: self.expected.clone(),
                    },
                    false,
                )
            }
            Page::Network => (
                Work::Remote(Remote {
                    protocol: self.protocol,
                    server: self.server.clone(),
                    port: if self.port.trim().is_empty() {
                        None
                    } else {
                        Some(
                            self.port
                                .trim()
                                .parse()
                                .map_err(|_| error("Poort moet tussen 1 en 65535 liggen"))?,
                        )
                    },
                    use_netrc: self.use_netrc,
                    ca_file: (self.protocol == Protocol::Ftps && !self.ca_file.is_empty())
                        .then(|| PathBuf::from(&self.ca_file)),
                    path: self.remote.clone(),
                    action: self.remote_action,
                    local: match self.remote_action {
                        RemoteAction::Mkdir => {
                            return Err(error("Mapaanmaak hoort bij een bevestigd mapuploadplan"));
                        }
                        RemoteAction::Upload => one()?,
                        RemoteAction::Download | RemoteAction::Resume => named(&self.local_name)?,
                        RemoteAction::List | RemoteAction::Browse => other.to_path_buf(),
                    },
                    transfer: Default::default(),
                }),
                true,
            ),
            Page::Plugins => {
                if !self.trusted {
                    return Err(error("Bevestig dat je deze plugin vertrouwt"));
                }
                let executable = PathBuf::from(&self.executable);
                if !executable.is_absolute() {
                    return Err(error("Geef een absoluut pad naar de plugin"));
                }
                (Work::Plugin(executable, one()?, self.restricted), true)
            }
        })
    }
    pub fn show(
        &mut self,
        context: &egui::Context,
        directory: &std::path::Path,
        other: &std::path::Path,
        sources: &[PathBuf],
        other_file: Option<PathBuf>,
        plugins: &mut Vec<PathBuf>,
    ) -> Option<(Work, bool)> {
        let mut open = self.open;
        let mut execute = false;
        egui::Window::new("Gereedschappen").open(&mut open).default_width(720.0).show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (page, label) in [(Page::Search,"Zoeken"),(Page::Compare,"Vergelijken/sync"),(Page::Rename,"Batch-hernoemen"),(Page::Archive,"Archieven"),(Page::Checksums,"SHA-256"),(Page::Resume,"Hervatten"),(Page::Network,"Netwerk"),(Page::Plugins,"Plugins")] {
                    if ui.selectable_value(&mut self.page, page, label).changed() { self.archive_mode = 0; }
                }
            });
            ui.label(format!("Bron: {}\nAndere paneel: {}\nSelectie: {} items", directory.display(), other.display(), sources.len()));
            ui.separator();
            match self.page {
                Page::Resume => {
                    ui.label("Eén lokale bron naar het andere lokale paneel kopiëren / hervatten.");
                    ui.horizontal(|ui| {ui.radio_value(&mut self.resume_tree,false,"Bestand");ui.radio_value(&mut self.resume_tree,true,"Volledige map");});
                    ui.label("Doelnaam (leeg = bronnaam; gebruik bij hervatten dezelfde naam):"); ui.text_edit_singleline(&mut self.resume_name);
                    ui.checkbox(&mut self.resume_forget, "Alleen opgeslagen voortgang naar prullenmand");
                    ui.small("Maximaal 4 GiB. Bronidentiteit/SHA-256 en opgeslagen prefix worden gecontroleerd. Alleen resterende bytes worden geschreven; volledige prefix wordt herlezen. Map: maximaal 10.000 knopen, volledige broninventaris, doelmap pas na eindcontrole zichtbaar. Geen automatisch starten, overschrijven of netwerk. Geen metadata-backup; bestanden 0600/mappen 0700.");
                    ui.colored_label(egui::Color32::YELLOW, "Private plaintext-voortgang blijft op schijf na annulering/fouten. Na succes blijven status/bestandsreceipts staan. Gebruik bij hervatten/opruimen hetzelfde type en dezelfde doelnaam. Opruimen raakt niet de bron of de uiteindelijke bestemming.");
                }
                Page::Search => {
                    ui.label("Naam / patroon (leeg = alles):"); ui.text_edit_singleline(&mut self.name);
                    ui.horizontal(|ui| { ui.radio_value(&mut self.pattern, crate::search::Pattern::Literal, "Letterlijk deel"); ui.radio_value(&mut self.pattern, crate::search::Pattern::Wildcard, "* / ? (volledige naam)"); ui.radio_value(&mut self.pattern, crate::search::Pattern::Regex, "Regex"); });
                    ui.small("Naamdeel/wildcards zijn hoofdletterongevoelig. Regex standaard hoofdlettergevoelig; (?i) negeert hoofdletters, ^ en $ begrenzen de naam.");
                    ui.label("Inhoud (optioneel):"); ui.text_edit_singleline(&mut self.content);
                    ui.checkbox(&mut self.search_archives, "Ook in archieven zoeken (ZIP/TAR/7z/RAR/ISO/…; namen en inhoud, leden ≤16 MiB)");
                    ui.checkbox(&mut self.content_regex, "Inhoud is regex (max. 16 MiB per bestand; grotere bestanden worden als niet onderzocht gerapporteerd)");
                    ui.label("Minimum / maximum bestandsgrootte in bytes (leeg = geen grens):"); ui.horizontal(|ui| { ui.text_edit_singleline(&mut self.min_size); ui.text_edit_singleline(&mut self.max_size); });
                    ui.label("Gewijzigd vanaf / tot en met YYYY-MM-DD (UTC; leeg = geen grens):"); ui.horizontal(|ui| { ui.text_edit_singleline(&mut self.after); ui.text_edit_singleline(&mut self.before); });
                    ui.small("Recursief, maximaal 100.000 onderzochte items / 10.000 resultaten; symlinks niet gevolgd.");
                }
                Page::Compare => {
                    ui.radio_value(&mut self.archive_mode, 0, "Mappen vergelijken op SHA-256; daarna geselecteerde verschillen synchroniseren");
                    ui.radio_value(&mut self.archive_mode, 1, "Tekstbestanden vergelijken (uitgelijnde unified diff)");
                    ui.radio_value(&mut self.archive_mode, 2, "Driewegmerge naar een nieuw editorconcept");
                    if self.archive_mode != 0 { ui.label(format!("Andere tekstbestand: {}", other_file.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "niet geselecteerd".into()))); ui.small("UTF-8, maximaal 1 MiB per bestand. Vergelijkt momentopnames; invoerbestanden worden niet gewijzigd."); }
                    if self.archive_mode == 2 { ui.label("Absoluut pad van gemeenschappelijke basisversie:"); ui.text_edit_singleline(&mut self.merge_base); ui.label("Voorgestelde nieuwe uitvoernaam in actieve map:"); ui.text_edit_singleline(&mut self.merge_name); }
                    if self.archive_mode == 0 { for mode in [crate::sync::Mode::Update, crate::sync::Mode::Mirror, crate::sync::Mode::Both] { ui.radio_value(&mut self.sync_mode, mode, mode.label()); } }
                    ui.label("Eerst een selecteerbaar plan, daarna bevestigen. Spiegelen kan hele extra doelmappen naar de prullenmand verplaatsen. Geen permanente verwijdering of globale rollback.");
                }
                Page::Rename => {
                    ui.checkbox(&mut self.rename_regex, "Regex vervangen ($1 / ${naam} voor capturegroepen, $$ voor een letterlijk dollarteken)");
                    ui.label("Zoek in naam:"); ui.text_edit_singleline(&mut self.find);
                    ui.label("Vervang door:"); ui.text_edit_singleline(&mut self.replace);
                    ui.label("Voorvoegsel:"); ui.text_edit_singleline(&mut self.prefix);
                    ui.checkbox(&mut self.number, "Voeg nummer toe (001_, 002_, …)");
                    ui.small("Eerst een volledig hernoemplan; bestaande namen worden geweigerd. Geen automatische rollback.");
                }
                Page::Archive => {
                    ui.radio_value(&mut self.archive_mode, 0, "Geselecteerd ZIP/TAR/7z/RAR/ISO/CAB/LHA/XAR/CPIO/gz/bz2/xz-archief bekijken");
                    ui.radio_value(&mut self.archive_mode, 1, "Selectie in een nieuw ZIP/TAR/7z-archief in het andere paneel");
                    ui.radio_value(&mut self.archive_mode, 2, "ZIP/TAR/7z/RAR/ISO/CAB/LHA/XAR/CPIO/gz/bz2/xz uitpakken in een nieuwe map in het andere paneel");
                    if self.archive_mode != 0 { ui.label("Nieuwe archiefnaam (.zip/.tar/.tar.gz/.tgz/.7z) / nieuwe mapnaam:"); ui.text_edit_singleline(&mut self.output); }
                    if self.archive_mode != 0 {
                        ui.checkbox(&mut self.zip_password_enabled, "ZIP-wachtwoord gebruiken");
                        if self.zip_password_enabled {
                            ui.label("Wachtwoord (nieuwe ZIP: minimaal 12 tekens):");
                            let mut field = egui::TextEdit::singleline(&mut *self.zip_password).password(true).char_limit(1024).show(ui);
                            // ponytail: no retained undo history for secrets; GUI/OS memory is not a secure enclave.
                            field.state.clear_undoer();
                            field.state.store(ui.ctx(), field.response.id);
                            ui.small("Nieuwe ZIP: WinZip AES-256. Namen blijven zichtbaar. Gebruik een lange unieke wachtwoordzin; legacy ZIP-KDF. Niet bewaard. Finder ondersteunt AES-ZIP mogelijk niet.");
                        }
                    }
                    ui.small("Geen overschrijven of links/speciale bestanden. Maximaal 4 GiB totaal / 512 MiB per item. TAR/TGZ: aanmaken, lijst en uitpakken. Aanmaakformaat volgt de bestandsnaamextensie. Geen herstel van macOS-metadata/ACLs; sparse/globale TAR-extensies geweigerd.");
                }
                Page::Checksums => {
                    ui.radio_value(&mut self.checksum_mode, 0, "Hashes berekenen / één verwachte hash controleren");
                    ui.radio_value(&mut self.checksum_mode, 1, "Checksumlijst maken van selectie (mappen recursief)");
                    ui.radio_value(&mut self.checksum_mode, 2, "Geselecteerde checksumlijst controleren");
                    if self.checksum_mode == 0 { ui.label("Verwachte SHA-256 (optioneel; één bestand):"); ui.text_edit_singleline(&mut self.expected); }
                    if self.checksum_mode == 1 { ui.label("Nieuwe lijstnaam in de actieve map (niet overschrijven):"); ui.text_edit_singleline(&mut self.checksum_name); }
                    ui.small("sha256sum-formaat, relatieve UTF-8-paden vanaf de lijstmap. Geen GNU-escapes, symlinks of speciale bestanden. Maximaal 4 MiB / 100.000 vermeldingen. Niet-vermelde bestanden worden niet gecontroleerd.");
                }
                Page::Network => {
                    ui.label("Verbindingsprofielen (zonder wachtwoorden; bewaren via Instellingen bewaren of normaal afsluiten):");
                    let mut chosen = None; let mut remove = None;
                    egui::ScrollArea::vertical().id_salt("connections").max_height(100.0).show(ui, |ui| {
                        for (index, profile) in self.connections.iter().enumerate() {
                            ui.push_id(&profile.name, |ui| { ui.horizontal(|ui| {
                                if ui.button(&profile.name).clicked() { chosen = Some(index); }
                                if ui.button("Profiel verwijderen").clicked() { remove = Some(index); }
                            }); });
                        }
                    });
                    if let Some(index) = chosen { self.load_profile(index); }
                    if let Some(index) = remove { self.connections.remove(index); }
                    ui.horizontal(|ui| { ui.label("Nieuwe profielnaam:"); ui.text_edit_singleline(&mut self.profile_name); if ui.button("Profiel toevoegen").clicked() { self.error = self.save_profile().err().map(|e| e.to_string()).unwrap_or_default(); } });
                    ui.horizontal(|ui| { ui.selectable_value(&mut self.protocol, Protocol::Sftp, "SFTP"); ui.selectable_value(&mut self.protocol, Protocol::Ftps, "FTPS"); ui.selectable_value(&mut self.protocol, Protocol::Ftp, "FTP (onversleuteld)"); });
                    ui.label("Server (SFTP: user@host of SSH-configalias; FTP(S): host):"); ui.text_edit_singleline(&mut self.server);
                    ui.label("Poort (leeg: protocolstandaard / SSH-configuratie):"); ui.text_edit_singleline(&mut self.port);
                    if self.protocol != Protocol::Sftp { ui.checkbox(&mut self.use_netrc, "Gebruik mijn ~/.netrc voor authenticatie (anders anoniem)"); }
                    if self.protocol == Protocol::Ftps { ui.label("Eigen vertrouwde CA-bundel (absoluut PEM-pad, max. 1 MiB; leeg = systeemvertrouwen):"); ui.text_edit_singleline(&mut self.ca_file); ui.small("Certificaat- en hostnaamcontrole blijven aan. Alleen een CA kiezen die je zelf vertrouwt."); }
                    ui.label("Absoluut extern pad (voor lijst: map eindigend op /):"); ui.text_edit_singleline(&mut self.remote);
                    ui.horizontal(|ui| { ui.selectable_value(&mut self.remote_action, RemoteAction::List, "Lijst"); ui.selectable_value(&mut self.remote_action, RemoteAction::Browse, "Bladeren"); ui.selectable_value(&mut self.remote_action, RemoteAction::Download, "Download"); ui.selectable_value(&mut self.remote_action, RemoteAction::Upload, "Upload"); ui.selectable_value(&mut self.remote_action, RemoteAction::Resume, "Hervatten"); });
                    if self.remote_action == RemoteAction::Download { ui.label("Nieuwe lokale bestandsnaam in het andere paneel:"); ui.text_edit_singleline(&mut self.local_name); }
                    if self.remote_action == RemoteAction::Resume { ui.label("Bestaand, kleiner gedeeltelijk bestand in het andere paneel (wordt aangevuld; groter/gelijk wordt geweigerd):"); ui.text_edit_singleline(&mut self.local_name); }
                    ui.label("SFTP gebruikt bestaande SSH-sleutels/agent en known_hosts; onbekende hosts worden geweigerd. FTP(S) gebruikt alleen na aanvinken ~/.netrc; anders anoniem. Vernier bewaart geen wachtwoorden.");
                    ui.colored_label(egui::Color32::YELLOW, "Upload: lokale momentopname → serverstaging → hernoemen. Kan bestaand doel/rechten vervangen; server bepaalt rechten van staging. Bij fouten mogelijk achtergebleven staging of onzekere publicatie. FTP is onversleuteld; externe opdracht maximaal 120 seconden.");
                }
                Page::Plugins => {
                    ui.label("Native executable/script (absoluut pad):"); ui.text_edit_singleline(&mut self.executable);
                    if ui.button("Native metadata-voorbeeldplugin").clicked() { self.executable = crate::tools::example_plugin().to_string_lossy().into_owned(); self.trusted = false; self.restricted = true; }
                    ui.horizontal(|ui| {
                        if ui.button("Registreren").clicked() { let path = PathBuf::from(&self.executable); if path.is_absolute() && path.is_file() && !plugins.contains(&path) { plugins.push(path); } }
                        if ui.button("Registratie verwijderen").clicked() { plugins.retain(|p| p != &PathBuf::from(&self.executable)); }
                    });
                    for path in plugins.iter() { if ui.selectable_label(self.executable == path.to_string_lossy(), path.display().to_string()).clicked() { self.executable = path.to_string_lossy().into_owned(); self.trusted = false; } }
                    ui.label("API v1: het geselecteerde absolute pad is argv[1]; tekstresultaat via stdout. Geen Windows Total Commander-plugincompatibiliteit.");
                    ui.colored_label(egui::Color32::YELLOW, "Alleen vertrouwde plugins, ook met beperking. Systeemruntime en algemene bestandsmetadata blijven leesbaar. Cache-schrijvers/extra runtimes kunnen worden geweigerd.");
                    ui.checkbox(&mut self.restricted, "macOS-sandbox: alleen lezen, geen netwerk (geen onbeperkte fallback)");
                    if !self.restricted { ui.colored_label(egui::Color32::YELLOW, "Onbeperkte gebruikersrechten: plugin kan bestanden wijzigen en netwerk gebruiken."); }
                    ui.checkbox(&mut self.trusted, "Ik vertrouw deze executable en geef toestemming om die uit te voeren");
                }
            }
            if !self.error.is_empty() { ui.colored_label(egui::Color32::LIGHT_RED, &self.error); }
            if ui.button("Uitvoeren / plan maken").clicked() { execute = true; }
        });
        self.open = open;
        if !open
            || self.page != Page::Archive
            || self.archive_mode == 0
            || !self.zip_password_enabled
        {
            self.zip_password.zeroize();
        }
        if execute && open {
            match self.build(directory, other, sources, other_file) {
                Ok(work) => {
                    self.zip_password.zeroize();
                    return Some(work);
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        None
    }
}

/// Entry points for the Total Commander commands (cm_SearchFor, cm_MultiRenameFiles, stored operations, ...).
impl Toolbox {
    pub fn at(page: &str) -> Self {
        let mut toolbox = Self::default();
        toolbox.page = match page {
            "compare" | "sync" => Page::Compare,
            "rename" => Page::Rename,
            "archive" | "pack" | "unpack" => Page::Archive,
            "checksums" => Page::Checksums,
            "resume" => Page::Resume,
            "network" => Page::Network,
            "plugins" => Page::Plugins,
            _ => Page::Search,
        };
        toolbox.archive_mode = match page {
            "pack" => 1,
            "unpack" => 2,
            "diff" => 1,
            _ => 0,
        };
        if page == "diff" {
            toolbox.page = Page::Compare;
        }
        toolbox
    }
    pub fn set_output(&mut self, name: &str) {
        self.output = name.into();
    }
    pub fn preset_search(&mut self, search: &crate::config::StoredSearch) {
        self.name = search.pattern.clone();
        self.pattern = if search.wildcard { crate::search::Pattern::Wildcard } else { crate::search::Pattern::Literal };
        self.content = search.content.clone();
    }
    pub fn stored_search(&self, name: &str, root: &std::path::Path) -> crate::config::StoredSearch {
        crate::config::StoredSearch {
            name: name.into(),
            root: root.into(),
            pattern: self.name.clone(),
            wildcard: self.pattern == crate::search::Pattern::Wildcard,
            content: self.content.clone(),
        }
    }
    pub fn preset_rename(&mut self, rename: &crate::config::StoredRename) {
        self.page = Page::Rename;
        self.find = rename.find.clone();
        self.replace = rename.replace.clone();
        self.prefix = rename.prefix.clone();
        self.number = rename.number;
        self.rename_regex = rename.regex;
    }
    pub fn stored_rename(&self, name: &str) -> crate::config::StoredRename {
        crate::config::StoredRename {
            name: name.into(),
            find: self.find.clone(),
            replace: self.replace.clone(),
            prefix: self.prefix.clone(),
            number: self.number,
            regex: self.rename_regex,
        }
    }
    /// Select a saved connection profile by name (FTPOPEN) and prepare a browse action.
    pub fn select_profile(&mut self, name: &str) -> bool {
        let Some(index) = self.connections.iter().position(|c| c.name.eq_ignore_ascii_case(name)) else {
            return false;
        };
        self.page = Page::Network;
        self.load_profile(index);
        self.remote_action = RemoteAction::Browse;
        true
    }
    /// The browse job for the currently filled-in connection.
    pub fn browse_work(&mut self, other: &std::path::Path) -> io::Result<Work> {
        self.page = Page::Network;
        self.remote_action = RemoteAction::Browse;
        self.build(other, other, &[], None).map(|(work, _)| work)
    }
}

pub fn show_sync_plan(ui: &mut egui::Ui, plan: &mut crate::sync::Plan) -> bool {
    use crate::sync::Change;
    ui.label(plan.mode.label());
    ui.label(format!(
        "Bron: {}\nDoel: {}",
        plan.source.display(),
        plan.destination.display()
    ));
    ui.small("Bestanden zijn afzonderlijk selecteerbaar; benodigde bovenliggende mappen worden aangemaakt. Een prullenmandrij omvat de hele genoemde map. Typeconflicten slaan de hele subboom over.");
    ui.horizontal(|ui| {
        if ui.button("Alles selecteren").clicked() {
            for item in &mut plan.entries {
                item.selected = !matches!(item.change, Change::Retain | Change::TypeConflict);
            }
        }
        if ui.button("Niets selecteren").clicked() {
            for item in &mut plan.entries {
                item.selected = false;
            }
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("sync-plan")
        .max_height(350.0)
        .show(ui, |ui| {
            for (index, item) in plan.entries.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.add_enabled(
                        !matches!(item.change, Change::Retain | Change::TypeConflict),
                        egui::Checkbox::new(
                            &mut item.selected,
                            format!("{} — {}", item.relative.display(), item.change.label()),
                        ),
                    );
                    if item.choose_direction {
                        ui.horizontal(|ui| {
                            ui.radio_value(
                                &mut item.change,
                                Change::Forward,
                                "Bron wint → doel vervangen",
                            );
                            ui.radio_value(
                                &mut item.change,
                                Change::Back,
                                "Doel wint → bron vervangen",
                            );
                        });
                    }
                });
            }
        });
    let unresolved = plan.entries.iter().any(|i| {
        i.selected
            && matches!(
                i.change,
                Change::Conflict | Change::TypeConflict | Change::Retain
            )
    });
    if unresolved {
        ui.colored_label(
            egui::Color32::YELLOW,
            "Kies een richting voor geselecteerde conflicten, of vink ze uit.",
        );
    }
    !unresolved && plan.entries.iter().any(|i| i.selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_roundtrip_never_restore_a_transfer_action() -> io::Result<()> {
        let mut toolbox = Toolbox {
            page: Page::Network,
            profile_name: "Testserver".into(),
            protocol: Protocol::Ftps,
            server: "127.0.0.1".into(),
            port: "2121".into(),
            remote: "/pub/".into(),
            ca_file: "/tmp/trusted.pem".into(),
            use_netrc: true,
            ..Default::default()
        };
        toolbox.save_profile()?;
        assert!(toolbox.save_profile().is_err());
        toolbox.profile_name = "testserver".into();
        assert!(toolbox.save_profile().is_err());
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("settings.json");
        let settings = crate::settings::Settings {
            connections: toolbox.connections.clone(),
            ..Default::default()
        };
        crate::settings::save(&file, &settings)?;
        toolbox.connections = crate::settings::load(&file)?.connections;
        toolbox.remote_action = RemoteAction::Upload;
        toolbox.server.clear();
        toolbox.port.clear();
        toolbox.ca_file.clear();
        toolbox.load_profile(0);
        assert!(toolbox.remote_action == RemoteAction::List);
        assert_eq!(toolbox.server, "127.0.0.1");
        assert_eq!(toolbox.port, "2121");
        assert_eq!(toolbox.ca_file, "/tmp/trusted.pem");
        assert!(toolbox.use_netrc);
        let (work, confirmation) = toolbox.build(temp.path(), temp.path(), &[], None)?;
        assert!(confirmation);
        let Work::Remote(remote) = work else {
            panic!("Expected remote listing")
        };
        assert!(remote.action == RemoteAction::List);
        toolbox.remote_action = RemoteAction::Resume;
        toolbox.remote = "/pub/big.bin".into();
        toolbox.local_name = "partial.bin".into();
        let (work, confirmation) = toolbox.build(temp.path(), temp.path(), &[], None)?;
        let Work::Remote(remote) = work else {
            panic!("Expected resume")
        };
        assert!(confirmation && remote.action == RemoteAction::Resume);
        assert_eq!(remote.local, temp.path().join("partial.bin"));
        toolbox.profile_name = "unsafe".into();
        toolbox.server = "user:password@host".into();
        assert!(toolbox.save_profile().is_err());
        assert_eq!(toolbox.connections.len(), 1);
        Ok(())
    }

    #[test]
    fn sync_plan_requires_direction_and_explicit_selection() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        std::fs::write(left.join("file"), "A").unwrap();
        std::fs::write(right.join("file"), "B").unwrap();
        let (_, mut plan) = crate::sync::compare(
            &left,
            &right,
            crate::sync::Mode::Both,
            &crate::operations::Control::default(),
        )
        .unwrap();
        let context = egui::Context::default();
        for expected in [false, true, false] {
            let _ = context.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert_eq!(show_sync_plan(ui, &mut plan), expected)
                });
            });
            if expected {
                plan.entries[0].selected = false;
            } else {
                plan.entries[0].change = crate::sync::Change::Back;
            }
        }
        assert_eq!(std::fs::read_to_string(left.join("file")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(right.join("file")).unwrap(), "B");
    }

    #[test]
    fn every_tool_page_renders_and_mutations_require_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.txt");
        std::fs::write(&source, "example").unwrap();
        let target = temp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let sources = vec![source.clone()];
        let context = egui::Context::default();
        let mut toolbox = Toolbox {
            server: "example.invalid".into(),
            executable: "/usr/bin/wc".into(),
            trusted: true,
            ..Default::default()
        };
        for page in [
            Page::Search,
            Page::Compare,
            Page::Rename,
            Page::Archive,
            Page::Checksums,
            Page::Resume,
            Page::Network,
            Page::Plugins,
        ] {
            toolbox.page = page;
            let _ = context.run(egui::RawInput::default(), |ctx| {
                assert!(
                    toolbox
                        .show(
                            ctx,
                            temp.path(),
                            &target,
                            &sources,
                            Some(source.clone()),
                            &mut vec![]
                        )
                        .is_none()
                );
            });
            let (_, confirmation) = toolbox
                .build(temp.path(), &target, &sources, Some(source.clone()))
                .unwrap();
            assert_eq!(
                confirmation,
                matches!(page, Page::Network | Page::Plugins | Page::Resume)
            );
        }
        toolbox.page = Page::Resume;
        let (work, confirm) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
        assert!(confirm);
        assert!(
            matches!(work, Work::ResumeCopy(ref path, ref destination) if *path==source && *destination==target.join("source.txt"))
        );
        assert!(toolbox.build(temp.path(), &target, &[], None).is_err());
        toolbox.resume_name = "../escape".into();
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.resume_name = "saved.bin".into();
        toolbox.resume_forget = true;
        let (work, confirm) = toolbox.build(temp.path(), &target, &[], None).unwrap();
        assert!(
            confirm
                && matches!(work, Work::ResumeForget(ref path) if *path==target.join("saved.bin"))
        );
        toolbox.resume_tree = true;
        let (work, confirm) = toolbox.build(temp.path(), &target, &[], None).unwrap();
        assert!(
            confirm
                && matches!(work, Work::ResumeTreeForget(ref path) if *path==target.join("saved.bin"))
        );
        toolbox.resume_forget = false;
        let (work, confirm) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
        assert!(
            confirm
                && matches!(work, Work::ResumeTree(ref path, ref destination) if *path==source && *destination==target.join("saved.bin"))
        );
        let _ = context.run(egui::RawInput::default(), |ctx| {
            toolbox.show(ctx, temp.path(), &target, &sources, None, &mut vec![]);
        });
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        toolbox.page = Page::Checksums;
        toolbox.checksum_mode = 1;
        let (Work::ChecksumList { destination, .. }, confirm) =
            toolbox.build(temp.path(), &target, &sources, None).unwrap()
        else {
            panic!("Expected checksum export")
        };
        assert!(confirm);
        assert_eq!(destination, temp.path().join("SHA256SUMS"));
        toolbox.checksum_name = "../escape".into();
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.checksum_mode = 2;
        let (work, confirm) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
        assert!(matches!(work, Work::VerifyChecksums(_)));
        assert!(!confirm);
        assert!(toolbox.build(temp.path(), &target, &[], None).is_err());
        toolbox.page = Page::Archive;
        toolbox.archive_mode = 1;
        assert!(
            toolbox
                .build(temp.path(), &target, &sources, None)
                .unwrap()
                .1
        );
        for name in ["archive.tar", "archive.tar.gz", "archive.tgz"] {
            toolbox.output = name.into();
            let (work, confirm) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
            assert!(confirm);
            assert!(matches!(work, Work::TarCreate(_, _)));
            toolbox.zip_password_enabled = true;
            assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
            toolbox.zip_password_enabled = false;
        }
        toolbox.output = "archive.7z".into();
        let (seven, confirm) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
        assert!(confirm && matches!(seven, Work::SevenCreate(_, _)));
        toolbox.zip_password_enabled = true;
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.archive_mode = 2;
        assert!(
            toolbox
                .build(temp.path(), &target, &[temp.path().join("source.7z")], None)
                .is_err()
        );
        toolbox.zip_password_enabled = false;
        let (seven, confirm) = toolbox
            .build(temp.path(), &target, &[temp.path().join("source.7z")], None)
            .unwrap();
        assert!(confirm && matches!(seven, Work::SevenExtract(_, _)));
        toolbox.archive_mode = 1;
        toolbox.archive_mode = 2;
        let (rar, confirm) = toolbox
            .build(
                temp.path(),
                &target,
                &[temp.path().join("source.rar")],
                None,
            )
            .unwrap();
        assert!(confirm && matches!(rar, Work::RarExtract(_, _)));
        toolbox.zip_password_enabled = true;
        assert!(
            toolbox
                .build(
                    temp.path(),
                    &target,
                    &[temp.path().join("source.rar")],
                    None
                )
                .is_err()
        );
        toolbox.zip_password_enabled = false;
        toolbox.archive_mode = 1;
        toolbox.output = "archive.rar".into();
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.output = "archive.unknown".into();
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.output = "archive.zip".into();
        toolbox.zip_password_enabled = true;
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        *toolbox.zip_password = "public-fixture-password".into();
        let (encrypted, confirmed) = toolbox.build(temp.path(), &target, &sources, None).unwrap();
        assert!(confirmed);
        assert!(matches!(encrypted, Work::ZipCreate(_, _, Some(_))));
        assert!(!encrypted.summary().contains("public-fixture-password"));
        assert!(encrypted.summary().contains("AES-256"));
        toolbox.archive_mode = 2;
        assert!(matches!(
            toolbox
                .build(temp.path(), &target, &sources, None)
                .unwrap()
                .0,
            Work::ZipExtract(_, _, Some(_))
        ));
        assert!(
            toolbox
                .build(
                    temp.path(),
                    &target,
                    &[temp.path().join("example.tar")],
                    None
                )
                .is_err()
        );
        toolbox.output = "../escape".into();
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        toolbox.page = Page::Network;
        let _ = context.run(egui::RawInput::default(), |ctx| {
            toolbox.show(ctx, temp.path(), &target, &sources, None, &mut vec![]);
        });
        assert!(
            toolbox.zip_password.is_empty(),
            "Leaving archive page clears the secret"
        );
        for port in ["0", "65536", "-1", "22 -oProxyCommand=bad"] {
            toolbox.port = port.into();
            assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        }
        toolbox.port = "2222".into();
        let (Work::Remote(remote), confirmed) =
            toolbox.build(temp.path(), &target, &sources, None).unwrap()
        else {
            panic!("Expected remote task")
        };
        assert!(confirmed);
        assert_eq!(remote.port.unwrap().get(), 2222);
        assert!(!remote.use_netrc);
        toolbox.page = Page::Plugins;
        toolbox.trusted = false;
        assert!(toolbox.build(temp.path(), &target, &sources, None).is_err());
        assert_eq!(std::fs::read_to_string(source).unwrap(), "example");
        assert_eq!(std::fs::read_dir(target).unwrap().count(), 0);
    }
}
