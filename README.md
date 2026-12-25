# Vernier 0.45 — macOS-bestandsbeheerder in Rust

Vernier is een zelfstandige tweepaneels-bestandsbeheerder voor Apple Silicon, geïnspireerd op Total Commander. De kernfuncties zijn onafhankelijk geïmplementeerd; dit is **geen volledige Total Commander-port** en de volledige uitbreidingslijst is nog niet afgewerkt. Exacte mogelijkheden, testdekking en beperkingen staan in [FEATURES.md](FEATURES.md).

## Starten

Dubbelklik op `dist/Vernier.app`, of voer vanuit deze map uit:

```sh
open dist/Vernier.app
```

Lokaal/ad-hoc ondertekend, niet genotariseerd voor distributie; niets is in `/Applications` geïnstalleerd. macOS kan toegang tot beschermde gebruikersmappen vragen. De app omzeilt die beveiliging niet.

## Dagelijks gebruik

| Actie | Bediening |
|---|---|
| Wissel paneel | Tab / Shift+Tab |
| Cursor verplaatsen | ↑ / ↓ |
| Map openen of bestand bekijken | Enter / dubbelklik |
| Bovenliggende map | Backspace / Enter of dubbelklik op `..` bovenaan de lijst |
| Meerdere items kiezen | Cmd+klik; Shift+klik voor bereik |
| Alle zichtbare gewone bestanden/mappen kiezen | Cmd+A |
| Markeer huidig item | Spatie |
| Viewer | F3 |
| UTF-8-tekst bewerken | F4 |
| Nieuw UTF-8-document | Shift+F4 |
| Opslaan onder nieuwe naam | Opslaan als… in editor |
| Opslaan vanuit editor (met bevestiging) | Cmd+S |
| Kopiëren naar andere paneel | F5 |
| Verplaatsen naar andere paneel | F6 |
| Eén item hernoemen | Shift+F6 |
| Nieuwe map | F7 |
| Naar macOS-prullenmand | F8 |
| Beide panelen vernieuwen | Cmd+R |
| Sluit dialoog/viewer/rapport | Escape |
| Snel zoeken | letters typen; ↑/↓ volgende, Esc sluit |
| Groep (de)selecteren / omkeren / herstellen | + / − / * / / |
| Opdrachtenoverzicht (alle TC-opdrachten) | F9 |
| Zoekbaar hoofdmenu | F10 |
| Opdrachtregel | onderaan; Enter uitvoeren, ⇧Enter in Terminal |
| Kopiëren/knippen/plakken (Finder-klembord) | Cmd+C / Cmd+X / Cmd+V |
| Nieuwe tab / sluiten | Ctrl+T / Ctrl+W |
| Snelweergave | Ctrl+Q |
| Overige Total Commander-toetsen | Help → Sneltoetsen (cm_Keyboard) |

Op een Mac-toetsenbord kunnen F-toetsen **Fn** vereisen. Ctrl is de fysieke Control-toets (zoals in TC); eigen toetsen stel je in onder Configuratie → Sneltoetsen of via F9. Alle acties hebben zichtbare knoppen. Tijdens typen worden paneelsneltoetsen niet als bestandsopdrachten verwerkt.

**Selectie:** gemarkeerde zichtbare items hebben voorrang. Zonder markeringen geldt het huidige item. Gefilterde/verborgen items worden niet stilzwijgend meegenomen. Een mapactie verwerkt de geselecteerde map recursief.

**Filter en sortering:** snelfilter met Ctrl+S (letterlijk naamdeel, hoofdletterongevoelig). Sorteren door op een kolomkop te klikken (nogmaals = omgekeerd), mappen eerst; ongesorteerd via Ctrl+F7. Verborgen bestanden tonen met ⌘⇧. of via het menu; dit betreft puntbestanden, niet alle Finder-flags.

**Mapladen:** inventarisatie loopt op de achtergrond. Je kunt naar een andere map navigeren terwijl een scan wacht; oude resultaten en selecties worden niet gebruikt. Bestandsacties blijven geblokkeerd totdat de benodigde panelen succesvol geladen zijn. Maximaal twee scans per paneel: als beide OS-aanroepen blokkeren, wacht verdere navigatie op een vrij slot. Toegang tot beschermde mappen moet je zelf in macOS toestaan; Vernier omzeilt dat niet.

**Tabs:** gebruik `+` naast de tabs, klik op de tabnaam of sluit een tab met ⌘W, middelklik of rechtsklik → Tab sluiten. Maximaal 32 per paneel. Favorieten staan onder ☰ → Favorieten en achter de ster in elk paneel. Het pad bewerk je via het potloodicoon (of cm_EditPath).

**Updates:** Vernier vraagt hooguit één keer per dag bij GitHub (`api.github.com`) het nieuwste versienummer op en toont een balk als er een nieuwere versie is. Er wordt niets automatisch gedownload of geïnstalleerd; zonder internet blijft het stil. Uitzetten of direct controleren: Configuratie → Bediening → Updates, of `cm_CheckForUpdates`.

## Kopiëren, verplaatsen en prullenmand

- Iedere muterende opdracht vraagt bevestiging.
- Kopieerconflicten: stoppen, overslaan, bestanden vervangen of **Beide behouden**. De laatste keuze geeft het volledige geselecteerde item zo nodig een vrije naam (`naam (2).ext`) en voegt geen bestaande mappen samen. Andere kopieerkeuzes voegen doelmappen samen zonder extra bestanden te verwijderen.
- Bestanden worden eerst in een tijdelijke sibling geschreven en pas na succesvolle kopie gepubliceerd. Bronidentiteit/lengte/timestamps worden gecontroleerd; gedetecteerde bronwijzigingen blokkeren publicatie. Native macOS-metadata wordt met `copyfile` overgenomen. Beide behouden publiceert ook een volledige gekopieerde map vanuit staging, zonder een bestaande naam te overschrijven.
- Verplaatsen overschrijft nooit bestaande doelen; kies stoppen, overslaan of Beide behouden. Binnen een volume wordt native exclusief hernoemd. Tussen volumes wordt gekopieerd en op relatieve paden/SHA-256 geverifieerd; daarna gaat de bron naar de prullenmand.
- Bij een kopieer-/verificatiefout blijft de bron behouden. De bestemming kan al gedeeltelijk gevuld zijn.
- De native prullenmand gebruikt NSFileManager, niet permanent verwijderen. 'Zet terug' is niet op alle macOS-versies beschikbaar; je kunt items met Finder uit de prullenmand slepen.
- Voortgang toont huidige taak, verwerkte bytes en items. **Annuleren is geen undo:** reeds voltooide items blijven behouden. Een hele selectie is niet één transactie.
- Symlinks en speciale bestanden worden niet gekopieerd/verplaatst of gesynchroniseerd. Zoekopdrachten volgen symlinks niet.
- De projectmappen `../target`, `../original` en `../extracted` zijn bij de oorspronkelijke bouwlocatie beschermd tegen schrijfacties en het verplaatsen/verwijderen van bovenliggende mappen. Verplaats je het analyseproject, bouw de app opnieuw. Dit is geen OS-sandbox.

## Lokaal archief opslaan op de bronlocatie

Open een lokaal ZIP/TAR/TAR.GZ/TGZ/7z-archief en kies **Archief bewerken / omzetten / opslaan**. Naast de bestaande nieuwe-kopieacties zijn er afzonderlijke knoppen voor **hernoemen**, **selectie weglaten**, **hercoderen/sleutel wijzigen** en **lokale selectie importeren en opslaan op bronlocatie**. Elke actie vraagt expliciet bevestiging. De naam voor een nieuwe kopie wordt hierbij genegeerd: het bestaande bronpad en formaat blijven gelijk.

- Eerst wordt een nieuwe kandidaat gemaakt met de bestaande archiefvalidator/bouwer. Alle nieuwe leden worden daarna opnieuw gelezen, inclusief ZIP-CRC/authenticatie. Bron én kandidaat moeten binnen de browserlimiet van **32 MiB** vallen. Geen RAR-uitvoer of losstaande tijdelijke snapshots. Volledige geneste ketens gebruiken de uitbreiding hieronder.
- Pas na bronversie-/SHA-256-controles, kandidaatcontrole, synchronisatie en een laatste annuleringscontrole worden beide bestanden met macOS **RENAME_SWAP** atomisch omgewisseld. Er is geen fallback die het origineel overschrijft of eerst verwijdert. Dit is atomische naamwisseling, **geen globale filesystemtransactie of onvoorwaardelijke race-/stroomuitvalgarantie**.
- De oude inode blijft onder de oorspronkelijke bestandsnaam in een aparte **vernier-archiefherstel-…**-map naast de bron. Deze map wordt vóór de syscall blijvend gemaakt, zodat een fout/procesexit haar niet via tijdelijke-mapcleanup verwijdert. Bij een mislukte omwisseling bevat zij de **nieuwe kandidaat**, niet noodzakelijk een oude versie.
- **HERSTEL.txt** vermeldt bronpad en SHA-256 van oud en nieuw. Controleer die hashes vóór herstel. Bewaar eerst de huidige versie onder een andere naam en kopieer/verplaats vervolgens de gewenste versie terug. Er is geen automatische herstelknop, periodieke backupopruiming of secure erase; herstelmappen kunnen via de normale bevestigde prullenmandactie worden opgeruimd.
- **De herstelkopie houdt de oude versleuteling en kan plaintext zijn**, ook wanneer de nieuwe versie versleuteld wordt. Wachtwoorden staan niet in herstelinfo/status. Nieuwe versleutelde ZIP-uitvoer vereist minimaal 12 tekens; bestaande bescherming tegen stille ontsleuteling blijft gelden.
- Het bronbestand wordt no-follow voor lezen én schrijven geopend, zodat schrijf-ACLs niet via een schrijfbare bovenliggende map worden omzeild. Hardlinks worden geweigerd. Een exclusieve advisory lock beschermt samenwerkende schrijvers; andere programma's kunnen deze afspraak negeren. Een backup is niet immuun voor latere externe wijzigingen.
- Buitenste macOS-bestandsmetadata wordt via de bestaande metadatahelper overgenomen; wijzigingstijd wordt bijgewerkt. Modi en resource forks zijn getest. Dit betekent **niet** dat oorspronkelijke metadata/compressie van leden binnen het archief behouden blijft.
- Private plaintext-staging kan tot circa **8 GiB + 128 MiB** vragen, naast archiefkopieën en buitenste bestandsmetadata/resource forks. POSIX-roots 0700, herstelinfo 0600; inherited ACLs blijven een afzonderlijke beperking. Normale tijdelijke cleanup is geen secure erase of crashgarantie. Native metadata-/filesystemcalls zijn niet geforceerd annuleerbaar.
- **Sluit en heropen de archiefbrowser na opslaan.** De oude browser houdt bewust zijn oude bronversie en weigert vervolgacties tegen het gewijzigde bestand. Hernoemen/weglaten/hercoderen kan ook met twee geopende browsers; lokale import vereist een zichtbaar lokaal paneel. F5-browserrelays blijven nieuwe kopieën maken en schrijven niet stilzwijgend op de bronlocatie.
- Getest: alle vijf schrijfbare formaten, hernoemen en lokale import via Work, behoud van oude bytes/inode, buitenste rechten/resource fork, AES-sleutelwisseling, downgrade-/nested-weigering, oude/beschermde/hardgelinkte/read-only bronnen, annulering vlak vóór omwisseling, bronwijziging tijdens bouwen, resultaat boven 32 MiB, geïnjecteerde schrijffout en echte geweigerde rename met behoud van kandidaat én origineel. GUI-bevestiging vanaf beide kanten, twee browsers, verborgen lokale importweigering en sleutelverwijdering uit het invoerveld zijn getest. Dit is geen bewijs voor alle volumes, cloudproviders of stroomuitvalscenario's.

## Geneste archieven terugschrijven

De knoppen **opslaan op bronlocatie** werken ook binnen een volledige geneste ZIP/TAR/TAR.GZ/TGZ/7z-keten naar een lokaal buitenarchief. De bevestiging vermeldt expliciet **GENEST ARCHIEF TERUGSCHRIJVEN**, het gekozen binnenarchief, het aantal ouders en het buitenste bronpad. Hernoemen, selectie weglaten, hercoderen/sleutel wijzigen en lokale import gebruiken dezelfde bewerkingslogica.

- Van binnen naar buiten wordt ieder niveau als private kandidaat herbouwd. Het echte relatieve lidpad wordt bijgehouden, niet teruggehaald door een zichtbare padtekst te splitsen. Bestandsnamen met bijvoorbeeld uitroeptekens en geneste mappen blijven daardoor ondubbelzinnig.
- Iedere kandidaat wordt volledig gelezen/gevalideerd en met bestandsversie plus SHA-256 vastgelegd. Alle bewaarde kandidaten worden vlak vóór de buitenste omwisseling opnieuw gecontroleerd. De oorspronkelijke buitenste bron wordt uitsluitend door de hierboven beschreven bevestigde opslaarroute gewijzigd; de herstelkopie bevat het hele oude buitenarchief.
- **Maximaal vier binnenste niveaus; ieder bronarchief en iedere kandidaat maximaal 32 MiB.** Circa 8 GiB + 256 MiB private plaintext-staging, plus archiefkopieën en buitenste bestandsmetadata. Tussenresultaten en bestaande geneste snapshots blijven tijdens de taak in leven, ook als de browser wordt gesloten. Normale cleanup, geen secure erase/crashgarantie.
- Alle niveaus moeten schrijfbaar ondersteund zijn. RAR in de keten, een ontbrekende ouder of een losstaande tijdelijke bron wordt geweigerd. Geen remote parent-writeback of automatische F5-overschrijving; F6 naar een lokale map gebruikt de afzonderlijke tweestappenroute hieronder: F5-relays blijven nieuwe kopieën maken.
- De actuele uitvoersleutel kan het gekozen binnenste ZIP-archief opnieuw versleutelen. Iedere ouder gebruikt zijn **bestaande ingestelde bronsleutel**, minimaal 12 tekens wanneer een sleutel wordt gebruikt. Ontbrekende/korte oudersleutels worden geweigerd; oudersleutels worden hier niet gewijzigd. ZIP-herbouw normaliseert naar AES wanneer versleuteling wordt gebruikt.
- Een plaintext-TAR/7z binnen een versleutelde ouder kan tijdelijk plaintext worden herbouwd **uitsluitend binnen deze private terugschrijfroute**: de ouderversleuteling wordt opnieuw aangebracht vóór publieke opslag. Een losse plaintext-kopie van versleutelde herkomst blijft geweigerd. Werkelijk versleutelde binnenarchieven vereisen nog steeds hun eigen lees-/uitvoersleutel.
- **Sluit de HELE archiefketen en open opnieuw.** Bestaande binnensnapshots tonen nog de oude inhoud; een tweede terugschrijfverzoek uit die oude keten wordt op de gewijzigde buitenbron geweigerd. Geen automatische browserverversing of herstelknop.
- Getest: vijf gemengde formaatparen, relatieve lidpaden met uitroeptekens, vier niveaus, leeg binnenarchief en daaropvolgende lokale import, AES-ZIP → plaintext-TAR → AES-ZIP met binnenste sleutelwisseling, behoud van gehele oude buitenbytes en lokale importbronnen, snapshotlevensduur, GUI-bevestiging vanaf beide kanten met twee browsers, geen stille plaintext-export, beschermde/gewijzigde bron, korte oudersleutel, ongeldige/ontbrekende keten, gewijzigde kandidaat vlak vóór publicatie en late annulering. De bestaande tests voor buitenste opslaar-/schrijf-/renamefouten blijven van toepassing; dit bewijst geen universele filesystem- of externe compatibiliteit.

## F6: archiefselectie verplaatsen naar een lokale map

Activeer een schrijfbare archiefbrowser, vink de gewenste bestanden/mappen aan en druk **F6**. Het andere paneel moet een geladen, zichtbare lokale map zijn. De doelnaam komt uit hetzelfde veld als bij F5 (standaard `uitgepakt`).

