use crate::{
    checksums,
    operations::{self as ops, Conflict, Control, error},
    tools,
};
use std::{io, path::PathBuf};

#[derive(Clone)]
pub enum Work {
    Transfer {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        moving: bool,
        conflict: Conflict,
    },
    Trash(Vec<PathBuf>),
    ResumeCopy(PathBuf, PathBuf),
    ResumeForget(PathBuf),
    ResumeTree(PathBuf, PathBuf),
    ResumeTreeForget(PathBuf),
    Search {
        root: PathBuf,
        name: String,
        pattern: crate::search::Pattern,
        options: crate::search::Options,
        content: String,
    },
    Compare(PathBuf, PathBuf, crate::sync::Mode),
    Sync(crate::sync::Plan),
    RenamePreview {
        sources: Vec<PathBuf>,
        find: String,
        replace: String,
        prefix: String,
        number: bool,
        regex: bool,
    },
    Rename(ops::RenamePlan),
    Checksums {
        sources: Vec<PathBuf>,
        expected: String,
    },
    ChecksumList {
        root: PathBuf,
        sources: Vec<PathBuf>,
        destination: PathBuf,
    },
    VerifyChecksums(PathBuf),
    ZipList(PathBuf),
    TarList(PathBuf),
    TarExtract(PathBuf, PathBuf),
    TarCreate(Vec<PathBuf>, PathBuf),
    SevenCreate(Vec<PathBuf>, PathBuf),
    SevenExtract(PathBuf, PathBuf),
    RarExtract(PathBuf, PathBuf),
    ZipCreate(Vec<PathBuf>, PathBuf, Option<tools::ZipPassword>),
    ZipExtract(PathBuf, PathBuf, Option<tools::ZipPassword>),
    ArchiveSelected(crate::archive::Source, Vec<PathBuf>, PathBuf),
    ArchiveMoveCopy(Box<crate::archive_move::Plan>),
    ArchiveMoveFinish(Box<crate::archive_move::Copied>),
    ArchiveWriteback(Box<crate::archive_writeback::Request>),
    ArchiveSave(
        crate::archive::Source,
        crate::archive_edit::Edit,
        Option<tools::ZipPassword>,
    ),
    ArchiveEdit(
        crate::archive::Source,
        crate::archive_edit::Edit,
        PathBuf,
        Option<tools::ZipPassword>,
    ),
    Remote(tools::Remote),
    ArchiveImportPrepare(Box<crate::archive_relay::Request>),
    ArchiveImport(Box<crate::archive_relay::Plan>),
    ArchiveRelayPrepare(crate::archive::Source, Vec<PathBuf>, Box<tools::Remote>),
    RemoteRelayPrepare(
        tools::Remote,
        Vec<crate::remote_browser::Entry>,
        Box<tools::Remote>,
    ),
    RemoteRelayUpload(crate::remote_relay::Plan),
    RemoteTreePlan(tools::Remote),
    RemoteSelectionPlan(tools::Remote, Vec<crate::remote_browser::Entry>),
    /// Download list: (absolute remote directory ending in /, entry); `remote.local` is the new map.
    RemoteListPlan(tools::Remote, Vec<(String, crate::remote_browser::Entry)>),
    RemoteTree(crate::remote_tree::Plan),
    RemoteUploadPlan(tools::Remote),
    RemoteUploadSelectionPlan(tools::Remote, Vec<PathBuf>),
    RemoteUpload(crate::remote_upload::Plan),
    Plugin(PathBuf, PathBuf, bool),
    TextCompare(PathBuf, PathBuf),
    System(crate::jobs::SysJob),
    TextMerge {
        left: PathBuf,
        base: PathBuf,
        right: PathBuf,
        output: PathBuf,
    },
}
impl Work {
    pub fn summary(&self) -> String {
        match self {
            Self::System(job) => job.summary(),
            Self::Transfer {
                sources,
                destination,
                moving,
                ..
            } => format!(
                "{} items {} naar {}",
                sources.len(),
                if *moving { "verplaatsen" } else { "kopiëren" },
                destination.display()
            ),
            Self::Trash(paths) => format!(
                "{} items naar macOS-prullenmand (geen permanent verwijderen):\n{}",
                paths.len(),
                paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Self::Sync(plan) => format!(
                "{} geselecteerde wijzigingen tussen {} en {}. {} items (eventueel hele mappen) gaan naar de prullenmand. Kopieerrichting is per rij gekozen; bestaande bestanden kunnen worden vervangen. Geen globale rollback.",
                plan.entries.iter().filter(|i| i.selected).count(),
                plan.source.display(),
                plan.destination.display(),
                plan.entries
                    .iter()
                    .filter(|i| i.selected && i.change == crate::sync::Change::Trash)
                    .count()
            ),
            Self::Rename(plan) => format!(
                "Het zojuist getoonde plan met {} hernoemingen toepassen",
                plan.pairs.len()
            ),
            Self::ChecksumList {
                root,
                sources,
                destination,
            } => format!(
                "SHA-256-lijst maken van {} geselecteerde items (mappen recursief) vanaf {} naar {}. Bestaande lijsten worden niet overschreven.",
                sources.len(),
                root.display(),
                destination.display()
            ),
            Self::ResumeTree(source, destination) => format!(
                "Hervatbare gegevenskopie van MAP {} → NIEUWE map {}. Maximaal 10.000 knopen/4 GiB; volledige SHA-256-inventaris, byte-resume per bestand en hercontrole vóór publicatie van de hele map. Private plaintext-voortgang/receipts blijven staan bij fouten én na succes. Geen samenvoegen, metadata-backup, links, netwerk of automatische herstart. Bestanden 0600/mappen 0700.",
                source.display(),
                destination.display()
            ),
            Self::ResumeTreeForget(destination) => format!(
                "Alleen de bij map {} horende mapvoortgang, gedeeltelijke boom en bestandsreceipts naar prullenmand. Bron en uiteindelijke doelmap blijven staan; actieve/ongeldige opslag wordt geweigerd.",
                destination.display()
            ),
            Self::ResumeCopy(source, destination) => format!(
                "Hervatbare gegevenskopie: {} → NIEUW bestand {}. Eén lokaal bestand, maximaal 4 GiB; SHA-256 en volledige controle van opgeslagen prefix. Private PLAINTEXT-voortgang blijft bij fouten/annulering bewaard; kies dezelfde bron/doelnaam om bevestigd te hervatten. Geen automatische start, mappen, metadata-backup of overschrijven; uitvoer 0600. Na voltooiing blijft een kleine statusmap staan.",
                source.display(),
                destination.display()
            ),
            Self::ResumeForget(destination) => format!(
                "Alleen de bij {} horende hervatstatus en eventuele gedeeltelijke kopie naar prullenmand. Bron en uiteindelijke doelbestand blijven staan. Actieve/verkeerd gevormde opslag wordt geweigerd.",
                destination.display()
            ),
            Self::RarExtract(source, path) => format!(
                "{} (RAR/ISO/CAB/LHA/XAR/CPIO/gz/bz2/xz) uitpakken naar NIEUWE map {}; native macOS-lezer in sandbox, private TAR-staging tot 4 GiB + 128 MiB, geen wachtwoorden/RAR-volumes/metadataherstel.",
                source.display(),
                path.display()
            ),
            Self::SevenExtract(source, path) => format!(
                "7z uitpakken: {} → NIEUWE map {}. Bron maximaal 32 MiB; geen metadataherstel. Versleutelde 7z alleen via de archiefbrowser. Private plaintext-TAR-staging.",
                source.display(),
                path.display()
            ),
            Self::SevenCreate(sources, path) => format!(
                "7z maken: {} bronnen → {}. Private plaintext-TAR, LZMA2 met 1 MiB dictionary en één thread. Maximaal 512 MiB/bestand, 4 GiB inhoud, 32 MiB uitvoer en 1 MiB header; vóór publicatie volledig nagelezen. Geen wachtwoord of metadata-backup; bronnen blijven behouden.",
                sources.len(),
                path.display()
            ),
            Self::TarCreate(sources, path) => format!(
                "{} geselecteerde items in NIEUW TAR/TAR.GZ-archief {}. Geen overschrijven, links of metadataherstel; maximaal 512 MiB/bestand, 4 GiB totaal.",
                sources.len(),
                path.display()
            ),
            Self::TarList(path) => format!("TAR/TAR.GZ inhoud lezen: {}", path.display()),
            Self::TarExtract(source, destination) => format!(
                "{} uitpakken naar NIEUWE map {}. Geen overschrijven; links/speciale bestanden geweigerd; geen herstel van archiefrechten/ACLs.",
                source.display(),
                destination.display()
            ),
            Self::ZipList(path) => format!("Archief bladeren (alleen-lezen): {}", path.display()),
            Self::ZipCreate(paths, path, password) => format!(
                "{} geselecteerde items in nieuwe ZIP: {}. {} ",
                paths.len(),
                path.display(),
                if password.is_some() {
                    "WinZip AES-256; bestandsnamen blijven zichtbaar."
                } else {
                    "Onversleuteld."
                }
            ),
            Self::ArchiveSelected(source, paths, destination) => format!(
                "{} geselecteerde archiefpaden uit {} naar NIEUWE map {}. Mappen recursief, interne paden behouden, geen overschrijven. Voorbeeld van maximaal 10 paden:\n{}",
                paths.len(),
                source.display_path.display(),
                destination.display(),
                paths
                    .iter()
                    .take(10)
                    .map(|p| crate::clipped(&p.display().to_string(), 180))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Self::ArchiveMoveCopy(plan) => plan.summary(),
            Self::ArchiveMoveFinish(plan) => plan.summary(),
            Self::ArchiveWriteback(request) => request.summary(),
            Self::ArchiveSave(source, edit, password) => format!(
                "OP BRONLOCATIE OPSLAAN: {}\n{}\nDe bewerking wordt eerst in een nieuwe kandidaat uitgevoerd, daarna wordt het bronarchief atomisch omgewisseld. OUDE VERSIE blijft als herstelkopie in een aparte map naast de bron; oude versleuteling blijft behouden en kan plaintext zijn. {} Zelfde formaat, bron/resultaat ≤32 MiB; volledige inhoudscontrole. Private PLAINTEXT-staging tot circa 8 GiB + 128 MiB plus archiefkopieën/bestandsmetadata; geen secure erase. Buitenste bestandsmetadata overnemen, geen backup van oorspronkelijke metadata binnen het archief. Geen geneste writeback, automatisch herstel, secure erase of stroomuitvalgarantie. Sluit/heropen de browser na opslaan.",
                source.display_path.display(),
                edit.summary(),
                if password.is_some() {
                    "Nieuwe inhoud AES-256."
                } else {
                    "Nieuwe inhoud onversleuteld."
                }
            ),
            Self::ArchiveEdit(source, edit, path, password) => format!(
                "{}\nBron behouden: {}\nNIEUW ARCHIEF: {}\n{} Alle broninhoud wordt gecontroleerd en tijdelijk uitgepakt (max. 4 GiB, bij toevoegen maximaal 512 MiB extra importsnapshot). Geen metadata-/compressiebehoud of terugschrijven naar bovenliggende archieven.",
                edit.summary(),
                source.display_path.display(),
                path.display(),
                if password.is_some() {
                    "Uitvoer AES-256; één sleutel voor alle bestanden."
                } else {
                    "Uitvoer ONVERSLEUTELD."
                }
            ),
            Self::ZipExtract(source, path, _) => format!(
                "{} uitpakken naar nieuwe map {}",
                source.display(),
                path.display()
            ),
            Self::ArchiveImportPrepare(request) => request.summary(),
            Self::ArchiveImport(plan) => plan.summary(),
            Self::ArchiveRelayPrepare(source, paths, destination) => {
                crate::remote_relay::archive_summary(source, paths, destination)
            }
            Self::RemoteRelayPrepare(source, entries, destination) => {
                crate::remote_relay::summary(source, entries, destination)
            }
            Self::RemoteRelayUpload(plan) => plan.summary(),
            Self::RemoteTreePlan(remote) => format!(
                "Alleen inventariseren: {}:{} → {}",
                remote.server,
                remote.path,
                remote.local.display()
            ),
            Self::RemoteSelectionPlan(remote, entries) => format!(
                "Alleen-lezen plan voor {} geselecteerde externe items: {}:{} → {}",
                entries.len(),
                remote.server,
                remote.path,
                remote.local.display()
            ),
            Self::RemoteListPlan(remote, items) => format!(
                "Alleen-lezen plan voor downloadlijst ({} items): {} → nieuwe map {}",
                items.len(),
                remote.server,
                remote.local.display()
            ),
            Self::RemoteTree(plan) => plan.summary(),
            Self::RemoteUploadPlan(remote) => format!(
                "Alleen uploadplan maken: {} → {}:{}",
                remote.local.display(),
                remote.server,
                remote.path
            ),
            Self::RemoteUploadSelectionPlan(remote, sources) => format!(
                "Alleen-lezen uploadplan: {} bronnen → nieuwe externe map {}:{}",
                sources.len(),
                remote.server,
                remote.path
            ),
            Self::RemoteUpload(plan) => plan.summary(),
            Self::Remote(remote) => format!(
                "{} · {} op {}:{}\nPoort: {} · Authenticatie: {}\nLokaal: {}\nUpload maakt een lokale momentopname (extra schijfruimte), verstuurt naar een unieke stagingnaam en hernoemt daarna. Publicatie kan het einddoel vervangen; serverrechten gelden, bestaande ACLs/rechten worden niet behouden. Bij fouten kan staging achterblijven; na een verloren antwoord is publicatie onzeker. FTP zonder TLS is onversleuteld.",
                match remote.action {
                    tools::RemoteAction::List => "Lijst",
                    tools::RemoteAction::Mkdir => "Nieuwe externe map",
                    tools::RemoteAction::Browse => "Bladeren",
                    tools::RemoteAction::Download => "Download (nieuw lokaal bestand)",
                    tools::RemoteAction::Resume =>
                        "Download hervatten (toevoegen aan kleiner lokaal bestand)",
                    tools::RemoteAction::Upload => "Upload (kan extern vervangen)",
                },
                match remote.protocol {
                    tools::Protocol::Sftp => "SFTP",
                    tools::Protocol::Ftps => "FTPS",
                    tools::Protocol::Ftp => "FTP (onversleuteld)",
                },
                remote.server,
                remote.path,
                remote
                    .port
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "standaard / SSH-config".into()),
                if remote.protocol == tools::Protocol::Sftp {
                    "SSH-sleutel/agent"
                } else if remote.use_netrc {
                    "~/.netrc"
                } else {
                    "anoniem"
                },
                remote.local.display()
            ),
            Self::TextCompare(left, right) => format!(
                "Tekst vergelijken: {} ↔ {}",
                left.display(),
                right.display()
            ),
            Self::TextMerge {
                left, base, right, ..
            } => format!(
                "Mergeconcept: {} + {}, basis {} (geen invoer wijzigen)",
                left.display(),
                right.display(),
                base.display()
            ),
            Self::Plugin(executable, selected, restricted) => format!(
                "VERTROUWDE PLUGIN UITVOEREN\n{}\nArgument: {}\n{}",
                executable.display(),
                selected.display(),
                if *restricted {
                    "macOS-sandbox: geselecteerde gegevens en systeemruntime lezen; algemene bestandsmetadata toegankelijk. Geen netwerk of directe bestandswijzigingen. Geen stille onbeperkte fallback."
                } else {
                    "ONBEPERKT: volledige gebruikersrechten, inclusief bestanden wijzigen en netwerk. Interne projectbescherming geldt niet."
                }
            ),
            _ => "Geselecteerde analysetaak uitvoeren".into(),
        }
    }
}

pub struct Output {
    pub text: String,
    pub paths: Vec<PathBuf>,
    pub follow_up: Option<Box<Work>>,
    pub editor: Option<crate::editor::Document>,
}
impl Output {
    fn text(text: String) -> Self {
        Self {
            text,
            paths: vec![],
            follow_up: None,
            editor: None,
        }
    }
}

pub fn run(work: Work, protected: &[PathBuf], c: &Control) -> io::Result<Output> {
    c.check()?;
    c.status(work.summary());
    let mut output = match work {
        Work::System(job) => Output::text(match crate::jobs::run(job, protected, c)? {
            crate::jobs::SysResult::Message(t) | crate::jobs::SysResult::Report(t) | crate::jobs::SysResult::Text(_, t) => t,
            crate::jobs::SysResult::Paths(_, paths) => paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"),
        }),
        Work::Transfer {
            sources,
            destination,
            moving,
            conflict,
        } => Output::text(ops::transfer(
            &sources,
            &destination,
            moving,
            conflict,
            protected,
            c,
        )?),
        Work::Trash(sources) => Output::text(ops::trash_items(&sources, protected, c)?),
        Work::ResumeTree(source, destination) => Output::text(crate::resume_tree::copy(
            &source,
            &destination,
            protected,
            c,
        )?),
        Work::ResumeTreeForget(destination) => {
            Output::text(crate::resume_tree::forget(&destination, protected, c)?)
        }
        Work::ResumeCopy(source, destination) => Output::text(crate::resume_copy::copy(
            &source,
            &destination,
            protected,
            c,
        )?),
        Work::ResumeForget(destination) => {
            Output::text(crate::resume_copy::forget(&destination, protected, c)?)
        }
        Work::Search {
            root,
            name,
            pattern,
            content,
            options,
        } => {
            let (text, paths) = crate::search::run(&root, &name, pattern, &content, &options, c)?;
            Output {
                text,
                paths,
                follow_up: None,
                editor: None,
            }
        }
        Work::Compare(source, destination, mode) => {
            let (text, plan) = crate::sync::compare(&source, &destination, mode, c)?;
            Output {
                text,
                paths: vec![],
                follow_up: Some(Box::new(Work::Sync(plan))),
                editor: None,
            }
        }
        Work::Sync(plan) => Output::text(crate::sync::synchronize(&plan, protected, c)?),
        Work::RenamePreview {
            sources,
            find,
            replace,
            prefix,
            number,
            regex,
        } => {
            let plan = ops::rename_plan(&sources, &find, &replace, &prefix, number, regex)?;
            let text = format!(
                "Hernoemplan ({} wijzigingen). Geen automatische rollback bij annulering/fout.\n{}",
                plan.pairs.len(),
                plan.pairs
                    .iter()
                    .map(|(a, b)| format!("{} → {}\n", a.display(), b.display()))
                    .collect::<String>()
            );
            Output {
                text,
                paths: vec![],
                follow_up: Some(Box::new(Work::Rename(plan))),
                editor: None,
            }
        }
        Work::Rename(plan) => Output::text(ops::apply_rename(&plan, protected, c)?),
        Work::Checksums { sources, expected } => {
            let expected = expected.trim().to_lowercase();
            if !expected.is_empty()
                && (sources.len() != 1
                    || expected.len() != 64
                    || !expected.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(error(
                    "Verifiëren: selecteer één bestand en geef 64 hextekens SHA-256 op",
                ));
            }
            let mut text = String::new();
            for source in sources {
                c.status(format!("SHA-256: {}", source.display()));
                let sum = ops::checksum(&source, c)?;
                if !expected.is_empty() && sum != expected {
                    return Err(error(format!(
                        "CHECKSUM VERSCHILT\nVerwacht: {expected}\nWerkelijk: {sum}"
                    )));
                }
                text.push_str(&format!("{sum}  {}\n", source.display()));
            }
            if !expected.is_empty() {
                text.push_str("SHA-256 geverifieerd: gelijk.\n");
            }
            Output::text(text)
        }
        Work::ChecksumList {
            root,
            sources,
            destination,
        } => Output::text(checksums::create(
            &sources,
            &root,
            &destination,
            checksums::Algorithm::Sha256,
            false,
            protected,
            c,
        )?),
        Work::VerifyChecksums(path) => Output::text(checksums::verify_any(&path, c)?),
        Work::TarList(path) => {
            Output::text(crate::tar_archive::process(&path, None, protected, c)?)
        }
        Work::RarExtract(source, destination) => {
            let browser = crate::archive::Browser::load(&source, c)?;
            Output::text(crate::rar_archive::extract_selected(
                &browser.source,
                &browser.root_paths(),
                &destination,
                protected,
                c,
                512 * 1024 * 1024,
            )?)
        }
        Work::ArchiveSelected(source, paths, destination)
            if crate::rar_archive::supported(&source.path) =>
        {
            Output::text(crate::rar_archive::extract_selected(
                &source,
                &paths,
                &destination,
                protected,
                c,
                512 * 1024 * 1024,
            )?)
        }
        Work::SevenExtract(source, destination) => Output::text(crate::seven_archive::extract(
            &source,
            &destination,
            protected,
            c,
        )?),
        Work::SevenCreate(sources, destination) => Output::text(crate::seven_archive::create(
            &sources,
            &destination,
            protected,
            c,
        )?),
        Work::TarCreate(sources, destination) => Output::text(crate::tar_archive::create(
            &sources,
            &destination,
            protected,
            c,
        )?),
        Work::TarExtract(source, destination) => Output::text(crate::tar_archive::process(
            &source,
            Some(&destination),
            protected,
            c,
        )?),
        Work::ZipList(path) => Output::text(tools::zip_list(&path, c)?),
        Work::ZipCreate(sources, path, password) => Output::text(tools::zip_create(
            &sources,
            &path,
            protected,
            c,
            password.as_ref(),
        )?),
        Work::ArchiveSelected(source, paths, destination)
            if crate::seven_archive::supported(&source.path) =>
        {
            Output::text(crate::seven_archive::extract_selected(
                &source,
                &paths,
                &destination,
                protected,
                c,
                512 * 1024 * 1024,
            )?)
        }
        Work::ArchiveSelected(source, paths, destination)
            if crate::tar_archive::supported(&source.path) =>
        {
            Output::text(crate::tar_archive::extract_selected(
                &source,
                &paths,
                &destination,
                protected,
                c,
                512 * 1024 * 1024,
            )?)
        }
        Work::ArchiveSelected(source, paths, destination) => {
            Output::text(tools::zip_extract_selected(
                &source.path,
                &destination,
                protected,
                c,
                Some((&paths, source.version)),
                source.password.as_ref(),
            )?)
        }
        Work::ArchiveMoveCopy(plan) => {
            let copied = plan.copy(protected, c)?;
            let mut output = Output::text(format!(
                "Kopie gecontroleerd; BRON NOG ONGEWIJZIGD. Afzonderlijke bevestiging nodig om de verplaatsing af te maken.\n{}",
                copied.summary()
            ));
            output.follow_up = Some(Box::new(Work::ArchiveMoveFinish(Box::new(copied))));
            output
        }
        Work::ArchiveMoveFinish(plan) => Output::text(plan.finish(protected, c)?),
        Work::ArchiveWriteback(request) => Output::text(request.save(protected, c)?),
        Work::ArchiveSave(source, edit, password) => Output::text(crate::archive_save::save(
            &source,
            &edit,
            password.as_ref(),
            protected,
            c,
        )?),
        Work::ArchiveEdit(source, edit, destination, password) => {
            Output::text(crate::archive_edit::create_edited(
                &source,
                &edit,
                &destination,
                password.as_ref(),
                protected,
                c,
            )?)
        }
        Work::ZipExtract(source, path, password) => {
            Output::text(if let Some(password) = password {
                tools::zip_extract_selected(&source, &path, protected, c, None, Some(&password))?
            } else {
                tools::zip_extract(&source, &path, protected, c)?
            })
        }
        Work::ArchiveImportPrepare(request) => {
            let plan = request.prepare(protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::ArchiveImport(Box::new(plan))));
            output
        }
        Work::ArchiveImport(plan) => Output::text(plan.create(protected, c)?),
        Work::ArchiveRelayPrepare(source, paths, destination) => {
            let plan =
                crate::remote_relay::prepare_archive(source, paths, *destination, protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteRelayUpload(plan)));
            output
        }
        Work::RemoteRelayPrepare(source, entries, destination) => {
            let plan = crate::remote_relay::prepare(source, entries, *destination, protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteRelayUpload(plan)));
            output
        }
        Work::RemoteRelayUpload(plan) => Output::text(plan.upload(protected, c)?),
        Work::RemoteUploadPlan(remote) => {
            let plan = crate::remote_upload::plan(remote, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteUpload(plan)));
            output
        }
        Work::RemoteUploadSelectionPlan(remote, sources) => {
            let plan = crate::remote_upload::plan_selection(remote, sources, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteUpload(plan)));
            output
        }
        Work::RemoteUpload(plan) => {
            Output::text(crate::remote_upload::upload(&plan, protected, c)?)
        }
        Work::RemoteTreePlan(remote) => {
            let plan = crate::remote_tree::plan(remote, protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteTree(plan)));
            output
        }
        Work::RemoteSelectionPlan(remote, entries) => {
            let plan = crate::remote_tree::plan_selection(remote, entries, protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteTree(plan)));
            output
        }
        Work::RemoteListPlan(remote, items) => {
            let plan = crate::remote_tree::plan_list(remote, items, protected, c)?;
            let mut output = Output::text(plan.summary());
            output.follow_up = Some(Box::new(Work::RemoteTree(plan)));
            output
        }
        Work::RemoteTree(plan) => Output::text(crate::remote_tree::download(&plan, protected, c)?),
        Work::Remote(remote) => Output::text(tools::remote(&remote, protected, c)?),
        Work::Plugin(executable, path, restricted) => {
            Output::text(tools::plugin(&executable, &path, restricted, c)?)
        }
        Work::TextCompare(a, b) => Output::text(tools::text_diff(&a, &b, c)?),
        Work::TextMerge {
            left,
            base,
            right,
            output,
        } => {
            let (text, conflicts) = tools::text_merge(&left, &base, &right, c)?;
            let mut result = Output::text(if conflicts { "Mergeconcept met conflictmarkeringen; invoerbestanden zijn niet gewijzigd." } else { "Mergeconcept zonder gevonden conflicten; controleer het resultaat. Invoerbestanden zijn niet gewijzigd." }.into());
            result.editor = Some(crate::editor::Document::from_text(output, text)?);
            result
        }
    };
    if output.text.len() > 1024 * 1024 {
        if output.follow_up.is_some() {
            return Err(error(
                "Wijzigingsplan groter dan 1 MiB; beperk de selectie zodat je alle wijzigingen kunt controleren",
            ));
        }
        let mut end = 1024 * 1024;
        while !output.text.is_char_boundary(end) {
            end -= 1;
        }
        output.text.truncate(end);
        output.text.push_str("\n[Uitvoer afgekapt op 1 MiB]");
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn wildcard_search_handles_unicode_backtracking_and_content() -> io::Result<()> {
        for (pattern, name, expected) in [
            ("", "", true),
            ("", "a", false),
            ("*", "", true),
            ("*?", "", false),
            ("*", "*abc", true),
            ("**a*b?d", "zaZZbcd", true),
            ("*ab", "aaaab", true),
            ("a?b", "ab", false),
            ("?", "é", true),
            ("?.txt", "é.txt", true),
            ("?.txt", "long.txt", false),
            ("[ab]", "a", false),
            ("[ab]", "[ab]", true),
            ("*.txt", "text.txt.bak", false),
        ] {
            assert_eq!(
                crate::search::name_matcher(pattern, crate::search::Pattern::Wildcard)?
                    .is_match(name),
                expected,
                "{pattern:?} vs {name:?}"
            );
        }
        let temp = tempfile::tempdir()?;
        let nested = temp.path().join("nested");
        fs::create_dir(&nested)?;
        for name in ["é.txt", "x.TXT", "long.txt"] {
            fs::write(nested.join(name), "needle")?;
        }
        let outside = tempfile::NamedTempFile::new()?;
        fs::write(outside.path(), "needle")?;
        std::os::unix::fs::symlink(outside.path(), nested.join("l.txt"))?;
        let output = run(
            Work::Search {
                root: temp.path().into(),
                name: "?.TXT".into(),
                pattern: crate::search::Pattern::Wildcard,
                options: Default::default(),
                content: "needle".into(),
            },
            &[],
            &Control::default(),
        )?;
        assert_eq!(output.paths.len(), 2);
        assert!(output.paths.contains(&nested.join("é.txt")));
        assert!(output.paths.contains(&nested.join("x.TXT")));
        assert!(
            run(
                Work::Search {
                    root: temp.path().into(),
                    name: "?".repeat(257),
                    pattern: crate::search::Pattern::Wildcard,
                    options: Default::default(),
                    content: String::new()
                },
                &[],
                &Control::default()
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn checksum_list_tasks_roundtrip_and_report_missing_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        let list = temp.path().join("SHA256SUMS");
        fs::write(&source, "checksum fixture")?;
        let c = Control::default();
        run(
            Work::ChecksumList {
                root: temp.path().into(),
                sources: vec![source.clone()],
                destination: list.clone(),
            },
            &[],
            &c,
        )?;
        assert!(
            run(Work::VerifyChecksums(list.clone()), &[], &c)?
                .text
                .starts_with("ALLE VERMELDE")
        );
        fs::remove_file(source)?;
        assert!(
            run(Work::VerifyChecksums(list), &[], &c)?
                .text
                .contains("1 ontbrekend")
        );
        Ok(())
    }

    #[test]
    fn aligned_diff_and_three_way_merge_preserve_all_inputs() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let left = temp.path().join("left");
        let base = temp.path().join("base");
        let right = temp.path().join("right");
        let output = temp.path().join("merged.txt");
        let original = "one\nmiddle\nthree\nfour\nfive\n";
        fs::write(&base, original)?;
        fs::write(&left, "ONE\nmiddle\nthree\nfour\nfive\n")?;
        fs::write(&right, "one\nmiddle\nthree\nfour\nFIVE\n")?;
        let task = || Work::TextMerge {
            left: left.clone(),
            base: base.clone(),
            right: right.clone(),
            output: output.clone(),
        };
        let result = run(task(), &[], &Control::default())?;
        let document = result.editor.unwrap();
        assert!(document.dirty());
        assert!(!output.exists());
        assert_eq!(document.text, "ONE\nmiddle\nthree\nfour\nFIVE\n");
        fs::write(&right, "RIGHT\nmiddle\nthree\nfour\nfive\n")?;
        let result = run(task(), &[], &Control::default())?;
        assert!(result.text.contains("met conflictmarkeringen"));
        assert!(result.editor.unwrap().text.contains("<<<<<<< Bron"));
        assert!(!output.exists());
        assert_eq!(fs::read_to_string(&base)?, original);
        assert_eq!(
            fs::read_to_string(&left)?,
            "ONE\nmiddle\nthree\nfour\nfive\n"
        );
        fs::write(&left, "a\nb\nc\n")?;
        fs::write(&right, "a\ninserted\nb\nc\n")?;
        let diff = run(Work::TextCompare(left, right), &[], &Control::default())?.text;
        assert!(diff.contains("+inserted"));
        assert!(!diff.contains("-b\n"));
        assert!(!diff.contains("+b\n"));
        Ok(())
    }

    #[test]
    fn text_comparison_detects_line_endings() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        fs::write(&a, "line")?;
        fs::write(&b, "line\n")?;
        let output = run(Work::TextCompare(a, b), &[], &Control::default())?;
        assert!(output.text.contains("@@"));
        assert!(output.text.contains("No newline"));
        Ok(())
    }

    #[test]
    fn search_crosses_chunks_and_checksum_verifies() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("a.txt");
        let text = format!("{}needle", "x".repeat(256 * 1024 - 3));
        fs::write(&path, text)?;
        let c = Control::default();
        let out = run(
            Work::Search {
                root: temp.path().into(),
                name: ".TXT".into(),
                pattern: crate::search::Pattern::Literal,
                options: Default::default(),
                content: "needle".into(),
            },
            &[],
            &c,
        )?;
        assert_eq!(out.paths, vec![path.clone()]);
        let sum = ops::checksum(&path, &c)?;
        assert!(
            run(
                Work::Checksums {
                    sources: vec![path.clone()],
                    expected: sum
                },
                &[],
                &c
            )?
            .text
            .contains("geverifieerd")
        );
        assert!(
            run(
                Work::Checksums {
                    sources: vec![path],
                    expected: "0".repeat(64)
                },
                &[],
                &c
            )
            .is_err()
        );
        Ok(())
    }
}
