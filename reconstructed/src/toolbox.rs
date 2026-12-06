use crate::{
    files,
    operations::error,
    tools::{Protocol, Remote, RemoteAction},
    work::Work,
};
use crate::form;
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
    /// What the main button does on the current page.
    fn action_label(&self) -> &'static str {
        match self.page {
            Page::Search => "Zoeken",
            Page::Compare => if self.archive_mode == 0 { "Vergelijken" } else if self.archive_mode == 1 { "Diff tonen" } else { "Samenvoegen" },
            Page::Rename => "Plan maken",
            Page::Archive => ["Bekijken", "Inpakken", "Uitpakken"][self.archive_mode.min(2) as usize],
            Page::Checksums => ["Berekenen", "Lijst maken", "Controleren"][self.checksum_mode.min(2) as usize],
            Page::Resume => if self.resume_forget { "Opruimen" } else { "Kopiëren" },
            Page::Network => match self.remote_action {
                RemoteAction::List => "Lijst ophalen",
                RemoteAction::Browse => "Verbinden",
                RemoteAction::Download => "Downloaden",
                RemoteAction::Upload => "Uploaden",
                RemoteAction::Resume => "Hervatten",
                _ => "Uitvoeren",
            },
            Page::Plugins => "Uitvoeren",
        }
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
        let action = self.action_label();
        form::window(context, "Gereedschappen").id(egui::Id::new("toolbox")).open(&mut open).default_width(720.0).min_width(680.0).show(context, |ui| {
            let mut page = self.page;
            if form::segmented(ui, &mut page, &[(Page::Search, "Zoeken"), (Page::Compare, "Vergelijken"), (Page::Rename, "Hernoemen"), (Page::Archive, "Archieven"), (Page::Checksums, "SHA-256"), (Page::Resume, "Hervatten"), (Page::Network, "Netwerk"), (Page::Plugins, "Plugins")]) {
                self.page = page;
                self.archive_mode = 0;
            }
            ui.add_space(6.0);
            form::note(ui, &format!("{}   →   {}   ·   {} geselecteerd", form::short_path(directory), form::short_path(other), sources.len()));
            let body = (ui.ctx().content_rect().height() * 0.62).max(220.0);
            egui::ScrollArea::vertical().id_salt("toolbox-body").max_height(body).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                match self.page {
                Page::Resume => {
                    form::section(ui, "Kopiëren met hervatten", |ui| {
                        form::note(ui, "Eén lokale bron naar het andere lokale paneel kopiëren of een afgebroken kopie hervatten.");
                        form::row(ui, "Bron", |ui| { ui.radio_value(&mut self.resume_tree, false, "Bestand"); ui.radio_value(&mut self.resume_tree, true, "Volledige map"); });
                        form::text_row(ui, "Doelnaam", &mut self.resume_name, "leeg = bronnaam; bij hervatten dezelfde naam");
                        form::row(ui, "", |ui| ui.checkbox(&mut self.resume_forget, "Alleen opgeslagen voortgang naar prullenmand"));
                    });
                    form::note(ui, "Maximaal 4 GiB. Bronidentiteit/SHA-256 en opgeslagen prefix worden gecontroleerd. Alleen resterende bytes worden geschreven; volledige prefix wordt herlezen. Map: maximaal 10.000 knopen, volledige broninventaris, doelmap pas na eindcontrole zichtbaar. Geen automatisch starten, overschrijven of netwerk. Geen metadata-backup; bestanden 0600/mappen 0700.");
                    form::callout(ui, "Private plaintext-voortgang blijft op schijf na annulering/fouten. Na succes blijven status/bestandsreceipts staan. Gebruik bij hervatten/opruimen hetzelfde type en dezelfde doelnaam. Opruimen raakt niet de bron of de uiteindelijke bestemming.");
                }
                Page::Search => {
                    form::section(ui, "Naam", |ui| {
                        form::text_row(ui, "Patroon", &mut self.name, "leeg = alles");
                        form::row(ui, "Soort", |ui| { form::segmented(ui, &mut self.pattern, &[(crate::search::Pattern::Literal, "Deel van naam"), (crate::search::Pattern::Wildcard, "* en ?"), (crate::search::Pattern::Regex, "Regex")]); });
                        form::note(ui, "Naamdeel/wildcards zijn hoofdletterongevoelig; * en ? gelden voor de volledige naam. Regex standaard hoofdlettergevoelig; (?i) negeert hoofdletters, ^ en $ begrenzen de naam.");
                    });
                    form::section(ui, "Inhoud", |ui| {
                        form::text_row(ui, "Bevat tekst", &mut self.content, "optioneel");
                        form::row(ui, "", |ui| ui.checkbox(&mut self.content_regex, "Inhoud is regex"));
                        form::row(ui, "", |ui| ui.checkbox(&mut self.search_archives, "Ook in archieven zoeken (ZIP/TAR/7z/RAR/ISO/…)"));
                        form::note(ui, "Maximaal 16 MiB per bestand; grotere bestanden worden als niet onderzocht gerapporteerd. In archieven: namen en inhoud van leden ≤16 MiB.");
                    });
                    form::section(ui, "Grootte en datum", |ui| {
                        form::row(ui, "Grootte (bytes)", |ui| {
                            let half = (ui.available_width() - 30.0) / 2.0;
                            ui.add_sized([half, 22.0], form::field(ui, &mut self.min_size, "minimum"));
                            ui.label("–");
                            ui.add_sized([half, 22.0], form::field(ui, &mut self.max_size, "maximum"));
                        });
                        form::row(ui, "Gewijzigd (UTC)", |ui| {
                            let half = (ui.available_width() - 30.0) / 2.0;
                            ui.add_sized([half, 22.0], form::field(ui, &mut self.after, "vanaf JJJJ-MM-DD"));
                            ui.label("–");
                            ui.add_sized([half, 22.0], form::field(ui, &mut self.before, "t/m JJJJ-MM-DD"));
                        });
                    });
                    form::note(ui, "Recursief, maximaal 100.000 onderzochte items / 10.000 resultaten; symlinks niet gevolgd. Lege velden = geen grens.");
                }
                Page::Compare => {
                    form::section(ui, "Wat vergelijken", |ui| {
                        ui.radio_value(&mut self.archive_mode, 0, "Mappen vergelijken op SHA-256, daarna verschillen synchroniseren");
                        ui.radio_value(&mut self.archive_mode, 1, "Tekstbestanden vergelijken (uitgelijnde unified diff)");
                        ui.radio_value(&mut self.archive_mode, 2, "Driewegmerge naar een nieuw editorconcept");
                    });
                    if self.archive_mode == 0 {
                        form::section(ui, "Synchroniseren", |ui| {
                            for mode in [crate::sync::Mode::Update, crate::sync::Mode::Mirror, crate::sync::Mode::Both] { ui.radio_value(&mut self.sync_mode, mode, mode.label()); }
                        });
                    } else {
                        form::section(ui, "Bestanden", |ui| {
                            form::row(ui, "Ander bestand", |ui| ui.label(other_file.as_ref().map(|p| form::short_path(p)).unwrap_or_else(|| "niet geselecteerd".into())));
                            if self.archive_mode == 2 {
                                form::text_row(ui, "Basisversie", &mut self.merge_base, "absoluut pad van de gemeenschappelijke versie");
                                form::text_row(ui, "Uitvoernaam", &mut self.merge_name, "nieuwe naam in de actieve map");
                            }
                            form::note(ui, "UTF-8, maximaal 1 MiB per bestand. Vergelijkt momentopnames; invoerbestanden worden niet gewijzigd.");
                        });
                    }
                    form::note(ui, "Eerst een selecteerbaar plan, daarna bevestigen. Geen permanente verwijdering of globale rollback.");
                    if self.archive_mode == 0 && self.sync_mode == crate::sync::Mode::Mirror {
                        form::callout(ui, "Spiegelen kan hele extra doelmappen naar de prullenmand verplaatsen.");
                    } else if self.archive_mode == 0 {
                        form::note(ui, "Spiegelen kan hele extra doelmappen naar de prullenmand verplaatsen.");
                    }
                }
                Page::Rename => {
                    form::section(ui, "Hernoemen", |ui| {
                        form::text_row(ui, "Zoek in naam", &mut self.find, "");
                        form::text_row(ui, "Vervang door", &mut self.replace, "");
                        form::row(ui, "", |ui| ui.checkbox(&mut self.rename_regex, "Regex ($1 / ${naam} voor groepen, $$ voor een dollarteken)"));
                        form::text_row(ui, "Voorvoegsel", &mut self.prefix, "optioneel");
                        form::row(ui, "", |ui| ui.checkbox(&mut self.number, "Nummer toevoegen (001_, 002_, …)"));
                    });
                    form::note(ui, "Eerst een volledig hernoemplan; bestaande namen worden geweigerd. Geen automatische rollback.");
                }
                Page::Archive => {
                    form::section(ui, "Actie", |ui| {
                        ui.radio_value(&mut self.archive_mode, 0, "Geselecteerd archief bekijken");
                        ui.radio_value(&mut self.archive_mode, 1, "Selectie inpakken in een nieuw archief in het andere paneel");
                        ui.radio_value(&mut self.archive_mode, 2, "Uitpakken in een nieuwe map in het andere paneel");
                        form::note(ui, "Lezen en uitpakken: ZIP, TAR, 7z, RAR, ISO, CAB, LHA, XAR, CPIO, gz, bz2, xz. Aanmaken: ZIP, TAR (.tar/.tar.gz/.tgz), 7z; het formaat volgt de extensie.");
                    });
                    if self.archive_mode != 0 {
                        form::section(ui, if self.archive_mode == 1 { "Nieuw archief" } else { "Uitpakken" }, |ui| {
                            form::text_row(ui, if self.archive_mode == 1 { "Archiefnaam" } else { "Mapnaam" }, &mut self.output, if self.archive_mode == 1 { "naam.zip / .tar / .tgz / .7z" } else { "nieuwe map" });
                            form::row(ui, "", |ui| ui.checkbox(&mut self.zip_password_enabled, "ZIP-wachtwoord gebruiken"));
                            if self.zip_password_enabled {
                                form::row(ui, "Wachtwoord", |ui| {
                                    let mut field = egui::TextEdit::singleline(&mut *self.zip_password).password(true).char_limit(1024).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 4)).hint_text(egui::RichText::new("nieuwe ZIP: minimaal 12 tekens").color(ui.visuals().weak_text_color())).show(ui);
                                    // ponytail: no retained undo history for secrets; GUI/OS memory is not a secure enclave.
                                    field.state.clear_undoer();
                                    field.state.store(ui.ctx(), field.response.id);
                                });
                                form::note(ui, "Nieuwe ZIP: WinZip AES-256. Namen blijven zichtbaar. Gebruik een lange unieke wachtwoordzin; legacy ZIP-KDF. Niet bewaard. Finder ondersteunt AES-ZIP mogelijk niet.");
                            }
                        });
                    }
                    form::note(ui, "Geen overschrijven of links/speciale bestanden. Maximaal 4 GiB totaal / 512 MiB per item. Geen herstel van macOS-metadata/ACLs; sparse/globale TAR-extensies geweigerd.");
                }
                Page::Checksums => {
                    form::section(ui, "Actie", |ui| {
                        ui.radio_value(&mut self.checksum_mode, 0, "Hashes berekenen / één verwachte hash controleren");
                        ui.radio_value(&mut self.checksum_mode, 1, "Checksumlijst maken van selectie (mappen recursief)");
                        ui.radio_value(&mut self.checksum_mode, 2, "Geselecteerde checksumlijst controleren");
                        if self.checksum_mode == 0 { form::text_row(ui, "Verwachte hash", &mut self.expected, "optioneel; SHA-256 van één bestand"); }
                        if self.checksum_mode == 1 { form::text_row(ui, "Lijstnaam", &mut self.checksum_name, "nieuwe naam in de actieve map"); }
                    });
                    form::note(ui, "sha256sum-formaat, relatieve UTF-8-paden vanaf de lijstmap. Geen GNU-escapes, symlinks of speciale bestanden. Maximaal 4 MiB / 100.000 vermeldingen. Niet-vermelde bestanden worden niet gecontroleerd. Bestaande lijsten worden niet overschreven.");
                }
                Page::Network => {
                    let mut chosen = None;
                    let mut remove = None;
                    form::section(ui, "Profielen", |ui| {
                        if self.connections.is_empty() { form::note(ui, "Nog geen opgeslagen profielen."); }
                        egui::ScrollArea::vertical().id_salt("connections").max_height(110.0).show(ui, |ui| {
                            for (index, profile) in self.connections.iter().enumerate() {
                                ui.push_id(&profile.name, |ui| { ui.horizontal(|ui| {
                                    if ui.add(egui::Button::new((egui::RichText::new(egui_phosphor::regular::PLUGS_CONNECTED), profile.name.as_str())).frame(false)).on_hover_text("Profiel laden").clicked() { chosen = Some(index); }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if crate::chrome::icon_button(ui, egui_phosphor::regular::TRASH, "Profiel verwijderen").clicked() { remove = Some(index); }
                                    });
                                }); });
                            }
                        });
                        form::row(ui, "Opslaan als", |ui| {
                            ui.add_sized([(ui.available_width() - 120.0).max(80.0), 22.0], form::field(ui, &mut self.profile_name, "naam voor deze verbinding"));
                            if ui.button("Profiel toevoegen").clicked() { self.error = self.save_profile().err().map(|e| e.to_string()).unwrap_or_default(); }
                        });
                        form::note(ui, "Zonder wachtwoorden; bewaard via Instellingen bewaren of bij normaal afsluiten.");
                    });
                    if let Some(index) = chosen { self.load_profile(index); }
                    if let Some(index) = remove { self.connections.remove(index); }
                    form::section(ui, "Verbinding", |ui| {
                        form::row(ui, "Protocol", |ui| { form::segmented(ui, &mut self.protocol, &[(Protocol::Sftp, "SFTP"), (Protocol::Ftps, "FTPS"), (Protocol::Ftp, "FTP (onversleuteld)")]); });
                        form::text_row(ui, "Server", &mut self.server, if self.protocol == Protocol::Sftp { "gebruiker@host of SSH-configalias" } else { "host" });
                        form::text_row(ui, "Poort", &mut self.port, if self.protocol == Protocol::Sftp { "leeg = 22 / SSH-configuratie" } else { "leeg = protocolstandaard" });
                        if self.protocol != Protocol::Sftp { form::row(ui, "Inloggen", |ui| ui.checkbox(&mut self.use_netrc, "Mijn ~/.netrc gebruiken (anders anoniem)")); }
                        if self.protocol == Protocol::Ftps {
                            form::text_row(ui, "Eigen CA-bundel", &mut self.ca_file, "absoluut PEM-pad, max. 1 MiB; leeg = systeemvertrouwen");
                            form::note(ui, "Certificaat- en hostnaamcontrole blijven aan. Alleen een CA kiezen die je zelf vertrouwt.");
                        }
                        form::note(ui, "SFTP gebruikt bestaande SSH-sleutels/agent en known_hosts; onbekende hosts worden geweigerd. FTP(S) gebruikt alleen na aanvinken ~/.netrc; anders anoniem. Vernier bewaart geen wachtwoorden.");
                    });
                    form::section(ui, "Actie", |ui| {
                        form::row(ui, "Wat", |ui| { form::segmented(ui, &mut self.remote_action, &[(RemoteAction::List, "Lijst"), (RemoteAction::Browse, "Bladeren"), (RemoteAction::Download, "Download"), (RemoteAction::Upload, "Upload"), (RemoteAction::Resume, "Hervatten")]); });
                        form::text_row(ui, "Extern pad", &mut self.remote, "absoluut; voor lijst een map eindigend op /");
                        if self.remote_action == RemoteAction::Download { form::text_row(ui, "Lokale naam", &mut self.local_name, "nieuwe bestandsnaam in het andere paneel"); }
                        if self.remote_action == RemoteAction::Resume {
                            form::text_row(ui, "Deelbestand", &mut self.local_name, "bestaand gedeeltelijk bestand in het andere paneel");
                            form::note(ui, "Het kleinere gedeeltelijke bestand wordt aangevuld; een groter of even groot bestand wordt geweigerd.");
                        }
                        form::note(ui, "Externe opdracht maximaal 120 seconden.");
                    });
                    if self.remote_action == RemoteAction::Upload { form::callout(ui, "Upload: lokale momentopname → serverstaging → hernoemen. Kan bestaand doel/rechten vervangen; server bepaalt rechten van staging. Bij fouten mogelijk achtergebleven staging of onzekere publicatie."); }
                    if self.protocol == Protocol::Ftp { form::callout(ui, "FTP is onversleuteld: bestandsnamen, inhoud en .netrc-gegevens gaan leesbaar over het netwerk."); }
                }
                Page::Plugins => {
                    form::section(ui, "Plugin", |ui| {
                        form::text_row(ui, "Programma", &mut self.executable, "absoluut pad naar executable of script");
                        form::row(ui, "", |ui| {
                            if ui.button("Registreren").clicked() { let path = PathBuf::from(&self.executable); if path.is_absolute() && path.is_file() && !plugins.contains(&path) { plugins.push(path); } }
                            if ui.button("Registratie verwijderen").clicked() { plugins.retain(|p| p != &PathBuf::from(&self.executable)); }
                            if ui.button("Voorbeeldplugin").on_hover_text("Native metadata-voorbeeldplugin").clicked() { self.executable = crate::tools::example_plugin().to_string_lossy().into_owned(); self.trusted = false; self.restricted = true; }
                        });
                    });
                    if !plugins.is_empty() {
                        form::section(ui, "Geregistreerd", |ui| {
                            for path in plugins.iter() { if ui.selectable_label(self.executable == path.to_string_lossy(), path.display().to_string()).clicked() { self.executable = path.to_string_lossy().into_owned(); self.trusted = false; } }
                        });
                    }
                    form::section(ui, "Rechten", |ui| {
                        ui.checkbox(&mut self.restricted, "macOS-sandbox: alleen lezen, geen netwerk (geen onbeperkte fallback)");
                        ui.checkbox(&mut self.trusted, "Ik vertrouw deze executable en geef toestemming om die uit te voeren");
                    });
                    if !self.restricted { form::callout(ui, "Onbeperkte gebruikersrechten: plugin kan bestanden wijzigen en netwerk gebruiken."); }
                    form::callout(ui, "Alleen vertrouwde plugins, ook met beperking. Systeemruntime en algemene bestandsmetadata blijven leesbaar. Cache-schrijvers/extra runtimes kunnen worden geweigerd.");
                    form::note(ui, "API v1: het geselecteerde absolute pad is argv[1]; tekstresultaat via stdout. Geen Windows Total Commander-plugincompatibiliteit.");
                }
                }
            });
            if !self.error.is_empty() { ui.add_space(6.0); form::error(ui, &self.error); }
            ui.add_space(10.0);
            form::actions(ui, |ui| { execute = form::primary(ui, action, true, false).clicked(); });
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