1. **Eerste bevestiging: alleen kopiëren.** De selectie wordt privé uitgepakt en gehasht, vervolgens als gehele **nieuwe** map exclusief gepubliceerd. De gepubliceerde paden/types/inhoud worden vergeleken met de private momentopname. De bron wordt niet gewijzigd.
2. Het rapport bevat **Dit plan toepassen…**. Dat opent een **tweede bevestiging** om de oorspronkelijke archiefvermeldingen weg te laten. Zonder die bevestiging blijft het een kopie.
3. De gehele gepubliceerde doelboom wordt vóór herbouw én vlak vóór bronwijziging opnieuw gecontroleerd op paden, types, bestandsversies en SHA-256. Ontbrekende, toegevoegde, vervangen of gewijzigde items blokkeren bronopruiming. Pas daarna gebruikt de taak de bestaande archiefopslaar-/geneste terugschrijfroute.
4. De **hele oude buitenste archiefversie blijft als herstelkopie behouden**. Niet-geselecteerde leden blijven in het nieuwe archief aanwezig. Dit is dus geen permanente verwijdering of secure erase; herstelkopieën worden niet automatisch opgeruimd.

Grenzen en gedrag:

- ZIP/TAR/TAR.GZ/TGZ/7z, ook via maximaal vier schrijfbare geneste niveaus; geen RAR. Bron/resultaat per archief maximaal 32 MiB. Selectie maximaal 10.000 items, 512 MiB per bestand en 4 GiB inhoud; de manifestgrens van 10.002 nodes inclusief wortel/impliciete mappen kan een selectie eerder weigeren.
- Lokale uitvoer is **plaintext** met genormaliseerde extractiemetadata, geen behoud van archiefversleuteling of volledige oorspronkelijke lidmetadata. Tijdelijke ruimte: de bestaande extractie-/herbouwgrenzen gelden, plus maximaal 4 GiB blijvende lokale kopie. Geen claim van een atomaire transactie over bron én doel.
- Voor versleutelde herbouw zijn ingestelde sleutels van minimaal 12 tekens nodig. Een selectie die geen gewoon bestand in het daadwerkelijk versleutelde binnenarchief achterlaat, wordt geweigerd: een leeg/directory-only encrypted resultaat wordt niet stilzwijgend plaintext gemaakt.
- Een doel binnen een door deze taak behouden tijdelijke archiefsnapshot wordt geweigerd, zodat snapshotcleanup de gepubliceerde kopie niet automatisch kan verwijderen. Symbolische links en afwijkende doelbomen worden geweigerd.
- Bij een fout of annulering **na publicatie blijft de lokale kopie staan** en wordt geen bronopruiming gestart. Het rapport zegt dat expliciet. Ook een laat ontvangen voltooiingsrapport wordt niet weggegooid na annulering: publicatie is geen teruggedraaide leesactie.
- Geen overschrijven/samenvoegen, automatische tweede stap, persistente plannen, netwerkresume of browser-wachtrij. Sluiten van het rapport zonder toepassen laat de bron intact. Andere F6-browserrichtingen blijven geweigerd.
- Na voltooiing: **sluit en heropen de hele archiefketen**. Een oud opruimplan wordt niet blind herhaald; de gewijzigde bronversie blokkeert een tweede uitvoering.
- Getest: vijf schrijfbare formaten, twee afzonderlijke stappen via Work, oude bytes in herstelkopie, behoud van niet-geselecteerde leden/lege mappen/Unicode, gewijzigde/ontbrekende/toegevoegde/gelinkte doelitems, verouderde bron, fout/annulering na publicatie, doelwijziging bij de laatste controle, laat annuleren in de GUI-resultaatroute, AES en geneste terugschrijving, tijdelijke-doelweigering, sleutels/protectie en F6-toetsevents vanaf beide kanten. Bestaande schrijf-/omwisselfouttests blijven via dezelfde backend van toepassing.

## Hervatbare lokale gegevenskopie

Via **Gereedschappen → Hervatten** kun je één geselecteerd lokaal bestand naar een **nieuw bestand in het andere lokale paneel** kopiëren. Een lege doelnaam gebruikt de bronnaam. Bevestig de taak; na een onderbreking kies je dezelfde bron, doelmap en doelnaam en bevestig je opnieuw.

- **Maximaal 4 GiB, één gewoon bestand.** Dit is de modus **Bestand**; voor één volledige map bestaat nu de hieronder beschreven mapmodus. Geen batch-/netwerkresume, verplaatsen of vervanging van bestaande doelen. Gewone F5/F6 en de bestaande wachtrij veranderen niet in hervatbare taken.
- Voor de eerste kopie wordt de bron volledig op SHA-256 gelezen. Bronpad, bestandidentiteit/versie, grootte, hash, bestemming en identiteit van het gedeeltelijke bestand worden vastgelegd. Alleen absolute UTF-8-paden tot 4096 bytes; status-JSON maximaal 16 KiB.
- Voortgang staat naast het doel in `.vernier-resume-<SHA256-van-doelpad>/`: POSIX-maprechten **0700**, bestanden **0600**, controles op eigenaar/type/hardlinks en no-follow/nonblocking opens. De status bevat geen netwerkcredentials; de inhoud is **niet door Vernier versleuteld**. Inherited ACLs en systeembeheer vallen niet onder een garantie van absolute geheimhouding.
- Hervatten controleert eerst bronidentiteit/versie en de identiteit van het gedeeltelijke bestand. **Alle bewaarde bytes worden opnieuw gelezen en byte-voor-byte met de bron vergeleken.** Alleen het ontbrekende achterste deel wordt geschreven. Dit bespaart schrijfarbeid, niet alle lees-/hasharbeid.
- De tijdens kopiëren gelezen broninhoud moet overeenkomen met de oorspronkelijk vastgelegde SHA-256. Na synchronisatie wordt ook de volledige gedeeltelijke kopie opnieuw gehasht; bron- en doelversies worden vóór exclusieve publicatie gecontroleerd. Beschadigde/vervangen voortgang, gewijzigde bron en bestaande doelen worden geweigerd, niet automatisch gerepareerd of overschreven.
- Annulering, een schrijffout of procesexit laat de gedeeltelijke kopie staan. De werkelijke bestandlengte is het hervatpunt; er wordt geen onbevestigde staart afgeknipt. Synchronisatie vindt plaats na circa iedere 8 MiB en vóór publicatie. Een onvolledige initiële status of ontbrekend gedeeltelijk bestand wordt conservatief geweigerd.
- Een exclusieve `flock` voorkomt gelijktijdige uitvoering/opruiming door samenwerkende processen. Het slotbestand blijft ook na voltooiing bestaan; zo wordt het slot niet tijdens cleanup vervangen. Externe programma's kunnen deze afspraak negeren. Geen globale filesystemtransactie, automatische herstart, exactly-once- of stroomuitvalgarantie. Na een onzekere publicatie: controleer het doel; een bestaand doel wordt nooit blind opnieuw geschreven.
- **Gegevenskopie, geen metadata-backup:** het nieuwe bestand houdt 0600-rechten; oorspronkelijke modi, tijden, resource forks, ACLs en xattrs worden niet overgenomen. Gebruik de gewone kopieerfunctie wanneer metadataherstel nodig is.
- Na succes blijft alleen de kleine statusmap met slot/status achter. Kies dezelfde doelnaam en **Alleen opgeslagen voortgang naar prullenmand** om haar afzonderlijk bevestigd op te ruimen. Een expliciete doelnaam maakt opruimen zonder geselecteerde bron mogelijk. Alleen de hervatmap gaat naar Trash; bron en uiteindelijke bestemming blijven staan. Actieve opslag, vreemde inhoud of onveilige rechten/types worden geweigerd. Geen secure erase; handmatig gewijzigde opslag kan inspectie via de lokale panelen vereisen.
- Getest: een subprocess met eigen schrijflimiet stopt na 1 MiB en beëindigt zonder Rust-destructors; een nieuwe poging hervat vanaf die offset en levert identieke bytes. Ook lege bestanden, bronbehoud/no-clobber, gewijzigde bron, beschadigde/vervangen/gelinkte voortgang, ongeldige status/hash, slot, vooraf geannuleerde taak, beschermde doelen en sparse groottebegrenzing zijn getest. Een apart optioneel Trash-fixture controleert opruimen vóór en na publicatie. De gereedschapspagina en beide bevestigingsroutes zijn getest; dit is geen externe netwerkcompatibiliteitstest.

## Hervatbare volledige lokale map

Kies **Gereedschappen → Hervatten → Volledige map**, selecteer één lokale bronmap en bevestig een nieuwe doelnaam in het andere lokale paneel. Gebruik bij hervatten/opruimen hetzelfde type, dezelfde bron en dezelfde bestemming. De oude bestandsmodus blijft beschikbaar.

- Maximaal **10.000 knopen inclusief de wortel, 64 niveaus, 8 MiB relatieve naambytes, 4096 bytes per pad en 4 GiB bestandsinhoud gezamenlijk**. Het bewaarde manifest is maximaal 4 MiB JSON; ook een selectie binnen de andere grenzen kan hierdoor geweigerd worden. De bestaande walker heeft vóór de strengere selectiecontrole een grens van 100.000 items.
- Eerst een volledige inventaris van relatieve paden, types, bronversies en SHA-256 per bestand. Die inventaris wordt bewaard en moet bij elke poging nog overeenkomen met de bron. Geen automatische herplanning als bestanden, namen, mappen of versies gewijzigd zijn. Links en speciale bestanden worden geweigerd; het doel mag niet binnen de bron liggen.
- Voortgang staat in een afzonderlijke `.vernier-resume-tree-<doelhash>`-map. De toekomstige doelboom en genummerde bestandsjobs staan **apart**, zodat interne statusnamen niet met bronnamen botsen. Iedere bestandsjob hergebruikt de bestaande bestandsresume. Een reeds voltooid bestand wordt opnieuw gecontroleerd, niet opnieuw geschreven; een gedeeltelijk bestand wordt vanaf zijn gecontroleerde byte-offset aangevuld.
- De uiteindelijke doelmap blijft afwezig tijdens het werk. Voor publicatie worden de volledige doelboom en alle doelhashes gecontroleerd, de bron opnieuw geïnventariseerd en doelversies/boomvorm opnieuw vergeleken. Daarna wordt de hele map zonder overschrijven gepubliceerd. Geen samenvoegen, bronverwijdering, globale momentopname of garantie tegen alle filesystemraces.
- Annulering, procesexit of een schrijffout behoudt voortgang. De volledige bron en bewaarde data worden bij hervatten herlezen; dit bespaart schrijfarbeid maar kan veel lees-/hashwerk vragen. Geen automatisch starten, herstel van de oude F5/F6-wachtrij of netwerkresume.
- **Data-only:** mappen 0700, bestanden 0600; geen oorspronkelijke modi, tijden, resource forks, ACLs of xattrs. Dezelfde plaintext-, inherited-ACL- en stroomuitvalbeperkingen gelden als bij bestandsresume. Normaal maximaal 4 GiB bewaarde data plus manifest, per-bestandsstatus en filesystemmetadata. Tot circa 160 MiB status-JSON is theoretisch mogelijk; aantallen directories/metadata kosten daarnaast ruimte.
- Na succes blijven manifest, slot en bestandsreceipts staan. **Alleen opgeslagen voortgang naar prullenmand** ruimt de complete mapvoortgang afzonderlijk bevestigd op en raakt de bron of gepubliceerde doelmap niet. Ook afgebroken initialisatie zonder data kan zo worden opgeruimd. Een onleesbaar/ongeldig manifest mét data, vreemde inhoud, dubbele opgeslagen inhoud of onveilige types/rechten vereist handmatige inspectie. Slots gelden voor samenwerkende processen; handmatige wijzigingen aan interne jobs vallen daar niet onder.
- Getest: eigen subprocess dat na één voltooid bestand en een gedeeltelijke schrijffout abrupt eindigt, hervatten met behoud van beide inodes, byte-identieke uitvoer, lege mappen/bestanden/bomen, Unicode, bestaande doelen, bronwijziging/toevoeging, corrupte/gelinkte/vreemde/dubbele voortgang, manifestpaden/-aantal, slot, vooraf annuleren, beschermde doelen, doel-in-bron en sparse groottebegrenzing. De gereedschapspagina en beide bevestigingsroutes zijn getest; een optioneel native Trash-fixture controleert cleanup vóór/na publicatie en na afgebroken initialisatie.

## Wachtrij en taakgeschiedenis

Tijdens gewone lokale kopieer-/verplaatsopdrachten kun je door de panelen bladeren en nieuwe lokale F5/F6-opdrachten bevestigen. Maximaal 32 opdrachten wachten op één uitvoerende worker. Een fout of annulering pauzeert de volgende taken; hervatten, pauzeren en nog niet gestarte taken verwijderen kan via **Taken** (lijsticoon rechtsboven).

De bevestigde paden en conflictkeuze worden later uitgevoerd op de dan aanwezige bestanden: dit is geen snapshot van het moment van inplannen. De geschiedenis bewaart de laatste 50 taken van deze sessie met maximaal 100 recente deelstappen per taak; lange meldingen worden afgekapt. Een staging-deelstap is nog geen definitieve publicatie. Geen volledige auditlog of rollback. Lopende taken blokkeren afsluiten; een afsluitverzoek pauzeert volgende taken.

### Blijvende lokale wachtrij (opt-in)

Schakel in **Taken → Wachtrij op schijf bewaren** in wanneer geen taak loopt. Alleen lokale kopieer-/verplaatstaken worden opgeslagen, met bronpaden, doel en conflictkeuze, in het bestaande private `settings.json`. Geen bestandsinhoud, netwerk-/ZIP-wachtwoorden of taakgeschiedenis. Zonder deze optie blijft de wachtrij sessiegebonden en blokkeert een niet-lege wachtrij afsluiten.

- Bij inplannen, verwijderen en taakovergangen wordt atomisch opgeslagen. Vóór de worker start staat de overdracht als lopend geregistreerd; na ontvangst van de uitkomst wordt die markering verwijderd. Opslagfouten pauzeren de wachtrij; bij een mislukte startregistratie begint geen overdracht en blijft de opdracht in het geheugen. Verwijderen/annuleren wordt bij een opslagfout teruggedraaid in de wachtrij.
- Wachtende taken keren **geblokkeerd** terug. Bekijk per taak de bronnen, het doel en de conflictkeuze, vink de controleverklaring aan en kies **Gecontroleerde wachtrij hervatten**. Dit autoriseert werken op de **huidige** inhoud, niet op een oude snapshot. Ook een opgeslagen vervang-/verplaatskeuze wordt pas na die controle uitgevoerd; actuele beschermde-padencontroles blijven gelden.
- Een als lopend teruggevonden overdracht wordt **niet opnieuw ingepland**: ze kan niets, een gedeelte of alles voltooid hebben. Controleer bron en doel en handel de melding expliciet af. Ook daarna vereist de resterende wachtrij controle. Dit voorkomt blind herhalen, maar biedt geen herstel van een gedeeltelijke overdracht, exactly-once-garantie of byte-hervatting.
- Met opslag ingeschakeld mag Vernier afsluiten met wachtende taken, mits de laatste opslag slaagt en er geen lopende taak of onverwerkt editorconcept is. Bij een fout blijft de app open. **Opslag opnieuw proberen** probeert opnieuw; controleer een foutmelding voordat je de optie uitschakelt.
- Eén samenwerkende Vernier-sessie bezit het instellingenslot. Een tweede instantie kan browsen maar laadt/bewaart de instellingen en wachtrij niet. Het OS geeft het slot vrij bij procesuitval. Geen bescherming tegen oudere versies of externe programma's die het slot negeren; gebruik één versie/sessie voor deze wachtrij.
- Maximaal 32 wachtende taken plus één lopend record; alle instellingen samen maximaal 1 MiB. Opgeslagen paden moeten absoluut, UTF-8, maximaal 4096 bytes en zonder `..`/controletekens zijn. Voor niet-opslagbare selecties: splits de selectie of werk expliciet zonder wachtrijopslag. Bestandsnamen staan onversleuteld op schijf; geen secure erase. Ongeldige/niet-reguliere bestaande instellingen worden bij opslag geweigerd in plaats van overschreven. Kleine instellingenwrites gebeuren synchroon; geen garantie bij geblokkeerde opslag, stroomuitval of een onbetrouwbaar filesystem.
- Getest: volgorde en start-/eindregistratie, onzekere uitkomst na voltooide worker zonder bevestiging, herstart zonder automatische uitvoering, procesexit zonder destructors, afsluiten zonder een volgende taak te starten, geweigerde opslag zonder overdracht/verlies van wachtrij, invalid-inputbehoud en exclusief/vrijgegeven instellingenslot.

## Gereedschappen

Open **Gereedschappen…**. De bron is het actieve paneel, het andere paneel is de bestemming. Selecteer eerst de gewenste bestanden voor een bestandsgerichte actie.

- **Zoeken:** naamdeel, `*`/`?` op de volledige naam, of regex; minimum/maximum bestandsgrootte in bytes en wijzigingsdatums (`YYYY-MM-DD`, UTC, beide opgegeven dagen inclusief). Naamdeel/wildcards zijn hoofdletterongevoelig; regex is standaard hoofdlettergevoelig, met `(?i)` voor hoofdletterongevoeligheid. Inhoud kan letterlijk of als regex worden gezocht. Regexinhoud wordt over het hele bestand gematcht, ook over buffergrenzen; bestanden groter dan 16 MiB worden expliciet als **niet onderzocht** gerapporteerd. Maximaal 256 codepoints in de zoeknaam / 4096 bytes inhoudspatroon. De regex-engine is begrensd; geen backreferences/lookaround. Resultaten zijn aanklikbaar; het gewone paneelfilter blijft letterlijk.
- **Vergelijken/sync:** selecteerbare SHA-256-plannen: bijwerken in één richting, spiegelen met extra doelitems naar de prullenmand, of beide richtingen aanvullen. Afwijkende bestanden in tweerichtingsmodus vereisen een expliciete richting. Typeconflicten blokkeren de betrokken subboom; er wordt niet automatisch gekozen op tijdstempels. Een gewijzigd manifest maakt het plan ongeldig. Geen permanente verwijdering, synchronisatiehistorie of rollback.
- **Tekst-diff/merge:** echte uitgelijnde unified diff via macOS `diff`; driewegmerge via `diff3`, met expliciet gekozen gemeenschappelijke basisversie. Gewone UTF-8-bestanden, maximaal 1 MiB per invoer. Er worden tijdelijke momentopnames vergeleken. Merge opent een nieuw, onopgeslagen editorconcept; conflicten krijgen zichtbare markeringen. Geen invoerbestand wordt gewijzigd; beoordeel het resultaat en gebruik zo nodig Opslaan als.
- **Batch-hernoemen:** letterlijk of regex vervangen, prefix en/of nummering. Capturegroepen via `$1` / `${naam}`, letterlijk dollarteken via `$$`. Eerst een volledig gevalideerd plan, daarna bevestigen. Geen cyclische swaps of automatische rollback.
- **ZIP:** bekijken, maken of veilig uitpakken naar een nieuwe map. Geen bestaande uitpakbestemming; links, padtraversal en speciale bestanden worden geweigerd. Limieten: 100.000 items, 512 MiB per item, 4 GiB totaal uitgepakt.
- **SHA-256:** berekenen/verifiëren, checksumlijsten maken voor bestanden en mappen, en bestaande lijsten controleren.
- **Netwerk:** SFTP, FTPS of FTP; lijst, upload en download. Zie de veiligheidsvoorwaarden hieronder.
- **Plugins:** native executable/script uitvoeren op één geselecteerd pad. Een veilige metadata-voorbeeldplugin is meegeleverd.

## SHA-256-checksumlijsten

1. Selecteer bestanden en/of mappen in het actieve paneel.
2. Open **Gereedschappen → SHA-256 → Checksumlijst maken**.
3. Kies een nieuwe lijstnaam (standaard `SHA256SUMS`) in de **actieve map** en bevestig. Mappen worden recursief verwerkt.
4. Selecteer later de lijst en kies **Geselecteerde checksumlijst controleren**.

De lijst gebruikt het gewone, niet-geëscapete `sha256sum`-formaat: 64 hextekens, een spatie, een spatie of `*`, daarna het relatieve pad. Import/export is getest met macOS `/usr/bin/shasum -a 256`, inclusief binaire bestanden en UTF-8-namen met spaties.

- Nieuwe lijsten worden atomisch gepubliceerd, nooit over een bestaande naam heen.
- De basismap is de map waarin de lijst staat. Verplaats de lijst alleen samen met de bijbehorende relatieve bestandenstructuur.
- Het rapport telt gelijke, afwijkende, ontbrekende en geweigerde/onleesbare bestanden afzonderlijk. **Niet-vermelde bestanden worden niet gecontroleerd**; een geslaagde controle bewijst geen volledigheid of authenticiteit van de lijst.
- Ingevoerde paden worden relatief aan een geopend mapdescriptor benaderd; symlinks in elk padonderdeel worden geweigerd. Ook absolute paden, `..`, lege padonderdelen, backslashes, dubbele punten en controletekens worden geweigerd.
- Maximaal 4 MiB lijsttekst / 100.000 vermeldingen. Lege lijsten, dubbel voorkomende namen (hoofdletterongevoelig) en ongeldige regels worden geweigerd.
- Geen GNU-escaped namen, MD5 of SFV. Dit is een checksumcontrole, geen ondertekend manifest of globale snapshot van een gelijktijdig veranderende map.
- Checksums detecteren gelezen lengte- en timestampwijzigingen tijdens het hashen. Bij zo'n gedetecteerde wijziging wordt het bestand niet als geldig afgevinkt.

## Viewers

F3/Enter/dubbelklik op een gewoon bestand voert het **niet** uit:
- UTF-8 en UTF-16 met BOM: maximaal 256 KiB tekst.
- Binaire inhoud: hexweergave van maximaal 16 KiB.
- PNG/JPEG/GIF/WebP/BMP: afbeelding, eerste frame; invoer maximaal 32 MiB, decode maximaal 8192×8192 en 128 MiB.
- F3 is alleen-lezen. Geen PDF-renderer of uitvoer van Windows-bestanden.

## Tekstbewerking (F4)

F4 opent één bestaand gewoon UTF-8-bestand van maximaal 1 MiB. De editor weigert binaire controletekens, symlinks, hardlinks en beschermde analysebestanden. UTF-16 is voorlopig alleen in de viewer beschikbaar.

- **Opslaan… / Cmd+S** vraagt bevestiging. Eerst wordt een tijdelijke sibling geschreven, daarna wordt het bestand atomisch vervangen. Permissies, ACLs en xattrs blijven behouden; de wijzigingstijd wordt bijgewerkt.
- Inhoud en bestand-identiteit/timestamps worden opnieuw gecontroleerd vlak voor opslaan. Gedetecteerde externe wijzigingen blokkeren de opslag; jouw tekst blijft in de editor zodat je die kunt kopiëren. Dit is geen lock tegen iedere gelijktijdige externe schrijver.
- Sluiten via Escape, het editor-kruisje of het appvenster laat onopgeslagen tekst niet stilzwijgend verdwijnen: opslaan, terug naar bewerken of expliciet verwerpen.
- **Shift+F4** maakt een nieuw, ook leeg, document. **Opslaan als…** vereist een absoluut nieuw pad en overschrijft nooit een bestaande naam; ook de oorspronkelijke tekst blijft behouden.
- Het oorspronkelijke bestand wordt nooit automatisch opgeslagen. Een succesvolle handmatige opslag heeft geen automatische versiebackup. Optioneel herstel van onopgeslagen tekst staat hieronder.

## Editorherstel na een procescrash

Schakel per geopend document **Automatische privé-herstelkopie op schijf** in. Dit staat standaard uit: herstelkopieën bevatten je tekst **onversleuteld**, met bestandsrechten `0600`; nieuw aangemaakte herstelmappen krijgen `0700`.

- Bij gewijzigde, geldige UTF-8-tekst wordt ongeveer iedere twee seconden een atomische kopie gemaakt in `~/Library/Application Support/Vernier/Recovery/`. Het oorspronkelijke bestand wordt niet beschreven.
- Er is maximaal één herstelschrijver per proces, ook als een editor wordt gesloten tijdens geblokkeerde I/O. Typen en handmatig opslaan wachten niet op die schrijver. De status toont of een kopie nog bezig is of niet kon worden bijgewerkt.
- Herstelkopieën blijven bewust behouden na opslaan, verwerpen en sluiten. Uitschakelen stopt volgende kopieën; een al gestarte kopie kan nog afronden. Er is geen automatische opschoning of onbeperkte versiehistorie: één kopie wordt bijgewerkt per editorsessie.
- Na opnieuw starten: kies **☰ → Herstelkopieën → Herstelmap openen**, selecteer het gewenste `draft-…json`-bestand en kies **Geselecteerd herstelbestand als concept openen**. Bekijk het resultaat en gebruik **Opslaan als** als de oorspronkelijke naam al bestaat. Herstel overschrijft nooit een bestaand bestand.
- Gebruik F8 voor herstelbestanden die naar de prullenmand mogen. Dit verwijdert niet het oorspronkelijke document. Herstelbestanden zijn maximaal 3 MiB JSON; de editorlimiet blijft 1 MiB tekst.
- De achtergrondwriter, privacyrechten, externe wijzigingsweigering, veilig herstellen en behoud na subprocess-exit zonder Rust-destructors zijn getest. **Geen garantie voor de laatste toetsaanslagen, stroomuitval of alle bestandssysteemfouten.** Een kopie kan ouder zijn dan het scherm; controleer de status en sla belangrijke wijzigingen handmatig op.

## Twee onafhankelijke archief-/externe browsers

Elk hoofdvensterpaneel kan een ZIP/TAR/7z- of SFTP/FTP/FTPS-browser tonen. Archief + archief, extern + extern en gemengde combinaties zijn mogelijk. De kant wordt vastgelegd wanneer de leesopdracht start; een focuswissel tijdens laden verplaatst de browser niet.

- Open een tweede archief vanuit het nog lokale paneel met F3, Enter of dubbelklik. Kies daar **Gereedschappen → Extern → Bladeren** voor een tweede externe browser; de archiefinhoudacties werken daar eveneens. Overige gereedschapsopdrachten worden met een browser open geweigerd om verborgen lokale acties te vermijden.
- Beide browsers behouden hun eigen locatie, filter/selectie, verbindingsinstellingen, wachtwoorden en geneste archiefketen. Ctrl+Tab wisselt het actieve paneel buiten tekstinvoer. Escape gaat terug/sluit de actieve browser (als alleen het andere paneel een browser heeft, sluit die). De knop **Deze archiefketen sluiten** betreft alleen dat paneel.
- Er blijft één achtergrondtaak tegelijk. Tijdens een taak wisselt de verwerkingskant niet; het andere browserpaneel kan dan niet worden bediend of gesloten. Een fout of geannuleerd laat resultaat wist/vervangt de andere sessie niet. Browsers zijn niet duurzaam opgeslagen.

- Het tegenoverliggende lokale paneel blijft navigeerbaar met de muis, tabs, filter en locatieveld. Download/uitpakken gebruikt deze **vaste tegenoverliggende kant**, niet de toevallig actieve kant. Het doelpaneel moet succesvol geladen zijn.
- Het doelpad wordt vastgelegd bij de opdracht-/planactie en getoond vóór bevestiging; latere navigatie wijzigt een bestaande opdracht niet.
- **Terug naar lokale map** of Escape sluit de browser en herstelt de bestaande lokale paneelweergave. Tabs en navigatie blijven behouden. Escape sluit eerst een bevestiging, rapport of preview. Sluiten tijdens een taak vraagt annulering; het draait voltooide wijzigingen niet terug.
- Geannuleerde, al klaargezette browser-/tekst-/beeldresultaten worden niet alsnog geopend. Mutatieresultaten worden niet weggegooid: een al voltooide wijziging moet zichtbaar blijven.
- Dit is **geen filesystem-mount**. Twee externe browsers ondersteunen F5-kopiëren via een bevestigde private lokale momentopname en een apart bevestigde upload naar een nieuwe externe map (zie hieronder). Archief→extern ondersteunt nu eveneens F5 via een bevestigde extractiemomentopname en apart bevestigde upload. Archief→archief en extern→archief ondersteunen nu een bevestigde bronmomentopname en apart bevestigde nieuwe archiefkopie **naast het buitenste doelarchief**, met de instellingen van de doelbrowser. Geen stille bestemming in een verborgen lokaal paneel. Losse archiefbewerkings-/conversieknoppen vereisen nog één zichtbaar lokaal paneel. **F6 werkt alleen vanuit een schrijfbaar archief naar een zichtbaar lokaal paneel**, niet tussen twee browsers of richting een archief. Overige lokale bestandsacties vereisen sluiten van beide browsers. Wachtwoorden worden niet opgeslagen.
- Getest: links/rechts renderen, lokale doelmap via echte GUI-dubbelklik wijzigen, focus tijdens laden, onveranderde doelkant, bevestiging zonder mutatie, herstel van lokale panelen, geweigerde verborgen lokale acties en sluiten met reeds afgeronde leesresultaten. Loopback-FTPS controleert ook het lokale downloaddoel na focuswisseling. Nieuw getest: twee browserpanelen renderen, F3/Enter/gereedschapsroute voor de tweede browser, typing-blokkade, aparte previews/sleutels/archiefouders, snapshot-opruiming per kant, falend tweede openen, late annulering en blokkade van alle verborgen overdrachts-/bewerkingsdoelen. Loopback-FTPS dekt extern+extern en archief+extern, navigatie/preview, weigering van verborgen lokale overdrachten en herstelde lokale bevestiging na sluiten. De nieuwe extern→extern-route is hieronder afzonderlijk beschreven.

## F5 met een archief- of externe browser

Het **actieve paneel** bepaalt de richting voor F5 en de werkbalkknop **Kopiëren**. Klik in het gewenste paneel of gebruik **Ctrl+Tab** buiten tekstinvoer om van paneel te wisselen. Gewone Tab blijft beschikbaar voor widgetbediening. Tijdens typen in browserfilters, namen of wachtwoordvelden start F5 geen bestandstaak.

| Actieve bron | F5 |
|---|---|
| ZIP/TAR/7z-browser tegenover extern, ook genest | Bevestigde extractie naar private plaintext-opslag, daarna apart bevestigde upload naar een nieuwe externe map; archiefpaden blijven behouden |
| ZIP/TAR/7z-browser tegenover lokaal, ook genest | Aangevinkte zichtbare bestanden/submappen na bevestiging uitpakken naar de opgegeven **nieuwe** map in het lokale paneel |
| Archief- of externe browser tegenover archief | Eerst bevestigde download/extractie; daarna apart bevestigde import in een NIEUWE kopie naast het buitenste doelarchief. Doelmap, uitvoernaam, vervangkeuze en uitvoersleutel komen uit de DOELbrowser |
| Externe browser tegenover extern | Bevestigde voorbereiding: download selectie naar private opslag; daarna uploadplan en aparte bevestiging naar één nieuwe map in het tegenoverliggende externe paneel |
| Externe browser tegenover lokaal | Eén bestand: downloadbevestiging. Eén map of meerdere aangevinkte items: eerst alleen-lezen plan, daarna aparte uitvoeringsbevestiging naar één nieuwe lokale map |
| Lokaal paneel tegenover extern | Eén bestand: uploadbevestiging met vervangwaarschuwing. Eén map of meerdere bestanden/mappen: alleen-lezen uploadplan naar één nieuwe externe map, daarna aparte bevestiging |
| Lokaal paneel tegenover archief | Lokale bestands-/mapselectie recursief naar de huidige archiefmap in een NIEUWE archiefkopie; gebruikt uitvoernaam, sleutel en expliciete vervangoptie uit Archief bewerken. Eerst bevestiging; geen stille kopie naar het verborgen lokale paneel |

- De lokale bestemming voor downloaden/uitpakken blijft het paneel tegenover de browser. Een eenmaal gemaakte opdracht verandert niet door een latere focuswisseling.
- Remote selectie wordt bij filterwijziging en nieuw laden gewist; verborgen of als link/speciaal gemelde items zijn niet via F5 actionable. Archief-F5 gebruikt alleen aangevinkte zichtbare paden.
- Bestandsupload gebruikt dezelfde staging en onzekere-publicatieafhandeling als Gereedschappen. Geen automatische bronverwijdering. De bronsoort komt uit de geladen lokale lijst en wordt in de worker opnieuw gecontroleerd; de GUI doet daarvoor geen nieuwe filesystemscan.
- F5-browseracties zijn niet beschikbaar tijdens andere opdrachten, modalvensters of een niet-lege overdrachtswachtrij. Lokale bronnen/doelen moeten geladen zijn. Alleen lokale kopieer-/verplaatstaken kunnen in de blijvende wachtrij.
- **F6 ondersteunt archief → nieuwe lokale map via twee bevestigingen** (zie hieronder). Andere browserrichtingen blijven geweigerd. Geen externe verwijdering of automatische copy-then-delete. Twee browserpanelen, multiselect-downloads/-uploads en extern→extern-kopie zijn beschikbaar; volledig uniforme F5/F6-workflows ontbreken nog.
- Getest: echte F5-toetsevents links/rechts, archiefselectie, upload/downloadrichting, verborgen selecties, links, meervoudige lokale selectie, nog ladende panelen, F6-kopiebevestiging voor ZIP/TGZ vanaf beide kanten en weigering van andere richtingen, Ctrl+Tab en tekstfocus via GUI-klikken. Loopback-FTPS controleert bestandsupload na bevestiging met bronbehoud; bestaande boomplantests blijven van toepassing.

## F5 tussen twee externe browsers

1. Open beide externe locaties, activeer de **bron**, vink bestanden/mappen aan en druk F5 of **Download selectie**. Het veld **Doelnaam** in de bronbrowser benoemt nu een **nieuwe map** in de tegenoverliggende externe locatie. Leeg betekent bij één item de bronnaam, bij meerdere items `selectie`.
2. De eerste bevestiging toont beide protocollen, servers, poorten en paden. Na toestemming wordt de bronselectie volledig gedownload naar een private lokale momentopname. De doelserver wordt alleen gelezen; de doelmap mag niet bestaan.
3. Het gereedstaande uploadplan vereist **Dit plan toepassen** én uitvoeringsbevestiging. Alleen de gedownloade momentopname wordt geüpload. Bronwijzigingen ná voorbereiding worden niet opnieuw opgehaald. Navigatie, focus of het sluiten van browsers wijzigt het opgeslagen doel niet.
4. De nieuwe externe map wordt exclusief aangemaakt. Alle geselecteerde basisnamen blijven daarbinnen behouden, inclusief de geselecteerde bovenste mappen. Bij één `foto.jpg` en een lege Doelnaam ontstaat dus `foto.jpg/foto.jpg`; vul bijvoorbeeld `kopie` in voor `kopie/foto.jpg`. Geen samenvoegen, bestaand doel vervangen of bronverwijdering.

Dit is **geen FXP/directe server-servertransfer**: data loopt via Vernier. De bestaande begrensde download- en uploadpaden worden hergebruikt. Elke stap gebruikt eigen protocol-/hostkey-/TLS-/CA-/authenticatie-instellingen; FTP blijft onversleuteld. De nieuwe gecombineerde route is met twee verschillende loopback-FTPS-serverprocessen/poorten getest, niet met externe credentials of alle FTP/SFTP-servercombinaties.

- De download controleert metadata en exacte groottes vóór/tijdens/na lezen; dit is geen cryptografische of atomaire serversnapshot. Het uploadplan bewaart lokale versies/SHA-256 en weigert gewijzigde lokale snapshotdata.
- Limieten volgen de bestaande bomen: 10.000 uploadknopen inclusief nieuwe root, 64 niveaus, 8 MiB namen, 512 MiB/bestand en 4 GiB inhoud. De download en de afzonderlijke uploadmomentopname kunnen samen circa **8,5 GiB lokale ruimte** vragen. Snapshotroots worden expliciet `0700` aangemaakt, ook in het gedeelde uploadpad.
- Snapshotdata is **plaintext**, blijft bestaan zolang rapport/bevestiging/werk die bezit en wordt normaal verwijderd bij afbreken, afronden of het sluiten van het plan. Geen secure erase, crashherstel, persistente relaywachtrij of byte-offset-hervatting.
- De uploadroot is meteen zichtbaar. Een fout kan voltooide bestanden/mappen en `.part`-bestanden achterlaten; een verloren serverantwoord kan de uitkomst onzeker maken. Geen rollback, blind opruimen of automatische retry.
- Een lexicaal herkenbaar doel binnen/over een geselecteerde bron op hetzelfde protocol/server/poort wordt geweigerd. Serveraliases, virtuele paden en equivalente endpoints kunnen niet volledig herkend worden.
- Getest: echte F5 vanaf beide paneelkanten, twee bevestigingsfasen zonder vroege doelmutatie, Unicode/binaire/lege inhoud, bronbehoud en latere bronwijziging, private rechten/lifetime/cleanup, vervuilde snapshot, stale bronmetadata, bestaande/laat verschenen doelen, annulering en laat geannuleerd rapport, mislukte/gewijzigde download en gedeeltelijke upload met behouden `.part`.
- Nog niet beschikbaar: externe verplaatsing/verwijdering, hervatting en volledige uniforme F5/F6-semantiek. Import naar een archiefbrowser maakt een nieuwe lokale kopie; geen in-place of parent-writeback.

## F5 naar een archiefbrowser: extern→archief en archief→archief

1. Open het doelarchief en navigeer daarin naar de gewenste importmap. Stel in **de DOELbrowser** onder **Archief bewerken / omzetten / opslaan** de uitvoernaam, expliciete bestandsvervanging en eventuele uitvoersleutel in.
2. Selecteer zichtbare bronitems in de andere archief- of externe browser en druk F5 (of gebruik de selectie-extractie/downloadknop). De naam voor uitpakken/downloaden in de **bron** wordt voor deze route niet gebruikt.
3. De eerste bevestiging toont bron, doelarchief, interne doelmap, vervangbeleid, versleuteling en het concrete uitvoerpad. Uitvoer is altijd een **nieuwe lokale kopie naast het buitenste doelarchief**, niet in het verborgen lokale paneel of in een private nested map.
4. De bron wordt naar private plaintext-opslag gedownload/uitgepakt. Daarna volgt een plan met een **aparte uitvoeringsbevestiging** om de nieuwe archiefkopie te bouwen. Tot die bevestiging bestaat geen uitvoerarchief.
5. Namen/paden blijven behouden; mappen worden samengevoegd, gelijke bestanden worden alleen in de nieuwe kopie vervangen wanneer aangevinkt. Typeconflicten, bestaande uitvoerbestanden, gewijzigde doelarchieven en beschermde bestemmingen worden geweigerd. Beide originele bronnen blijven behouden.

- Bron-/doelbrowser, focus en lokale navigatie kunnen een gemaakte opdracht niet omleiden. Geneste doelarchieven worden als zelfstandige nieuwe kopie bewaard naast hun buitenste archief; **geen terugschrijven in de parent**. Het plan houdt de noodzakelijke private doelkopie vast wanneer de doelbrowser wordt gesloten.
- De voorbereide bronkopie heeft een versie-/SHA-256-manifest, gecontroleerd vóór bouwen én vóór publicatie via de gedeelde archiefbuilder. Die builder blijft bron-/doelversies, bestandsnamen, importbudgetten en nieuwe exclusieve publicatie controleren. Dit is geen algemene atomaire filesystemsnapshot.
- Een bron met ingestelde archiefsleutel of versleutelde nested herkomst vereist **versleutelde ZIP-uitvoer**. Geef in de doelbrowser een uitvoersleutel van minimaal 12 tekens op; de bronsleutel wordt niet stilzwijgend als doelsleutel overgenomen. De bestaande encryptieregels voor het doelarchief blijven eveneens gelden. Een gewone externe download geldt niet als versleutelde archiefherkomst.
- Bron- en doelarchieven blijven ongewijzigd; latere wijzigingen van de oorspronkelijke bron worden niet opnieuw gelezen. Het geopende doelarchief wordt bij uitvoeren opnieuw gecontroleerd; bij een genest doel betreft dit de bewaarde private snapshot. Open de nieuwe kopie zelf om het resultaat te bekijken.
- Ondersteunde uitvoer: ZIP, TAR, TAR.GZ, TGZ en onversleutelde 7z tot 32 MiB; geen RAR-uitvoer. Bronformaten volgen de bestaande archiefbrowser. Maximaal 4 GiB broninhoud, 10.000 importitems, 512 MiB/bestand; bestaande import-/archiefnaam- en dieptelimieten blijven gelden. Een bron kan vóór de strengere importcontrole al zijn uitgepakt; fouten publiceren niets.
- Private roots `0700`, maar tijdelijke inhoud is plaintext. Tot circa **12,5 GiB tijdelijke ruimte** naast geopende archiefsnapshots. Snapshotdata verdwijnt normaal na de laatste eigenaar, ook bij afgewezen/laat geannuleerde plannen; geen secure erase, crashherstel, persistente importplannen of hervatting.
- Getest: echte F5 beide kanten voor archief→archief en loopback-FTPS→archief; twee fasen zonder vroege publicatie, ZIP/TGZ-bronnen naar vijf uitvoerformaten, interne doelmap, Unicode/binair, origineel behoud, naamconflict/vervanging, stale/laat doel, snapshotwijziging, prepublicatieguard, annulering/laat rapport, AES-downgradeweigering en nested doel-lifetime na sluiten. Externe authenticatie blijft ongeverifieerd.

## F5 van archief naar externe browser

Open een archief in de bronkant en een externe locatie in de doelkant. Selecteer archiefbestanden/mappen en gebruik F5 of **Selectie uitpakken**. **Nieuwe doelmap in andere paneel** benoemt nu een nieuwe map in de externe locatie.

- Eerste bevestiging: extractie naar een private lokale momentopname, nog geen remote mutatie. De bestaande ZIP/TAR/7z-selectie-extractie controleert paden, versies, groottes en de bij het formaat beschikbare integriteitsgegevens. Namen en bovenliggende archiefpaden blijven behouden, net als bij lokale selectie-extractie.
- **Versleutelde leden worden ontsleuteld.** Zowel de lokale momentopname als de uitgepakte bestanden op de doelserver zijn niet door Vernier versleuteld. Ook een genest archief met versleutelde herkomst mag op deze expliciet bevestigde manier worden uitgepakt; dit is geen archiefconversie en versoepelt de beveiliging tegen stilzwijgende plaintext-archiefconversie niet. De waarschuwing staat in beide bevestigingen; sleutels niet.
- Daarna volgt hetzelfde SHA-256/versiegecontroleerde uploadplan en een **afzonderlijke uploadbevestiging** als bij extern→extern. Alleen de voorbereide inhoud wordt gebruikt. Sluiten van de bronbrowser of latere archiefwijzigingen veranderen het uploadplan niet. Het bronarchief wordt niet gewijzigd of verwijderd.
- Alleen een nieuwe externe map, zonder merge of overschrijven. Gedeeltelijke/onjuiste serverpublicatie kan achterblijven; geen rollback, remote cleanup, hervatting of bronverwijdering. Vernieuw de doelbrowser na upload om de nieuwe inhoud te zien.
- Root van de lokale momentopname is `0700`; normale cleanup na laatste eigenaar, geen secure erase/crashgarantie. Maximaal 4 GiB inhoud en circa 8,5 GiB tijdelijke ruimte naast reeds geopende archiefsnapshots. De uploadboom accepteert maximaal 10.000 knopen inclusief root, 64 niveaus, 8 MiB namen en 512 MiB/bestand. Een grotere, wel uitpakbare archiefselectie wordt bij uploadplanning geweigerd vóór remote mutatie.
- Getest met loopback-FTPS: echte F5 en twee bevestigingsfasen vanaf beide kanten voor ZIP, TAR, TGZ, native geschreven 7z, AES-ZIP en geneste TAR uit AES-ZIP; Unicode/binaire/lege inhoud, bronbehoud, geen vroege doelmutatie, sluiten van de bronketen, snapshot-lifetime/cleanup, ontbrekende/verkeerde sleutel, stale archief en waarschuwing zonder sleutellek. Externe authenticatie en alle protocolcombinaties blijven ongeverifieerd.

## RAR4/RAR5, ISO, CAB, LHA, XAR/PKG, CPIO en gz/bz2/xz/lzma lezen via de native macOS-lezer

F3/Enter en de gereedschapsbrowser herkennen `.rar`, `.iso`, `.cab`, `.lha`/`.lzh`, `.xar`/`.pkg`, `.cpio`, losse `.gz`/`.bz2`/`.xz`/`.lzma` en `.tbz`/`.tar.bz2`/`.txz`/`.tar.xz`. De gedeelde browser biedt navigatie, preview, genest openen en bevestigde selectie-extractie. Gereedschappen kan het volledige archief naar een nieuwe map uitpakken, inclusief lege archieven. Bewerking/import/conversie blijft een **nieuwe ZIP/TAR/TAR.GZ/TGZ/7z-kopie**; uitvoer in deze formaten is expliciet geweigerd.

- Eerst een begrensde no-follow snapshot en een magic-bytecontrole: de inhoud moet bij de extensie passen, zodat libarchive geen willekeurige tekst (mtree) of ander formaat achter een bekende naam krijgt. Dit is een prefixcontrole; libarchive kiest zelf het formaat, de sandbox begrenst de rest tot systeembestanden die iedereen mag lezen.
- RAR4/RAR5: eigen headercontrole (CRC, lengtes, budgetten) die **volumes en encryptie expliciet weigert**; libarchive 3.7.4 slaat gesplitste RAR5-leden anders stil over en kopieert versleutelde RAR5-data ongewijzigd. RAR4 zonder eindheader en met service-records (commentaar/herstel) is toegestaan; **solid RAR4** ondersteunt libarchive niet. Store-inhoud van RAR4 wordt vooraf op grootte/CRC gecontroleerd. Maximaal **4 GiB input (private momentopname op schijf), 100.000 bestandsrecords, 512 MiB per lid en 4 GiB totale inhoud**.
- Containers: `/usr/bin/tar -c -P --format pax … @input`: **alleen transcodering naar TAR, nooit native filesystem-extractie**. Absolute/traversalpaden blijven in de tijdelijke TAR staan zodat de bestaande strikte TAR-validator ze kan weigeren. Links/speciale bestanden worden geweigerd, ook Rock Ridge-symlinks in ISO.
- Gecomprimeerde TAR en losse stromen: Apple `/usr/bin/gzip -d` (gzip/bzip2/xz) in dezelfde sandbox; `.lzma` in-process met 64 MiB decoderbudget. Een losse stroom wordt één lid met de bestandsnaam zonder laatste extensie (max. 512 MiB); een gecomprimeerde TAR gaat door de bestaande TAR-validator (max. 4 GiB + 128 MiB).
- De native lezer draait verplicht via `sandbox-exec`: runtimeleesrechten en lezen/schrijven alleen in de eigen `0700`-map, geen netwerk of gebruikersbestandsdata daarbuiten. Geen stille fallback bij sandboxfouten. Een kindproceslimiet begrenst uitvoer; de bestaande runner begrenst tijd/diagnostiek op 120 seconden/4 MiB. **Geen totale geheugenlimiet of garantie tegen geblokkeerde OS-calls**.
- Elke leesactie controleert de volledige tijdelijke TAR, ook niet-geselecteerde leden. Native fouten/waarschuwingen verhinderen publicatie. Publicatie gebruikt een nieuwe bestemming met bronversiechecks; geen origineel overschrijven of metadata-backup. Circa **8 GiB + 160 MiB** tijdelijke schijfruimte bij uitpakken, naast al geopende snapshots; normale cleanup is geen secure erase/crashgarantie.
- Getest met **eigen synthetische fixtures**: RAR4-Store, handgebouwde RAR5-Store (gecontroleerd met libarchive en 7-Zip), ISO/XAR/PKG/CPIO/bz2/xz/gz/lzma via systeem-bsdtar, handgebouwde ongecomprimeerde CAB en `-lh0-`-LHA; plus volumes/encryptie/CRC/truncatie/paden, verkeerd formaat achter extensie, corrupte gzip, annulering en schrijffoutinjectie. Sandboxtests weigeren lezen/schrijven buiten de tijdelijke root.
- **Niet ondersteund:** RAR-wachtwoorden en -volumes, solid RAR4, zstd (`.zst`/`.tzst`; de macOS-libarchive heeft geen zstd-bibliotheek en de sandbox start geen externe `zstd`), ARJ, ACE, UDF, DMG. RAR-archieven met links worden in hun geheel geweigerd. **Invoer maximaal 4 GiB**; het archief wordt eerst naar een private momentopname gekopieerd en de conversie mag maximaal 10 minuten duren. **Gecomprimeerde RAR/CAB/LHA en brede externe WinRAR-compatibiliteit zijn niet door eigen fixtures bewezen.** RAR5-namen worden door de macOS-libarchive als NFD opgeslagen.
- Beveiligingscorrectie voor alle archiefformaten: preview/nested-snapshotroots en bewerkingsstaging gebruiken nu expliciet `0700`, niet de ruimere standaardrechten van tijdelijke directories. Uitgepakte bestanden blijven plaintext.

## 7z schrijven, converteren en volledig uitpakken

Kies in **Gereedschappen → Archief** de maakactie met een nieuwe `.7z`-naam. Volledig uitpakken naar een nieuwe map is daar eveneens beschikbaar. Archiefbewerking/conversie en browser→archiefimport kunnen nu ook een nieuwe `.7z`-kopie maken; originele bronnen en bestaande doelen worden niet vervangen.

- **LZMA2, niveau 1, dictionary 1 MiB, één encoderthread**, niet-solid per bestand. De bibliotheek comprimeert metadata met haar LZMA-headerencoder. Dictionary-instellingen zijn geen totale procesgeheugenlimiet; encoderwerkgeheugen en metadata kosten extra geheugen.
- De bestaande TAR-writer maakt eerst een **anonieme `0600` plaintext-momentopname** met gecontroleerde no-follow bronlezing. Links/speciale bestanden, dubbele/onveilige namen, een uitvoerpad binnen een bronmap en geobserveerde wijzigingen tijdens bestandslezing worden geweigerd. Geen atomaire multi-file snapshot; latere bronwijzigingen worden niet opnieuw gelezen.
- Maximaal 512 MiB per bestand, 4 GiB broninhoud, bestaande TAR-limieten van 100.000 records/8 MiB namen/64 niveaus. **7z-uitvoer maximaal 32 MiB, opgeslagen én uitgepakte header maximaal 1 MiB**, zodat de huidige Vernier-reader de nieuwe kopie kan openen. Ook een selectie binnen de bronlimieten kan door onvoldoende compressie of te veel metadata worden geweigerd; er wordt dan niets gepubliceerd.
- Na encoderafsluiting en synchronisatie worden de volledige inhoud en CRC's met de bestaande 7z/TAR-reader nagelezen. Pas daarna volgt exclusieve publicatie. Tijdelijke TAR tot 4 GiB + 128 MiB plus maximaal 32 MiB uitvoer; bij bewerken/import komen de bestaande private kopieën erbij. Compressie en controle hebben elk coöperatieve 120-secondencontroles; geblokkeerde OS-calls zijn niet geforceerd annuleerbaar.
- Bestanden/mappen krijgen draagbare 7z-attributen voor `0644/0755`, geen oorspronkelijke ACL-/xattr-/tijd-/eigenaarsbackup. Lege bestanden, mappen en volledige lege archieven worden ondersteund; een leeg bewerkingsresultaat kan als 7z worden opgeslagen.
- **Geen 7z-encryptie bij schrijven, volumes of append.** Afzonderlijk bevestigd opslaan op de bronlocatie met herstelkopie is hieronder beschreven. Voor versleutelde uitvoer blijft ZIP vereist. Een versleuteld bronarchief of versleutelde nested herkomst kan niet stilzwijgend naar plaintext-7z worden geconverteerd.
- Getest: creatie/volledig uitpakken via Work en gereedschapsrouter, onafhankelijke native macOS-`tar`-extractie met Unicode/binair en bruikbare maprechten, lege bestanden/mappen/archieven, nieuwe 7z-kopie en leeg bewerkingsresultaat, ZIP/TGZ-import naar 7z, doel-/bronbehoud, bestaande/beschermde doelen, bronpad-overlap, links, sparse groottebegrenzing, annulering, uitvoerpositie/-schrijfgrens, deadline, te grote gecomprimeerde metadata vóór publicatie en schrijffoutinjectie zonder schijfvulling.
- Ook private 7z-lees-/extractiestaging gebruikt nu expliciet `0700`-roots. Normale cleanup is geen secure erase of stroomuitvalgarantie.

## 7z: begrensd lezen, uitpakken en omzetten

Open een `.7z` met F3/Enter. De bestaande archiefbrowser ondersteunt navigatie, tekst/hex/beeldpreview, genest openen en bevestigde selectie-extractie via F5 naar een nieuwe lokale map. Bewerking/import/conversie kan als nieuwe **ZIP/TAR/TAR.GZ/TGZ/7z**-kopie; 7z-uitvoer blijft onversleuteld en maximaal 32 MiB. Afzonderlijk bevestigd opslaan op de lokale bronlocatie is mogelijk met herstelkopie, ook via een volledige schrijfbare geneste keten.

- Productie gebruikt `sevenz-rust2 0.25.0`/`lzma-rust2 0.25.0`, zonder externe decoder of standaardfeatures. Ondersteuning voor COPY, LZMA/LZMA2 en bijbehorende ingebouwde filters; niet alle 7z-codecs. **AES-256 lezen met wachtwoord** (feature `aes256`): de browser toont versleutelde 7z eerst uit de headers, stel daarna het wachtwoord in voor preview/selectie-extractie/nieuwe ZIP-AES-kopie; een fout wachtwoord geeft een decoder/CRC-fout. Geen versleutelde bestandsnamen (`-mhe`), geen volledige gereedschapsextractie met wachtwoord en geen versleutelde 7z-uitvoer. De bibliotheek kopieert het wachtwoord zonder zeroize en cachet de afgeleide sleutel procesbreed. **Geen volumes, RAR, anti-items, reparse points, links of speciale bestandstypes.** Niet-lege bestanden moeten een bestands-CRC bevatten.
- Elke leesactie decodeert het hele archief naar een private tijdelijke TAR en gebruikt daarna de bestaande strikte TAR-validator. Ook niet-geselecteerde inhoud wordt gelezen en op CRC gecontroleerd. Dit ondersteunt solid archieven maar is bewust geen snelle seek-index/cache. Tijdelijke data is plaintext; normale cleanup is geen secure erase of crashgarantie.
- Input maximaal **32 MiB**; header zowel opgeslagen als uitgepakt maximaal **1 MiB**. Een gecomprimeerde header mag één blok met maximaal vier coders hebben. De metadata-preflight accepteert ook native geschreven encoded headers zonder optionele SubStreamsInfo; beide metadata-probes blijven begrensd en oorspronkelijke CRC-/coder-/groottecontroles blijven verplicht. De headerstreammetadata wordt vóór decompressie afzonderlijk begrensd; de oorspronkelijke start-/header-CRC blijft verplicht. Headerdecoderbudget **16 MiB per dictionary/model**, gegevensdecoderbudget **64 MiB per dictionary/model**, maximaal vier coders per gegevensblok en één decoderthread. Dit zijn **geen limieten op totaal procesgeheugen**; metadata en buffers gebruiken extra geheugen.
- Maximaal 100.000 leden/boomknopen, 8 MiB boomnamen, 64 padniveaus, 512 MiB/lid en 4 GiB inhoud. Private TAR maximaal 4 GiB + 128 MiB, naast de uitgepakte doelinhoud: bij grote extracties circa **8 GiB + 128 MiB tijdelijke ruimte**. Preview blijft maximaal 32 MiB uitgepakt per gekozen lid, maar vereist eveneens de volledige tijdelijke TAR. Decodeerwerk heeft een coöperatieve tijdslimiet van 120 seconden; geblokkeerde filesystemcalls worden niet geforceerd onderbroken.
- Onveilige/ambigue namen, onjuiste grootte/CRC, bronwijziging, ontbrekende selectie, bestaande/beschermde doelen en annulering verhinderen publicatie. Rechten, tijden, eigenaren en andere metadata worden genormaliseerd, niet behouden. 7z uit een versleuteld bovenliggend ZIP-lid behoudt de bestaande herkomstbeveiliging tegen stilzwijgende onversleutelde conversie.
- Getest: COPY/LZMA2, solid/non-solid, Unicode/binaire/lege inhoud, impliciete/lege mappen, previews/selectie/conversie, macOS-`tar` als onafhankelijke lezer én schrijver, corrupte niet-geselecteerde inhoud, headerbudget/CRC, links/anti-items, limieten, bronbehoud, nested lifetime/herkomst, GUI-worker/vaste doelkant/bevestiging en geïnjecteerde schrijffout met cleanup.
- Bouwen vereist nu **Rust 1.93+**. De nieuwe decoderlicenties (Apache-2.0) staan in `licenses/` en worden in de appbundel meegeleverd. De encoderfeature wordt nu ook in productie gebruikt voor de hierboven begrensde LZMA2-writer; er is geen extern 7z-programma nodig.

## ZIP- en TAR-browser

Selecteer een ZIP, TAR, TAR.GZ of TGZ en druk **F3** (of Enter op het bestand); ook de bijbehorende inhoudactie in Gereedschappen opent de browser. Kies mappen om af te dalen, **Omhoog** of **Archiefwortel** om terug te gaan. De filter werkt in de huidige archiefmap; ook impliciete mappen worden getoond. De knoppen zijn met Tab en Enter te bedienen.

Een bestand opent de bestaande alleen-lezen tekst-, hex- of afbeeldingsviewer. Alleen dat lid wordt in een private tijdelijke map uitgepakt; deze wordt na het lezen opgeruimd. De virtuele archiefnaam wordt getoond, niet het tijdelijke pad. Esc sluit eerst de viewer, daarna de archiefbrowser. Er wordt niets uitgevoerd of in het archief gewijzigd.

Grenzen: archiefbestand maximaal **32 MiB**, maximaal 100.000 leden/boomknopen, 8 MiB boomnamen, 64 mapniveaus en 32 MiB uitgepakte data per voorbeeld. Links, speciale bestanden, onveilige/ambigue namen en bestand/map-conflicten worden geweigerd. Een gewijzigd archief moet opnieuw geopend worden. Bij ZIP wordt de CRC van het bekeken lid gecontroleerd; openen van de ZIP-boom verifieert niet alle bestandsinhoud. Bij TAR wordt steeds de volledige stroom gevalideerd, inclusief gzip-CRC indien aanwezig; kale TAR heeft geen inhoudschecksum. Zie de TAR-limieten hieronder.

Vink bestanden of mappen aan en kies **Selectie uitpakken…**. Geef een nieuwe mapnaam in het andere lokale paneel; die lokale locatie kun je ook tijdens het bladeren wijzigen. Na bevestiging worden uitsluitend de gekozen bestanden/subbomen uitgepakt, met behoud van hun interne archiefpaden. Filteren of naar een andere archiefmap navigeren wist de selectie, zodat verborgen selecties niet onverwacht worden meegenomen. Een gewijzigd archief, ontbrekende selectie, annulering of botsende bestemming wordt geweigerd vóór publicatie; geen overschrijven.

De archiefbrowser staat **in een hoofdvensterpaneel en leest het archief alleen**. Geneste ZIP/TAR-archieven worden hieronder beschreven. F5 kan de aangevinkte selectie naar een nieuwe lokale map uitpakken. Lokale bestanden/mappen recursief toevoegen of bestanden expliciet vervangen, hernoemen/weglaten en formaatconversie zijn beschikbaar als nieuwe kopie, zoals hieronder beschreven. Een bestaand archief overschrijven is niet beschikbaar. Volledig uitpakken blijft beschikbaar via Gereedschappen naar een nieuwe map; de bestaande uitpaklimieten gelden daar. RAR is niet ondersteund; begrensde 7z-ondersteuning staat hierboven beschreven. Versleutelde ZIP ondersteunt ook bladeren, previews en selectie-extractie. De volledige uitpakactie blijft beschikbaar voor grotere archieven.

## Archieven bewerken en omzetten als nieuwe kopie

Open ZIP/TAR/TAR.GZ/TGZ of een ondersteund 7z-archief en kies **Archief bewerken / omzetten / opslaan…**. De nieuwe naam in het tegenoverliggende lokale paneel bepaalt het uitvoerformaat (`.zip`, `.tar`, `.tar.gz`, `.tgz`, `.7z`). **Nieuw archief met hernoemd item…** hernoemt één geselecteerd bestand/map binnen dezelfde archiefmap; **Nieuw archief zonder selectie…** laat geselecteerde bestanden/subbomen weg. **Hele archief omzetten / opnieuw bewaren…** herbouwt alle inhoud, onafhankelijk van filter en selectie. Alle acties vragen eerst bevestiging. **De bron blijft bestaan en wordt niet overschreven of verwijderd.** ZIP krijgt standaard `bewerkt.zip`, de TAR-formaten `bewerkt.tar.gz`.

- Alle broninhoud wordt eerst met de bestaande begrensde ZIP-/TAR-reader uitgepakt en gecontroleerd, ook inhoud die je weglaat. CRC-/authenticatiefouten, onveilige leden, ontbrekende selecties, naamconflicten en op het lokale filesystem samenvallende namen breken de taak af. Ook impliciete mappen zijn bewerkbaar; overlappende ouder-/kindselecties worden één keer verwerkt.
- Hernoemen/weglaten gebeurt uitsluitend in de private tijdelijke kopie. Daarna wordt het gekozen uitvoerformaat opgebouwd, afgesloten en gesynchroniseerd. Waargenomen bronwijzigingen breken de taak vóór publicatie af. De uitvoer wordt zonder overschrijven gepubliceerd; dit is geen atomaire transactie met gelijktijdige externe bronwijzigingen.
- Een versleutelde bron vereist versleutelde uitvoer. Dat geldt ook voor een onversleuteld genest archief dat uit een versleuteld bovenliggend lid kwam. Stel de **bronsleutel** via het normale browserveld in. De optionele **nieuwe ZIP-sleutel** vervangt alleen de uitvoersleutel; leeg hergebruikt de ingestelde bronsleutel. Uitvoer gebruikt AES-256, minimaal 12 tekens en één sleutel voor alle bestanden. Een korte oude bronsleutel kan dus met een nieuwe langere uitvoersleutel worden gebruikt. Verschillende bronsleutels binnen één archief worden niet ondersteund.
- Onversleutelde uitvoer is alleen toegestaan bij een onversleutelde bron zonder die versleutelde herkomst. TAR kent geen wachtwoorden: een gevraagde uitvoersleutel of versleutelde herkomst vereist ZIP-uitvoer; de sleutel wordt niet stilzwijgend genegeerd. Onversleutelde TAR kan wel naar AES-ZIP worden omgezet. Bare TAR heeft geen inhoudschecksum; gzip CRC, TAR-header-/structuurcontroles en bronversiecontroles zijn geen cryptografische snapshot. De bevestiging vermeldt de uitvoermodus, nooit de sleutel. Nieuwe sleutelinvoer wordt bij taakoverdracht gewist; de bestaande zeroizing-/GUI-/swapbeperkingen blijven gelden.
- Alleen inhoud en structuur worden herbouwd. Oorspronkelijke compressie, lidvolgorde, opmerkingen, extra ZIP-metadata, tijden, rechten, ACLs en resource forks worden niet behouden. Impliciete mappen kunnen expliciete maprecords worden. Geneste leden worden als bytes meegenomen, niet recursief herschreven.
- Grenzen: bron maximaal 32 MiB, 100.000 boomknopen, 8 MiB namen, 64 niveaus; uitpakken/herbouwen maximaal 512 MiB per bestand en 4 GiB bestandsinhoud. Er is tijdelijke ruimte nodig voor tot 4 GiB plaintext plus het nieuwe archief. Het resultaat kan groter dan de browserlimiet van 32 MiB worden. Normaal wordt tijdelijke opslag verwijderd; geen secure erase of gegarandeerde cleanup na procesuitval.
- Een volledig leeg onversleuteld archief is toegestaan in alle vijf formaten en kan opnieuw worden omgezet. Een leeg resultaat met aangevraagde versleuteling wordt geweigerd omdat er geen inhoud te versleutelen is. Opslaan op de lokale bronlocatie is een afzonderlijke actie met herstelkopie (zie de secties over opslaan); terugschrijven naar schrijfbare bovenliggende archieven is beschikbaar als afzonderlijk bevestigde actie.
- Tests: subboom/case-only-hernoemen, weglaten met overlap, lege ZIP, bestaande/beschermde doelen, stale bron, annulering, filesystem-naamaliassen, corrupte weggelaten inhoud, AES-sleutelwisseling, korte bronsleutel, versleutelde herkomst, bevestiging zonder schrijven, alle 16 bron-/uitvoercombinaties met hernoemen/weglaten/omzetten/lege inhoud, native TAR-interoperabiliteit, corrupte gzip, geweigerde TAR-versleuteling en geïnjecteerde schrijffouten voor alle vier uitvoerformaten in een geïsoleerd subprocess.

### Lokale bestanden en mappen toevoegen of vervangen

Selecteer bestanden en/of mappen in het lokale paneel. Kies in **Archief bewerken** de nieuwe uitvoernaam en eventueel de ZIP-sleutel. Klik **Lokale selectie toevoegen aan huidige archiefmap…**, of gebruik F5 vanuit het lokale paneel. Elk geselecteerd item komt met zijn eigen naam in de huidige archiefmap; mappen worden recursief meegenomen, inclusief lege submappen. De bevestiging noemt bronselectie, archiefmap, uitvoer en vervangbeleid. Latere navigatie verandert de bevestigde selectie/doelmap niet.

- Gelijknamige mappen worden samengevoegd; bestaande, niet-geselecteerde inhoud blijft behouden. Bestaande bestanden worden standaard geweigerd. **Gelijknamig bestand vervangen in nieuwe kopie** geeft expliciet toestemming om exact gelijknamige bestanden te vervangen, nooit om bestand/map-typen te wisselen. Case-conflicten, filesystem-naamaliassen, dubbele namen en overlappende bronselecties worden geweigerd. Alle lokale bronnen en het oorspronkelijke archief blijven behouden.
- Importlimieten: **10.000 items inclusief mappen, 8 MiB namen, 64 niveaus inclusief archiefdoelpad, 512 MiB/bestand en 4 GiB totale importinhoud**. Alleen UTF-8-namen, gewone bestanden en mappen; geen links of speciale bestanden. De bestaande begrensde walker scant maximaal 100.000 items per bron alvorens de strengere importgrens wordt toegepast.
- De worker inventariseert eerst namen, typen, groottes en versies. Bestanden worden één voor één naar private inhoudskopieën gelezen. Vóór eindpublicatie wordt de volledige bronselectie opnieuw geïnventariseerd en vergeleken; waargenomen gewijzigde/ontbrekende/toegevoegde leden verhinderen publicatie. De inhoud op uitvoertijd wordt gebruikt, niet een bij bevestiging vastgelegde snapshot; geen cryptografische of atomaire multi-file transactiesnapshot.
- Resultaat maximaal 100.000 boomknopen, 8 MiB namen en 4 GiB bestandsinhoud. Tijdelijk maximaal **4 GiB private inhoud plus 512 MiB importsnapshot plus uitvoer**; geen behoud van lokale metadata/resource forks, geen secure erase. Alle oude archiefinhoud wordt gecontroleerd vóór goedgekeurde bestanden uitsluitend in de private kopie worden verwijderd. Staging/uitvoer binnen een geselecteerde bronmap is verboden.
- Bestaande uitvoerbestanden blijven verboden. Versleuteling volgt dezelfde regels als bovenstaande archiefbewerking. De browser blijft de oorspronkelijke bron tonen: open de nieuwe kopie om ermee verder te werken.
- Getest: alle vier uitvoerformaten, meerdere bronnen, recursieve en lege mappen, samenvoegen met behoud van andere leden, expliciete vervanging, gewijzigde inventaris, overlaps/namen/links/diepte/aantal-/sparse groottebudgetten, staging-in-bronweigering, schrijffouten met cleanup en echte F5-bevestiging vanaf beide paneelkanten. De eerdere AES-, annulering-, beschermings- en aliascontroles blijven gelden.

## Geneste ZIP/TAR/7z-archieven

Klik in de archiefbrowser op een bestand met extensie `.zip`, `.tar`, `.tar.gz`, `.tgz` of `.7z`. Het gekozen lid wordt begrensd uitgepakt en gecontroleerd met dezelfde CRC/AES-/bronversiecontroles als een preview. Daarna opent de bestaande browser de private kopie, op dezelfde paneelkant. Er wordt niets uitgevoerd of teruggeschreven naar het bovenliggende archief.

- **Terug naar bovenliggend archief** of Escape herstelt de vorige browser, inclusief map/filter/selectie. Een open viewer of dialoog wordt eerst gesloten. **Deze archiefketen sluiten** verlaat de hele keten van dat paneel, zonder de andere browser te sluiten. Late geannuleerde leesresultaten openen geen nieuw archief.
- Maximaal **vier geneste niveaus naast het buitenste archief**, ieder geopend archief maximaal **32 MiB**. Per niveau gelden de bestaande metadata-/leeslimieten; TAR blijft de volledige stroom doorlezen. Maximaal ongeveer 128 MiB tijdelijke archiefinhoud per paneelketen (256 MiB bij twee volledige ketens), plus maximaal 32 MiB voor een geopend voorbeeld; tijdelijke 7z-naar-TAR-decodering komt daar apart bij. Bevestigde extracties hebben hun eigen gewone uitpaklimieten.
- Het geneste archief is een **momentopname van het gelezen lid**, geen live view. Latere wijzigingen aan het buitenste bestand veranderen die kopie niet. Verder lezen uit een gewijzigd bovenliggend archief wordt geweigerd tot het opnieuw geopend is. De virtuele naam `buitenste.zip !/ binnenste.tgz` wordt gebruikt in de browser, previews en bevestiging.
- Elk versleuteld ZIP-niveau heeft zijn eigen sleutel. De sleutel van het bovenliggende archief wordt niet automatisch gebruikt voor het binnenste. Bovenliggende browsers en hun sleutels/invoer blijven in het geheugen voor Terug; sluiten van de hele keten geeft die browserreferenties vrij. Geen opslag van de keten of sleutels in instellingen.
- **Selectie uitpakken…** blijft een afzonderlijk bevestigde handeling naar een nieuwe lokale map, zonder overschrijven. Een open bevestiging of lopende taak houdt de benodigde private kopie vast, ook als je de browser sluit. De kopie wordt normaal verwijderd zodra de laatste referentie verdwijnt.
- Tijdelijke kopieën hebben private bovenliggende mappen, maar Vernier voegt geen schijfversleuteling toe. Opruimen is geen secure erase en kan bij procesuitval of filesystemfouten achterwege blijven. De bestaande geheugen-/swapbeperkingen blijven gelden.
- Getest: ZIP/TAR/TAR.GZ/TGZ-combinaties, verschillende AES-sleutels, onjuiste sleutels, gewijzigde buitenste bron versus behouden snapshot, vier niveaus/afgewezen vijfde, te groot lid, ongeldige binnenste inhoud, annulering, terugnavigatie, virtuele GUI-labels, bevestiging zonder schrijven en selectie-extractie met behouden taakreferentie.

## ZIP met wachtwoord

**In de ZIP-browser:** namen worden zonder wachtwoord gelezen en versleutelde bestanden krijgen een label. Voer het wachtwoord in en kies **Wachtwoord toepassen**; het invoerveld wordt gewist en de sleuteltekst blijft alleen in het geheugen voor deze browser/taken. De controle gebeurt pas wanneer je inhoud leest, niet bij het instellen. **Wachtwoord vergeten** of sluiten geeft de browserkopie vrij; reeds lopende of bevestigde taken kunnen hun eigen gedeelde kopie nog bezitten tot ze stoppen. Een fout wachtwoord kan worden vervangen zonder het archief opnieuw te openen.

Preview en bevestigde selectie-extractie gebruiken dezelfde controles op grootte, bronversie, CRC/AES-authenticatie en volledig gelezen ciphertext als uitpakken. Alleen gekozen bestanden worden inhoudelijk gelezen: een onversleuteld geselecteerd bestand vereist geen wachtwoord voor andere leden. Voor archieven met meerdere wachtwoorden verwerk je de betreffende selecties afzonderlijk. De namen/typen van alle archiefleden blijven wel gevalideerd; dit is geen verificatie van de inhoud van het hele archief. Niet-ondersteunde lege AES-Stored-leden blijven geweigerd.

Testdekking voor de browser: gemengde onversleutelde/AES-leden, verschillende sleutels, fout wachtwoord, preview, geselecteerde subboom, sleutel vergeten/vervangen, bronwijziging, beschadigde authenticatietag, cipher-EOF, annulering en bronbehoud. Wachtwoorden komen niet in taakbeschrijvingen. Previewdata staat tijdelijk onversleuteld op schijf; ook hiervoor gelden de geheugen-/swap-/secure-erase-beperkingen hieronder.

Via **Gereedschappen → Archieven** kies je aanmaken of volledig uitpakken, vink je **ZIP-wachtwoord gebruiken** aan en voer je het wachtwoord in. De taak vereist daarna de gewone bevestiging. Geen bestaand archief of bestaande doelmap wordt overschreven.

- Aanmaken gebruikt de bestaande ZIP-bibliotheek met **WinZip AES-256** voor bestandsinhoud. Ook lege bestanden worden versleuteld; een selectie met uitsluitend mappen wordt geweigerd. Bestandsnamen, mappen en overige ZIP-metadata blijven zichtbaar.
- Nieuwe wachtwoorden: minimaal 12 tekens, maximaal 1024 UTF-8-bytes. Gebruik een lange, unieke willekeurige wachtwoordzin: het WinZip-formaat gebruikt een verouderde PBKDF2-werkfactor van 1000. Dit is geen modern versleuteld-volumeformaat of onafhankelijk geaudite cryptografie.
- Uitpakken ondersteunt AES en bestaande ZipCrypto-archieven. **ZipCrypto is zwak en biedt geen moderne authenticiteit**; Vernier maakt het niet aan. Niet alle andere programma's, waaronder Finder, ondersteunen AES-ZIP.
- Verkeerde wachtwoorden, corrupte authenticatietags en onvolledig gelezen versleutelde gegevens leiden tot afbreken vóór publicatie. Alleen decompressie-EOF is niet voldoende: ook het einde van het versleutelde lid moet bereikt zijn. Lege AES-leden met compressiemethode **Stored** worden conservatief geweigerd vanwege ontbrekende authenticatiecontrole in de huidige bibliotheek; Vernier maakt lege AES-bestanden met Deflate.
- Het wachtwoord gaat niet naar instellingen, herstelkopieën, taakgeschiedenis, procesargumenten of omgevingsvariabelen. Het invoerveld wordt na taakoverdracht, sluiten of verlaten van de archiefpagina gewist; de invoer-undo wordt per frame geleegd. De gedeelde taakbuffer wordt bij de laatste vrijgave met `zeroize` gewist. **Geen garantie tegen geheugen-/crashdumps, GUI-/OS-kopieën of swap**; klembordinhoud wordt niet door Vernier gewist.
- Uitgepakte inhoud staat onversleuteld op schijf, eerst onder een private stagingmap. Opruimen is geen secure erase en verwijdert geen APFS-snapshots.
- ZIP-aanmaak controleert geopende bronidentiteit en waargenomen wijzigingen tijdens begrensd lezen. Maximaal 100.000 items, 512 MiB per bestand en 4 GiB totaal; geen globale bronmomentopname.
- Tests: AES-roundtrip inclusief lege bestanden/mappen, fouten zonder doelpublicatie, bron-/doelbehoud, annulering, corrupte tags, vervalste resterende ciphertext en geweigerde lege AES-Stored-leden. AES-uitwisseling met macOS `tar` in beide richtingen en lezen van een door systeem-`zip` gemaakte ZipCrypto-fixture zijn getest. Externe tooltests gebruiken uitsluitend een openbaar fixturewachtwoord.

## TAR en TAR.GZ/TGZ

**Aanmaken:** selecteer bestanden/mappen, open **Gereedschappen → Archieven → Selectie in een nieuw archief**, kies een nieuwe naam in het andere paneel en bevestig. De extensie kiest het formaat: `.zip`, `.tar`, `.tar.gz` of `.tgz`. TAR heeft geen wachtwoordoptie; een aangevinkt ZIP-wachtwoord wordt niet stilzwijgend genegeerd.

De TAR-writer gebruikt dezelfde geïnstalleerde Rust-bibliotheken als de reader, zonder externe opdrachten. Lege bestanden/mappen en lange UTF-8-namen worden meegenomen. Symlinks, speciale bestanden, onveilige/duplicate namen en een archiefdoel binnen een bronmap worden geweigerd. Bestanden worden begrensd via een no-follow/nonblocking descriptor gelezen; waargenomen identiteits-/inhoudsversiewijzigingen breken de taak af. Pas na TAR-/gzip-afsluiting, synchronisatie en annuleringscontrole wordt het tijdelijke bestand zonder overschrijven gepubliceerd.

Aanmaaklimieten: 100.000 records (inclusief lange-naamheaders), 8 MiB namen, 64 niveaus, 512 MiB per bestand en 4 GiB inhoud. Dit is een data-archief, geen metadata-back-up: vaste rechten 0644/0755, uid/gid/mtime nul; geen ACLs, xattrs, resource forks of sparse-opslag. Geen globale bronmomentopname. Tests dekken roundtrips van alle drie TAR-extensies, uitpakken met systeem-`tar`, lange Unicode-namen, lege items, fouten zonder publicatie, bronwijziging, annulering en gesimuleerde schrijffouten.

Via **F3**, Enter of **Gereedschappen → Archieven → Inhoud** open je `.tar`, `.tar.gz` en `.tgz` in de interactieve archiefbrowser, inclusief impliciete en lege mappen. Filter/navigatie/selectie werken zoals bij ZIP. Een bestand opent de bestaande tekst-, UTF-16-, hex- of beeldviewer; **Selectie uitpakken…** vraagt bevestiging en schrijft alleen gekozen bestanden/subbomen naar een nieuwe map in het andere lokale paneel. De volledige uitpakactie blijft beschikbaar via Gereedschappen. De indeling wordt gekozen op bestandsextensie.

De browser accepteert archieven tot **32 MiB op schijf**, previews tot **32 MiB uitgepakt**. Selectie-extractie gebruikt de normale TAR-limieten hieronder. Zowel inventarisatie als elke preview en uitpakactie leest de volledige stroom opnieuw; ook niet-geselecteerde leden tellen mee voor validatie en leeslimieten. Alleen gekozen inhoud wordt tijdelijk naar schijf geschreven. Een kleine gzip kan dus veel leestijd kosten. Geen cache/seek-index of TAR-versleuteling; afzonderlijk bevestigd opslaan op de lokale bronlocatie met herstelkopie is beschikbaar; bewerking als nieuwe kopie is beschikbaar; genest bladeren is beschikbaar binnen de hieronder beschreven grenzen.

Selecties moeten bestaan in dezelfde waargenomen bronversie; ontbrekende/onveilige selecties, gewijzigde bron, bestaande/beschermde doelen, leesfouten en annulering publiceren geen doelmap. Tijdelijke preview-/stagingdata wordt opgeruimd, niet secure-erased. Tests dekken alle drie extensies, impliciete/lege mappen, Unicode, filter/selectie, UTF-8/UTF-16/hex/PNG, overlap van geselecteerde ouder/kind, stale bronnen, ontbrekende/selectielimieten, CRC-fouten en onveilige niet-geselecteerde leden. De GUI-route via F3/gereedschappen en links/rechts ingebed bladeren met focuswisseling en bevestiging zijn eveneens getest.

TAR wordt gestreamd met de Rust-`tar`-reader; gzip gebruikt de al aanwezige `flate2`-backend. Er wordt in productie geen extern tar-programma gebruikt om uit te pakken. GNU lange namen en lokale PAX-padmetadata worden begrensd verwerkt; niet-ondersteunde/sparse/globale extensies, links, speciale bestanden, traversal en naamconflicten worden geweigerd. Archiefrechten, eigenaren, ACLs en xattrs worden niet hersteld.

Limieten: 100.000 records/boomknopen, 8 MiB boomnamen, 64 niveaus, 512 MiB per bestand, 4 GiB uitgepakte bestandsdata; zowel invoer als gedecomprimeerde stroom maximaal 4 GiB + 128 MiB voor headers/padding. GNU naamrecords zijn maximaal 4097 bytes, lokale PAX-headers maximaal 64 KiB. Inhoudslijsten zijn maximaal 4 MiB. Ook een inhoudslijst leest de data om truncatie en gzip-CRC-fouten te detecteren en kan dus tijd kosten.

Publicatie volgt pas na volledig lezen, gzip-trailercontrole, bronwijzigingscontrole en succesvolle bestandsopslag. Een bestaande doelmap wordt nooit vervangen. Tests controleren onder meer systeem-tar-compatibiliteit, PAX-Unicodepaden, corrupte gzip-CRC, links, traversal, te grote headers, annulering en beschermde doelen. Kale TAR heeft geen checksum over de bestandsinhoud.

## Externe mappen bekijken

Kies **Gereedschappen → Netwerk → Bladeren**, met een absoluut extern mappad eindigend op `/`. Na de verbindingsbevestiging opent de browser in het oorspronkelijke hoofdvensterpaneel: mappen openen, **Omhoog**, vernieuwen, filteren en een bestand downloaden naar het andere lokale paneel. De lokale doelmap kun je ook tijdens het browsen in het tegenoverliggende paneel kiezen. Een afwijkende lokale bestandsnaam is optioneel; elke download vraagt opnieuw bevestiging en weigert bestaande lokale doelen.

- **FTP/FTPS:** machineleesbare MLSD-lijsten. Servers zonder MLSD geven een fout; geen onbetrouwbare parsing van menselijke LIST-uitvoer.
- **SFTP:** gestructureerde SFTP-v3-pakketten via de bestaande OpenSSH-transportlaag. Bestandsnamen komen niet uit opgemaakte `ls`-tekst. Strikte hostkeycontrole en niet-interactieve sleutel/agent-authenticatie blijven gelden; geen wachtwoordopslag.
- Maximaal 10.000 items, 4 MiB lijsttekst, SFTP-pakketten van 1 MiB en 120 seconden per lijsttaak. Namen moeten UTF-8 en ondubbelzinnig zijn; gemelde links, speciale bestanden en onbekende types zijn niet aanklikbaar.
- De lijst is geen momentopname: de server kan bestanden na het laden wijzigen. Upload is beschikbaar via F5 vanuit het lokale paneel, **Lokale selectie uploaden…** en de bestaande netwerkactie; recursieve mapdownloads staan hieronder. Ook recursieve mapupload is hieronder beschreven. Nog geen filesystem-mount of hervatting.
- FTPS-navigatie en downloads zijn getest met een eigen loopbackserver. SFTP-pakketverwerking is getest tegen de echte lokale `sftp-server`, inclusief Unicode/spaties, links, ontbrekende mappen, foutieve pakketten, annulering en gestopte subprocessen. Externe SSH-authenticatie/servers blijven afzonderlijk te verifiëren.
- SFTP-transfers weigeren ongeldige UTF-8 in lokale transportpaden; er is geen verliesgevende padconversie die naar een andere naam kan schrijven. Ongebruikte lokale namen blokkeren een lijst-/bladertaak niet.

## Extern bestandsvoorbeeld

Kies **Voorbeeld** naast een bestand in de externe browser. Dit opent de bestaande tekst-/UTF-16-/hex-/afbeeldingsviewer; er wordt niets uitgevoerd en geen bestand in het andere paneel geplaatst. Het bestand wordt wel volledig gedownload naar een private tijdelijke map, die na het lezen wordt opgeruimd. De titel toont de externe server en het pad. Tijdens laden is annuleren mogelijk; sluit eerst de viewer om verder te browsen.

- Alleen als gewoon bestand gemelde items met een bekende grootte van maximaal **32 MiB** krijgen een actieve previewknop. De bestaande viewerlimieten blijven gelden: tekst 256 KiB, hex 16 KiB, afbeeldingen maximaal 8192×8192/128 MiB gedecodeerd.
- Voor én na de download wordt de metadata van het gekozen bestand opnieuw vergeleken: naam, type, grootte en beschikbare wijzigings-/identiteitsvelden. Onverwante wijzigingen in de map blokkeren het voorbeeld niet.
- De download moet exact de opgegeven grootte hebben en gebruikt de bestaande child-only schrijflimiet (technische ondergrens 4 MiB). Verkeerde/gewijzigde metadata, afgebroken overdracht of een decodeerfout opent geen viewer. De externe tijdslimiet geldt per opdracht; inventarisatie/download/hercontrole zijn afzonderlijke opdrachten.
- Dit is **geen inhoudssnapshot of remote checksum**: wijzigingen met dezelfde gerapporteerde metadata kunnen onopgemerkt blijven. Servermetadata bepaalt welke types worden geweigerd.
- Tijdelijke previewdata is onversleuteld; opruimen is geen secure erase en verwijdert geen snapshots. De preview leest alleen van de externe server.
- Loopback-FTPS-tests dekken tekst, hex, PNG, daadwerkelijke achtergrondjob/virtuele titel, bronbehoud, onbekende/te grote items, annulering, stale metadata, wijziging tijdens RETR, foutieve grootte en afgebroken transfer. Externe SFTP-authenticatie/compatibiliteit is hiermee niet aangetoond.

## Externe map recursief downloaden

Kies **Download map …** in de externe browser. De optionele lokale naam wordt nu de naam van een **nieuwe map** in het andere lokale paneel. Eerst verschijnt alleen een plan met bron, doel, map-/bestandenaantallen en totale grootte. Kies **Dit plan toepassen…** en bevestig om werkelijk te downloaden.

- Het plan bevat maximaal 10.000 items, 64 niveaus en 8 MiB relatieve paden. Bestanden moeten een bekende grootte hebben: maximaal 512 MiB per bestand en 4 GiB totaal.
- Gemelde links, speciale/onbekende types en niet-ondersteunde SFTP-transfernamen worden geweigerd; niets wordt stilzwijgend overgeslagen. Bestaande lokale doelen worden niet samengevoegd of vervangen.
- De serverlijsten worden vóór de overdracht en vóór publicatie opnieuw vergeleken: namen, types, groottes en — indien beschikbaar — wijzigings-/identiteitsvelden. Iedere download moet exact de geplande grootte hebben.
- Downloads gaan eerst naar een tijdelijke map naast het doel. Pas na alle controles wordt de hele map exclusief gepubliceerd. Bij een fout of annulering vóór publicatie wordt de staging opgeruimd; reeds bestaande lokale data blijft staan.
- Elk downloadproces heeft een eigen schrijflimiet. Kleine bestanden hebben een technische ondergrens van 4 MiB voor procesuitvoer; een afwijkende downloadgrootte wordt alsnog geweigerd. De Vernier-processlimieten worden niet gewijzigd. De tijdslimiet van 120 seconden geldt per externe opdracht, niet voor de gehele boom.
- **Geen inhoudssnapshot, remote checksum of hervatting.** Wijzigingen met dezelfde gerapporteerde metadata kunnen onopgemerkt blijven; servermetadata is geen cryptografisch bewijs. Lege mappen worden meegenomen; remote rechten/ACLs worden niet hersteld.
- End-to-end getest via een eigen loopback-FTPS-server: vooraf alleen plannen, lege bestanden/mappen, doelbehoud, bronwijziging met gelijke grootte, geweigerde links, ontbrekende/te grote groottes, afgebroken overdracht, verkeerde downloadgrootte, annulering en staging-opruiming. De SFTP-protocolbouwstenen zijn lokaal getest; een complete mapdownload via externe SSH-authenticatie nog niet.

## Meerdere externe items downloaden

Vink meerdere bestanden en/of mappen aan in de externe browser, of kies **Alles zichtbaar selecteren**. F5 en **Download selectie…** starten een alleen-lezen plan voor precies deze hoofditems; geselecteerde mappen worden volledig recursief meegenomen. De lokale naam wordt de nieuwe gezamenlijke doelmap, standaard **selectie**. Daarna zijn **Dit plan toepassen…** en een aparte bevestiging nodig om werkelijk te downloaden.

- De doelmap ligt in het paneel tegenover de browser. Geen samenvoegen met bestaande lokale data, overschrijven of externe verwijdering. Eén geselecteerd bestand/map behoudt de bestaande afzonderlijke downloadroute.
- Naam, type, grootte en beschikbare wijzigings-/identiteitsvelden van de gekozen hoofditems moeten nog overeenkomen met de browserlijst. De volledige geselecteerde boom wordt vóór downloaden en vóór publicatie opnieuw gecontroleerd. Ontbrekende of gewijzigde gekozen leden vereisen vernieuwen en opnieuw plannen.
- Niet-geselecteerde hoofditems worden niet gedownload of doorlopen. Onverwante wijzigingen daaraan blokkeren de selectie niet. De hele bovenliggende lijst moet wel leesbaar en ondubbelzinnig blijven binnen de bestaande listinglimieten. Binnen gekozen submappen wordt niets stilzwijgend overgeslagen: gemelde links/onbekende types blokkeren de taak.
- Filterwijziging of nieuw laden wist de selectie. Een verborgen of ongeldige geselecteerde index wordt geweigerd; geen stille gedeeltelijke selectie. De bevestiging vermeldt het aantal hoofditems, maximaal tien namen en de volledige boomtotalen.
- De gezamenlijke selectie deelt de bestaande boomlimieten: 10.000 leden, 64 niveaus, 8 MiB relatieve namen, 512 MiB/bestand en 4 GiB inhoud. Alles gaat naar één tijdelijke map en wordt pas na alle controles gepubliceerd. Fouten of annulering vóór publicatie ruimen staging normaal op; geen secure erase, gegarandeerde crash-cleanup, inhoudssnapshot, checksum of hervatting.
- Getest met loopback-FTPS: gemengde selectie/lege mappen/Unicode/binaire inhoud, uitgesloten hoofditems, toegestane onverwante wijzigingen, stale selectie, dubbele/lege selectie, bescherming, bestaande doelen, annulering, verkeerde groottes, mutatie tijdens RETR, gedeeltelijke overdracht en cleanup. Echte F5-events op beide paneelkanten tonen eerst alleen een plan en daarna een bevestiging. Externe serverauthenticatie is hiermee niet aangetoond. Multiselect-uploads staan hieronder beschreven.

## Verbindingsprofielen

In **Gereedschappen → Netwerk** kun je maximaal 128 benoemde profielen toevoegen, kiezen en verwijderen. Ze bewaren protocol, server/SSH-alias, poort, extern pad, netrc-opt-in en eventueel het CA-pad — geen wachtwoord, lokale bestandsselectie of uploadopdracht. Een bestaande profielnaam wordt niet stilzwijgend vervangen. Profielkeuze zet de actie altijd terug naar **Lijst** en maakt nooit automatisch verbinding.

Profielen worden samen met de instellingen bewaard via **☰ → Instellingen bewaren** of bij normaal afsluiten. Ongeldige profielen en dubbele namen worden bij laden geweigerd zonder het bestaande bestand te overschrijven. Ook de uitvoer van instellingenopslag is begrensd op 1 MiB.

## Meerdere lokale bronnen uploaden

Selecteer meerdere gewone bestanden en/of mappen in het lokale paneel en gebruik F5 of **Lokale selectie uploaden…**. De optionele externe naam wordt één **nieuwe gezamenlijke map** onder de geopende externe map; standaard heet die **selectie**. Iedere geselecteerde bron behoudt daarin zijn eigen naam; mappen gaan volledig recursief mee, inclusief lege mappen. Eén afzonderlijk bestand/map behoudt de bestaande afzonderlijke route.

- Eerst een alleen-lezen plan met aantal bronnen, maximaal tien bronpaden, totaalaantal items/bytes en de nieuwe externe bestemming. **Dit plan toepassen…** vraagt daarna apart bevestiging. Er wordt niets automatisch geüpload of lokaal verwijderd.
- De gezamenlijke selectie gebruikt dezelfde inventarisatie, bronversies, SHA-256-controles, private snapshots, exclusieve mapaanmaak en servercontrole als de mapupload hieronder. Onverwante wijzigingen naast de geselecteerde bronnen veranderen het plan niet. Gewijzigde geselecteerde bronnen worden vóór upload geweigerd; wijzigingen ná de gecontroleerde snapshot veranderen die snapshot niet.
- Gezamenlijke grenzen: 10.000 items inclusief de gezamenlijke doelwortel, 8 MiB relatieve namen, 64 niveaus inclusief geselecteerde mapnamen, 512 MiB/bestand en 4 GiB inhoud. Dubbele namen, case-ambiguïteit, overlappende bronnen, links, speciale bestanden en ongeldige UTF-8 worden geweigerd. Dezelfde beperkingen voor SFTP-transfernamen gelden.
- Geen samenvoegen met een bestaande externe doelmap. De nieuwe map wordt echter direct zichtbaar tijdens uitvoering: fouten of annulering kunnen voltooide bestanden, submappen en tijdelijke `.part`-bestanden achterlaten. De foutmelding noemt de onvolledige/onzekere uitkomst; geen automatische cleanup, rollback of hervatting.
- Getest met loopback-FTPS: gemengde selectie, Unicode/binaire inhoud en lege mappen, bronbehoud, stale bronnen, annulering, bestaande/laat aangemaakte doelen en renamefouten met achterblijvende part-bestanden. Echte F5-events op beide paneelkanten bevestigen het plan- en bevestigingspad. Lokale tests dekken hashes, overlap, dubbele namen, links, grootte-/selectielimieten en genegeerde onverwante wijzigingen. Externe authenticatie/compatibiliteit blijft afzonderlijk te verifiëren.

## Lokale map recursief uploaden

Open de externe browser, selecteer **één lokale map** in het tegenoverliggende paneel en kies **Lokale selectie uploaden…** (of F5 vanuit het lokale paneel). De optionele externe naam wordt een nieuwe submap van de huidige externe map; leeg gebruikt de lokale mapnaam. Eerst verschijnt een alleen-lezen plan. **Dit plan toepassen…** vraagt daarna bevestiging vóór externe wijzigingen.

- Het plan inventariseert relatieve namen, types, groottes, lokale bestandsversies en SHA-256. Maximaal 10.000 items inclusief wortel, 8 MiB namen, 64 niveaus, 512 MiB per bestand en 4 GiB inhoud. Links, speciale bestanden, onveilige namen en hoofdletterconflicten worden geweigerd; SFTP-wildcardnamen niet ondersteund.
- Na bevestiging wordt de bron opnieuw gecontroleerd en een private lokale kopie gemaakt met begrensde reads, versiestempels en hashcontrole. Daarna volgt opnieuw bron-/doelcontrole. Dit voorkomt upload van een gewijzigd bevestigd plan, maar is geen universele atomische snapshot bij gelijktijdige externe wijzigingen.
- De eerste externe mutatie is een **exclusieve nieuwe mapaanmaak**: SFTP `mkdir` of FTP(S) `MKD`. Bestaande doelen worden geweigerd, niet samengevoegd. Een server moet die protocolsemantiek respecteren.
- Submappen worden nieuw aangemaakt; bestanden gebruiken de bestaande individuele staging-upload en rename. Tot slot worden alle nieuwe mappen opnieuw gelijst en namen, types en bestandsgroottes met het plan vergeleken. Dit is **geen remote inhoudschecksum** en beschermt niet tegen alle gelijktijdige schrijvers of afwijkend servergedrag binnen de nieuwe map.
- **De boom wordt niet als geheel atomisch gepubliceerd.** De nieuwe map is meteen zichtbaar en kan na een fout/annulering gedeeltelijk gevuld achterblijven, met voltooide bestanden en/of `.part`-bestanden. Het rapport noemt de doelmap; de taakgeschiedenis toont recente stappen. Na verloren antwoorden kan de uitkomst onzeker zijn. Geen automatische verwijdering, rollback, retry of hervatting; controleer de server vóór een nieuwe poging.
- De oorspronkelijke lokale data blijft staan. Alleen bestandsinhoud en mapstructuur worden verstuurd; geen ACLs, resource forks, ownership of originele tijden. De private lokale kopie wordt opgeruimd, niet secure-erased. Er kan ongeveer 4 GiB plus één bestandskopie van maximaal 512 MiB extra lokale ruimte nodig zijn. De externe tijdslimiet geldt per opdracht.
- Getest met loopback-FTPS: plan/GUI-route zonder upload, geneste Unicode/spatienamen, lege bestanden/mappen, stale bron, annulering vooraf, bestaande/laat gecreëerde doelen, exclusieve aanmaakrace, gedeeltelijke upload bij geweigerde rename en afgekeurde metadata na upload. Lokale OpenSSH-sftp-server test `mkdir` met doelbehoud en put/rename. Lokale inventarisatie test links, FIFO, namen, groottebudget en begrensde checksums. Een complete boomupload via externe SFTP-authenticatie blijft te verifiëren.

## Netwerkveiligheid

Vernier gebruikt de bestaande `/usr/bin/sftp` en `/usr/bin/curl`; er wordt niets geïnstalleerd of automatisch verbonden.

- **SFTP:** `user@host` of SSH-configalias. Bestaande SSH-sleutel/agent en `known_hosts` zijn vereist. Onbekende hosts worden geweigerd; geen interactieve wachtwoord-/hostkeyprompts.
- **FTPS:** expliciete TLS over FTP; certificaat- en hostnaamcontrole blijven aan. Optioneel kun je een zelf vertrouwde CA-bundel kiezen (absoluut PEM-pad, maximaal 1 MiB); die wordt via een gecontroleerde tijdelijke momentopname gelezen. Dit wijzigt de macOS-sleutelhanger of systeemtrust niet.
- **FTP:** onversleuteld; alleen bewust gebruiken op een vertrouwd netwerk.
- **Poort:** optioneel 1–65535; leeg gebruikt de protocolstandaard of SSH-configuratie.
- FTP(S) gebruikt standaard anonieme toegang. Alleen als je **Gebruik mijn ~/.netrc** aanvinkt wordt dat bestand gebruikt; succesvolle authenticatie hangt af van de gegevens daarin en de server. Vernier schrijft geen wachtwoorden/configuratie voor je.
- Download: nieuw lokaal bestand in het andere paneel, via tijdelijke download, nooit overschrijven.
- Upload: geselecteerd gewoon bestand; eerst een gecontroleerde lokale momentopname (vereist extra schijfruimte), daarna upload naar een onvoorspelbare `.vernier-upload-….part`-naam naast het einddoel. Alleen na een geslaagde overdracht volgt hernoemen. SFTP gebruikt batch `put`/ `rename`; FTP(S) gebruikt post-transfer `RNFR`/`RNTO`.
- **Publicatie kan het bestaande externe doel vervangen.** Serverrechten bepalen de toegang tot staging en het nieuwe doel; bestaande doelrechten/ACLs worden niet behouden. Een tijdelijke naam is geen toegangsbeveiliging. Of hernoemen atomisch is en vervangen wordt ondersteund, hangt van de server af; geen universele atomiciteitsgarantie of remote checksumverificatie.
- Bij fout/annulering blijft mogelijk een gedeeltelijk stagingbestand op de server staan. Het rapport noemt staging en einddoel. Na een verloren antwoord tijdens hernoemen kan publicatie al gebeurd zijn: controleer beide paden, niet blind opnieuw uploaden. Geen automatische externe verwijdering, rollback of hervatting. De lokale momentopname wordt opgeruimd.
- Loopbacktests bewijzen behoud van het bestaande einddoel bij afgebroken FTPS-upload en geweigerde rename; de complete stagingkopie blijft bij geweigerde publicatie beschikbaar. Een FTP-bronwijziging na het maken van de momentopname wijzigt de geüploade inhoud niet. Dezelfde SFTP-batch is getest tegen de lokale sftp-server, inclusief falende put zonder publicatie.
- Tijdslimiet: 120 seconden per externe taak. Netwerktransfers zijn geen remote bestandspanelen.
- Lokale SFTP-transporttest en FTP-upload/download/lijst via systeem-curl zijn geslaagd, ook met binaire data, speciale tekens in bestandsnamen en absolute serverpaden buiten de loginmap. Een onderbroken FTP-download wordt niet gepubliceerd; een FTPS-server die TLS weigert krijgt geen stille terugval naar FTP. Ook succesvolle lokale FTPS-upload/download/lijst over versleutelde controle- én datakanalen zijn getest, met een tijdelijke eigen CA. Onbekende CA's en verkeerde certificaathostnamen worden geweigerd. Externe servers en externe SFTP-authenticatie blijven nog apart te verifiëren.

## Plugins

In Gereedschappen → Plugins kun je **Native metadata-voorbeeldplugin** kiezen, vertrouwen bevestigen en uitvoeren. Gebruik **Registreren** om een pad op te slaan.

API v1:
- Absolute executable/script, zonder shell-commandostring.
- `argv[1]`: het geselecteerde absolute pad.
- Omgeving: `VERNIER_PLUGIN_API=1`.
- Resultaat: UTF-8-tekst op stdout; niet-nul exitcode betekent fout.
- Maximaal 120 seconden en 4 MiB tekstuitvoer.
- De standaardvoorbeeldplugin is Vernier zelf in een aparte, alleen-metadatamodus; hiervoor is geen Python nodig. `plugins/file_info.py` blijft een aanvullend Python-voorbeeld.

**Alleen vertrouwde plugins gebruiken.** Standaard wordt een macOS-sandbox toegepast: geselecteerde gegevens en expliciete systeemruntimes lezen, algemene bestandsmetadata opvragen, geen netwerk en geen directe bestandswijzigingen. Een integratietest controleert de echte native voorbeeldplugin, lezen buiten de selectie, schrijven binnen/buiten de selectie en een geweigerde loopbackverbinding. Dit is geen garantie tegen iedere vorm van misbruik of resource-uitputting. Programma's die caches schrijven of andere runtimes nodig hebben kunnen worden geweigerd; er is geen stille onbeperkte fallback. Sommige Apple Python-launchers hebben bijvoorbeeld schrijftoegang nodig.

Je kunt de beperking expliciet uitzetten voor een vertrouwde plugin. **Dan gelden volledige gebruikersrechten en niet de interne bescherming van analysebestanden.** De bevestiging vermeldt deze keuze. Deze interface is **niet compatibel met Windows Total Commander-plugins**. Vernier installeert/downloadt geen plugins en voert ze nooit automatisch uit.

## Instellingen

Tabs, paneelopties, favorieten, verbindingsprofielen en pluginregistraties worden atomisch bewaard bij afsluiten of via **☰ → Instellingen bewaren**:

```text
~/Library/Application Support/Vernier/settings.json
```

Selecties, wachtwoorden en netwerkcredentials worden niet opgeslagen. Een onleesbaar/ongeldig instellingenbestand wordt niet stilzwijgend overschreven.

## Bouwen en testen

Uitvoeren in de hoofdmap:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --locked
cargo test --locked -- --ignored
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
sh build-app.sh
./dist/Vernier.app/Contents/MacOS/Vernier --smoke-test
```

De optionele tests verwerken uitsluitend eigen fixtures: twee native prullenmandtests en een EXDEV-test die een tijdelijk eigen APFS-schijfimage maakt, niet-zichtbaar mount, gebruikt en ontkoppelt. Geen gebruikersvolume wordt gewijzigd. Bij een ontkoppelfout blijft het eigen image bewaard en wordt het pad gemeld. Bestaande prullenmanditems worden niet geraakt. De SFTP-test gebruikt een lokale `sftp-server` zonder netwerk of authenticatie. De FTP/FTPS-tests binden uitsluitend aan `127.0.0.1` op vrije poorten en gebruiken geen gebruikerscredentials, proxy of externe server. De FTPS-fixture gebruikt de aanwezige Python-standaardbibliotheek en OpenSSL voor tijdelijke certificaten; geen systeemtrustwijziging. Een afzonderlijk subprocess met een eigen bestandslimiet test schrijffouten zonder een schijf te vullen of het hoofdproces te beperken.

`Cargo.lock` legt dependencyversies vast. GUI: egui/eframe met Glow/AccessKit, geen Electron. Standaard Rust voor logica; `tempfile`, `serde/json`, `sha2`, `zip`, `image`, `trash`, de begrensde Rust-`regex`-engine en macOS-API's waar nodig. De GUI-smoketest controleert echt openen/renderen, niet alle interacties met alle bestandssystemen.

Zie [FEATURES.md](FEATURES.md) voor de afzonderlijke verificatiegrenzen. EXDEV is getest tussen het lokale bestandssysteem en een afzonderlijk gemount APFS-image, inclusief bronbehoud bij vooraf annuleren/onbeschrijfbaar doel. Dit is geen test van alle fysieke externe schijven of storingen tijdens iedere denkbare systeemaanroep. Deze versie is nog geen vervanging voor een gevalideerde backup-tool.

## Ondertekende distributie (expliciet starten)

`package-app.sh` bouwt een aparte distributiekopie, ondertekent met hardened runtime, vraagt notarisation aan, controleert `Accepted`, stapelt het ticket en controleert Gatekeeper. Pas daarna verschijnt atomisch `dist/Vernier-notarized.zip`; een bestaand pakket wordt nooit overschreven. De gewone ontwikkelbundle blijft ad-hoc ondertekend.

```sh
DEVELOPER_ID_APPLICATION='Developer ID Application: Jouw naam (TEAMID)' \
NOTARY_PROFILE='bestaand-keychain-profiel' sh package-app.sh
```

Dit vereist een al aanwezige Developer ID Application-identiteit en een reeds ingesteld `notarytool`-Keychainprofiel. Het script installeert geen certificaten en wijzigt geen systeemtrust. **De echte ondertekening/notarisation is nog niet uitgevoerd of bewezen:** de vereiste identiteit en het profiel zijn niet aangeleverd. Controleer vóór publieke distributie ook licentie-/attributieverplichtingen en praktische ondersteuning op de doel-macOS-versies.

## Bronindeling

- `main.rs`: app, bevestigingen, workers, voortgang en resultaatvensters.
- `checksums.rs`: beveiligde SHA-256-lijstimport, export en verificatie.
- `tar_archive.rs`: gedeelde begrensde TAR/TAR.GZ-validatie, boommetadata, volledige/selectieve staged extractie en previews.
- `seven_archive.rs`: begrensde 7z-lezer en LZMA2-writer via private/anonieme TAR-staging; volledige verificatie vóór nieuwe publicatie.
- `archive.rs`: ZIP/TAR/7z-browsers, geneste snapshots, selectie/previews en bevestigde bewerkingsaanvragen.
- `archive_edit.rs`: ZIP/TAR/TAR.GZ/TGZ/7z hernoemen/weglaten/omzetten als nieuwe kopie, met volledige validatie en no-clobber-publicatie.
- `remote_browser.rs`: gestructureerde externe lijsten, navigatie en bevestigde downloads.
- `remote_tree.rs`: begrensde boomplannen, metadatahercontrole en volledige staging/publicatie van mapdownloads.
- `archive_relay.rs`: extern/archief→archiefkopie, behoud van bronmomentopname, manifestcontrole en encryptieherkomst.
- `remote_relay.rs`: extern/archief→extern via private behouden download-/extractiemomentopname en afzonderlijk bevestigd uploadplan.
- `remote_upload.rs`: begrensde lokale/hashplannen, private snapshot, nieuwe externe boom en eindcontrole van remote metadata.
- `sftp.rs`: begrensde SFTP-v3-directorypakketten via OpenSSH, niet-blokkerende pipes en procesopruiming.
- `editor.rs`: UTF-8-editor, externe-wijzigingscontrole, atomisch opslaan en sluitwaarschuwing.
- `recovery.rs`: optionele private achtergrondherstelkopieën en niet-overschrijvend herstel.
- `ftp_test.rs` / `tests/ftps_fixture.py`: lokale FTP/FTPS-integratietests zonder extra testpackages.
- `search.rs`: begrensde naam-/inhoudsregex, wildcards, groottefilters en UTC-datums.
- `panel.rs`: selectie, tabs, asynchrone mapinventarisatie, navigatie, filter/sortering.
- `files.rs`: gedeelde padvalidatie, beschermde bestanden, native rename.
- `operations.rs`: recursieve taken, metadata, checksums, conflictbeleid en hernoemplannen.
- `sync.rs`: selecteerbare update-/spiegel-/tweerichtingsplannen en stale-plancontrole.
- `tools.rs`: ZIP, viewers, tekstmomentopnames/diff/merge, netwerk en native procesuitvoering.
- `sandbox.rs` / `tests/plugin_cli.rs`: beperkte pluginuitvoering en echte executable-integratietest.
- `work.rs`: gereedschapstaken en resultaten.
- `toolbox.rs`: gereedschappenvenster.
- `update.rs`: dagelijkse updatemelding via de nieuwste GitHub Release.
- `settings.rs`: atomische JSON-opslag.

## Relatie tot de REA-analyse

Statisch geobserveerd in `TOTALCMD64.EXE` (SHA-256 `3c3858615480ac9f572f80711ab8b040e11442a1063e580a4800456043ca7836`):

- Entrypoint `0x41A7F0` roept `0x419960` aan.
- Deze routine roept onder andere `0x404020` aan, met applicatiespecifieke opstartlogica en verwijzingen naar `Total Commander`, `11.58`, `FontQuality`, `FontQualityMenu`, `DpiPerScreen`.
- `0x4874C0` is een wrapper rond `GetPrivateProfileIntA`; `0x485D30` bereidt de INI-bestandsnaam voor. De precieze bestandsselectie is nog niet onderzocht.
- Hopper-pseudocode bevat type-/segmentfouten: onder andere `void` waar de assembly een retourwaarde behoudt, en verlies van de GS-segmentcontext. Daarom is die pseudocode niet letterlijk vertaald.

Bewijs-ID's:
- `ev_00661d3ffa686832cd1b1124a8529f5ef5a13c7169f5fa9261c09286a0e22253`
- `ev_7847e52a370026759180cd8a57888e9bde4c21f9883a689844939e1e714e5580`
- `ev_555d577948a123554877c29d095fadef71febbff1e1be460c7397799366cdb7f`

Vernier implementeert bestandsbeheer met macOS/Rust-API's, niet de nog onvoldoende onderzochte Total Commander-kopieerlogica of INI-selectie. De functies van Vernier 0.5 zijn zelfstandige implementaties, niet nieuw uit de EXE gedecompileerde routines. Functionele gelijkheid met Total Commander is **niet aangetoond**. De Windows-EXE is niet uitgevoerd of gewijzigd.

De REA–Hopper-koppeling heeft succesvol geantwoord na ongeveer 50 seconden initialisatie. De GUI-melding `Executing Python Script…` bleef zichtbaar bij de actieve REA-bridge; dat bleek op zichzelf geen vastloper. De precieze oorzaak van de eerste time-out is niet definitief vastgesteld.

