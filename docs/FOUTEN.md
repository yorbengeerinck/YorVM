# Foutenlogboek YorVM

Elke fout die we tegenkomen, met symptoom, oorzaak, gevolg, oplossing en de
les die we ook elders toepassen. Nieuwe fouten komen onderaan, met datum.
Doel: dezelfde fout nooit twee keer maken, en bij nieuwe onderdelen vooraf
weten waar het mis kan gaan.

## Algemene lessen (uit alle fouten hieronder)

1. **Nooit een foutmelding weggooien.** Als een poging mislukt en we een
   volgende proberen, bewaren we de uitvoer van de eerste (zie F19). Een
   terugval zonder reden is een raadsel; met reden is het een taak.
2. **Een controle moet hetzelfde doen als het echte gebruik.** Een
   "werkt het?"-test met andere argumenten dan de echte start geeft valse
   uitslagen (F17).
3. **Testen in lagen, van kaal naar volledig.** Eerst QEMU zonder iets, dan
   met machine, dan met firmware, dan met elk apparaat apart. Zo wijst de
   eerste test die faalt meteen de oorzaak aan (F16, F20).
4. **Vergelijken met een referentie.** Faalt onze build, test dan de
   officiele build met dezelfde opdracht. Faalt die ook, dan ligt het niet
   aan ons (F16).
5. **Windows is niet Linux.** Werkmap, hoofdletters in paden, regeleinden,
   symlinks, processen die niet stoppen, virusscanners: elk onderdeel dat op
   Windows draait, controleren we op deze punten.
6. **Een tijdelijke fout eerst opnieuw proberen, met minder druk.** Een
   compiler die crasht op code die eerder wel lukte, is geen fout in de code
   (F23).
7. **Native eerst.** Elke val naar emulatie (TCG) is een fout die we
   oplossen, geen eindtoestand (zie FEATURES.md, golf 3 en 4).

---

## F01. Patch twee keer toegepast

- **Symptoom:** `git am` meldt "already exists in working directory".
- **Oorzaak:** dezelfde patch werd een tweede keer toegepast.
- **Gevolg:** git am blijft halverwege staan; volgende commando's falen.
- **Oplossing:** `git am --skip` (of `git am --abort`).
- **Les:** voor het toepassen eerst `git log --oneline -3` bekijken; bij het
  aanleveren van een patch controleren met `git apply --check`.

## F02. usbredir ontbreekt in MSYS2 MINGW64

- **Symptoom:** CI-fout "target not found: mingw-w64-x86_64-usbredir".
- **Oorzaak:** MSYS2 bouwt nieuwe pakketten alleen nog voor UCRT64 en
  CLANG-omgevingen; MINGW64 loopt achter.
- **Gevolg:** geen usbredirect in de Windows-bundel, dus geen USB-doorgifte.
- **Oplossing:** UCRT64 gebruiken (`mingw-w64-ucrt-x86_64-...`, paden
  `/ucrt64`).
- **Les:** voor Windows x64 altijd UCRT64, voor ARM64 CLANGARM64. Nieuwe
  MSYS2-afhankelijkheden eerst opzoeken in de pakketlijst van die omgeving.

## F03. Nieuwe clippy-waarschuwing breekt CI

- **Symptoom:** clippy `chunks_exact_to_as_chunks` in unattend.rs.
- **Oorzaak:** een nieuwere Rust-versie op CI kent een nieuwe lint; CI zet
  waarschuwingen om in fouten.
- **Gevolg:** de build faalt zonder dat er iets kapot is.
- **Oplossing:** `as_chunks::<2>()` gebruiken.
- **Les:** lokaal met dezelfde toolchain als CI controleren
  (`cargo clippy --all-targets`) voor elke push.

## F04. Workflows draaien niet op een zijtak

- **Symptoom:** na een push naar `golf-2` gebeurt er niets op GitHub.
- **Oorzaak:** de workflows reageren alleen op main, pull requests,
  handmatig starten en `v*`-tags.
- **Gevolg:** het lijkt alsof CI stuk is.
- **Oplossing:** een pull request openen of handmatig starten.
- **Les:** bij twijfel eerst de `on:`-regels van de workflow lezen.

## F05. libtpms: tag en commit verschillen

- **Symptoom:** controle van de bron faalt: de hash van tag v0.10.2 klopt
  niet.
- **Oorzaak:** een geannoteerde tag is een eigen object (92ce03...) met een
  andere hash dan de commit waar hij naar wijst (03ff2481...).
- **Gevolg:** de build stopt, terecht, want de bron lijkt niet te kloppen.
- **Oplossing:** controleren op de commit (`git rev-parse tag^{commit}`).
- **Les:** bij het vastpinnen van bronnen altijd de commit-hash gebruiken,
  nooit die van de tag.

## F06. pod2man ontbreekt bij het bouwen van libtpms

- **Symptoom:** `make install` faalt op het maken van man-pagina's.
- **Oorzaak:** de MSYS2-omgeving heeft geen pod2man; de man-pagina's zitten
  in het standaarddoel.
- **Gevolg:** geen libtpms, dus geen TPM.
- **Oplossing:** alleen `make -C src` en `make -C include install`.
- **Les:** alleen bouwen wat we nodig hebben; documentatie overslaan in
  bundel-builds.

## F07. .gitignore negeerde patches/qemu

- **Symptoom:** CI vindt `patches/qemu/0001-...patch` niet.
- **Oorzaak:** de regel `qemu/` in .gitignore negeert elke map die `qemu`
  heet, ook `patches/qemu`.
- **Gevolg:** de patch werd nooit gecommit; de TPM-build faalde.
- **Oplossing:** de regel verankeren: `app/src-tauri/qemu/`.
- **Les:** ignore-regels altijd met volledig pad; na een nieuwe map
  controleren met `git status --ignored` of `git check-ignore -v`.

## F08. GitHub Actions-minuten op

- **Symptoom:** jobs starten niet: "spending limit needs to be increased".
- **Oorzaak:** privé-repo; Windows-minuten tellen dubbel, macOS tienvoudig.
- **Gevolg:** geen CI en geen releases.
- **Oplossing:** lokaal bouwen; voorstel voor zuinigere workflows (macOS
  alleen bij een release, TPM-QEMU-build cachen). Nog niet goedgekeurd.
- **Les:** dure jobs (macOS, QEMU bouwen) alleen bij een release of
  handmatig; resultaten cachen.

## F09. PKGBUILD kreeg Windows-regeleinden

- **Symptoom:** makepkg faalt met vreemde fouten in het PKGBUILD.
- **Oorzaak:** Python onder MSYS2 schrijft standaard CRLF.
- **Gevolg:** bash leest `\r` mee in elke regel.
- **Oplossing:** `open(..., newline="\n")` en de checkout herstellen met
  `git reset --hard`.
- **Les:** elk script dat op Windows bestanden schrijft voor bash, make of
  git: regeleinden expliciet op LF zetten.

## F10. curl vertrouwt het certificaat niet (MSYS2)

- **Symptoom:** "unable to get local issuer certificate" bij het
  downloaden van de QEMU-broncode.
- **Oorzaak:** de CA-lijst van MSYS2 kent het certificaat niet dat een
  virusscanner of proxy op de laptop ertussen zet.
- **Gevolg:** de build stopt bij de download.
- **Oplossing:** terugvallen op PowerShell `Invoke-WebRequest` (gebruikt de
  Windows-certificaten) en altijd de sha256 controleren; Rust-crates vooraf
  ophalen met Windows-cargo.
- **Les:** downloads in buildscripts altijd met een terugval en altijd met
  een vaste hash; nooit TLS-controle uitzetten.

## F11. Symlinks maken mag niet (WinError 1314)

- **Symptoom:** het uitpakken of bouwen faalt op een symlink.
- **Oorzaak:** Windows staat symlinks alleen toe met beheerdersrechten of in
  ontwikkelaarsmodus.
- **Gevolg:** de QEMU-build stopt.
- **Oplossing:** ontwikkelaarsmodus aanzetten.
- **Les:** in de build-documentatie vermelden; buildscripts vooraf laten
  controleren of symlinks lukken en anders duidelijk melden waarom.

## F12. QEMU-testhulp gebruikt kill/SIGKILL

- **Symptoom:** compileerfout in `tests/qtest/tpm-util.c` op Windows.
- **Oorzaak:** onze TPM-patch raakte code die POSIX-signalen gebruikt; die
  bestaan niet op Windows.
- **Gevolg:** de QEMU-build faalt.
- **Oplossing:** een `#ifdef _WIN32`-tak met `TerminateProcess`.
- **Les:** elke patch op QEMU op alle drie de systemen compileren, ook de
  tests die meegebouwd worden.

## F13. Installer kan yorvm.exe niet overschrijven

- **Symptoom:** "Error opening file for writing yorvm.exe".
- **Oorzaak:** de oude YorVM (of een QEMU-proces ervan) draaide nog.
- **Gevolg:** installatie half af.
- **Oplossing:** eerst `Stop-Process` op yorvm, qemu-system-*, yorvm-tpm,
  usbredirect.
- **Les:** de installer moet zelf een draaiende YorVM afsluiten.
- **Opgelost op 11 november 2026 (de waarschuwing is bevestigd op Windows op 11
  november 2026, de rest nog niet):** het
  Tauri-sjabloon sluit `yorvm.exe` zelf al af, maar niet de onderdelen die
  YorVM zelf start (QEMU, yorvm-tpm, usbredirect) en die bestanden in de
  programmamap vasthouden. `app/src-tauri/windows/hooks.nsh` sluit die nu af,
  bij installeren én verwijderen. Draait er nog een VM, dan vraagt de installer
  eerst (hard afsluiten is als de stroom laten uitvallen); zonder scherm (stil
  of passief, zoals de updater) stopt hij liever dan een VM af te kappen. Getest:
  het script compileert met NSIS 3.09 in een proefinstaller. Niet uitgevoerd
  (Wine start hier geen 32-bits NSIS), dus bevestigen met een echte
  herinstallatie, ook met een draaiende VM.

## F14. Diagnosescript met paden met spaties

- **Symptoom:** QEMU kreeg kapotte argumenten; tests faalden zonder reden.
- **Oorzaak:** paden onder `C:\Program Files` niet tussen aanhalingstekens,
  en `$args` gebruikt als eigen variabele (in PowerShell een ingebouwde).
- **Gevolg:** valse uitslagen in de diagnose.
- **Oplossing:** elk argument met spaties quoten; variabele hernoemd.
- **Les:** in PowerShell nooit `$args`, `$input`, `$error` als eigen naam;
  argumenten voor `Start-Process` altijd zelf quoten.

## F15. VNC: "Could not open 'en-us': Permission denied"

- **Symptoom:** QEMU met `-vnc` start niet.
- **Oorzaak:** QEMU zoekt een keymap eerst als los bestand in de werkmap.
  Een PowerShell als beheerder start in `C:\Windows\System32`, en daar staat
  een map `en-US`. Windows maakt geen onderscheid in hoofdletters, dus QEMU
  probeert die map als bestand te openen.
- **Gevolg:** geen scherm in de app.
- **Oplossing:** QEMU start altijd in de map van de VM (`current_dir`).
- **Les:** elk extern programma dat we starten krijgt een vaste werkmap.
  Nooit afhangen van de werkmap van de gebruiker.

## F16. TCG crasht meteen (0xC0000409)

- **Symptoom:** elke VM zonder WHPX stopt meteen, zonder melding. Ook de
  officiele MSYS2-QEMU.
- **Oorzaak:** TCG springt uit gegenereerde code terug met `longjmp`. De
  `longjmp` van de Windows-runtime (ucrtbase) breekt het proces af
  (`int 0x29`, fast fail) bij een sprong uit code zonder unwind-info. Gezien
  op Windows 11 build 26300.
- **Gevolg:** geen emulatie; ARM-VM's op een x64-pc en pc's zonder WHPX
  konden niets starten.
- **Oplossing:** QEMU-patch 0002: eigen `setjmp`/`longjmp` in assembly voor
  Windows x64, zonder stack-afwikkeling (zoals QEMU op ARM al deed).
- **Les:** systeemfuncties van Windows kunnen per build strenger worden.
  Bij een crash zonder melding: gdb gebruiken (MSYS2) voor een backtrace,
  en de volledige uitvoer bewaren (zie F25).

## F17. WHPX-controle gaf een valse uitslag

- **Symptoom:** de app meldt "WHPX aangezet maar nog niet actief", terwijl
  WHPX werkt.
- **Oorzaak:** de controle startte QEMU met `-machine none`. WHPX op x86
  vereist een x86-machine; QEMU crasht dan op een interne controle.
- **Gevolg:** verkeerde raad aan de gebruiker (herstarten).
- **Oplossing:** controle met de echte machine (q35/virt), gepauzeerd
  (`-S`).
- **Les:** zie algemene les 2.

## F18. Secure Boot werkt niet met WHPX

- **Symptoom:** "System Management Mode not supported by this hypervisor".
- **Oorzaak:** de Secure Boot-firmware van QEMU vereist SMM; WHPX heeft
  geen SMM.
- **Gevolg:** elke Windows 11-VM met Secure Boot viel terug op TCG.
- **Oplossing:** op WHPX gewone UEFI; het Windows 11-antwoordbestand slaat
  de Secure Boot-controle over. TPM blijft actief.
- **Les:** per hypervisor nagaan welke functies ontbreken (SMM, nested,
  bepaalde apparaten). Open taak: OVMF met Secure Boot zonder SMM.

## F19. Reden van de terugval naar TCG ging verloren

- **Symptoom:** de Zelftest meldde alleen "draait met tcg in plaats van
  whpx".
- **Oorzaak:** de TCG-poging overschreef `qemu.log` van de WHPX-poging.
- **Gevolg:** de echte fout was onzichtbaar; we zochten op de verkeerde
  plek.
- **Oplossing:** log per poging bewaren (`qemu-whpx.log`) en de reden tonen
  in de app en de Zelftest.
- **Les:** zie algemene les 1.

## F20. WHPX crasht op de TPM ("failed to unmap GPA range")

- **Symptoom:** met `-device tpm-tis` en WHPX stopt QEMU meteen.
- **Oorzaak:** het PPI-geheugen van de TPM is 0x400 bytes, kleiner dan een
  pagina. WHPX kan het niet koppelen en probeerde het dan te ontkoppelen,
  terwijl het nooit gekoppeld was. Windows weigert; QEMU roept abort().
- **Gevolg:** elke VM met TPM (dus elke Windows 11-VM) viel terug op TCG.
- **Oplossing:** QEMU-patch 0003: niet-uitgelijnde secties overslaan; QEMU
  emuleert die toegangen, zoals bij KVM.
- **Les:** apparaten met kleine geheugenblokken (PPI, ROM's, MMIO-vensters)
  apart testen per hypervisor. Patch upstream aanbieden.

## F21. Tientallen yorvm.exe die niet te stoppen zijn

- **Symptoom:** 14 tot 15 processen "YorVM" met 0,1 tot 2 MB, geen venster;
  `Stop-Process -Force` helpt niet.
- **Oorzaak:** herhaald klikken (gestart door explorer.exe) terwijl de
  eerste start bleef hangen; de processen zaten vast in een aanroep naar een
  driver (net na het installeren van drivers, met WHPX nog niet actief).
  Zo'n proces stopt pas als die aanroep terugkomt.
- **Gevolg:** geheugen en handles vast tot een herstart.
- **Oplossing:** herstart; plus `tauri-plugin-single-instance`, zodat een
  tweede klik het bestaande venster toont.
- **Les:** elke app maar één keer laten draaien; na het installeren van
  drivers een herstart aanraden. Bij processen die niet stoppen: herstarten
  in plaats van blijven proberen.

## F22. Build lijkt te hangen

- **Symptoom:** cargo staat lang stil bij webview2-com-sys, tao en het
  buildscript van tauri.
- **Oorzaak:** een nieuwe afhankelijkheid veranderde de features van
  gedeelde crates, waardoor veel opnieuw gebouwd werd; dit zijn de zwaarste
  crates. Norton scant elk nieuw bestand.
- **Gevolg:** het lijkt vast, maar het werkt.
- **Oplossing:** wachten; in Taakbeheer controleren of rustc CPU gebruikt.
- **Les:** rustc op 0% CPU betekent vast, anders bezig. Overweeg een
  Norton-uitzondering voor `target`.

## F23. GCC crasht tijdens de QEMU-build

- **Symptoom:** "internal compiler error: Segmentation fault" in
  `tcg/tcg-op-gvec.c`.
- **Oorzaak:** tijdelijke crash van de compiler (geheugendruk met 16
  gelijktijdige compilaties, of verstoring door een virusscanner). Dezelfde
  code compileerde eerder wel.
- **Gevolg:** build na ongeveer 1500 van de 4346 stappen gestopt.
- **Oplossing:** opnieuw met `MAKEFLAGS=-j8`. Lukte.
- **Les:** zie algemene les 6.

## F24. Diagnose-uitvoer onleesbaar (spaties tussen elke letter)

- **Symptoom:** het tekstbestand van de diagnose toont "= =   1 .   O n z e".
- **Oorzaak:** `Tee-Object -Append` schrijft in Windows PowerShell 5.1
  UTF-16, het eerste deel was UTF-8.
- **Gevolg:** moeilijk te lezen en te doorzoeken.
- **Oplossing:** `Add-Content -Encoding UTF8` plus `Write-Host`.
- **Les:** in scripts voor PowerShell 5.1 altijd expliciet `-Encoding UTF8`.

## F25. Backtrace van gdb weggevallen

- **Symptoom:** de diagnose toonde alleen een lijst DLL's, geen backtrace.
- **Oorzaak:** het script toonde alleen de laatste 40 regels; de backtrace
  stond ervoor.
- **Gevolg:** een extra ronde met de gebruiker.
- **Oplossing:** het volledige bestand gebruiken.
- **Les:** volledige uitvoer bewaren in een bestand; alleen in het overzicht
  inkorten. Het belangrijkste (backtrace) eerst laten afdrukken.

## F26. macOS-build: hdiutil "Resource busy"

- **Symptoom:** de DMG-stap faalt soms op CI.
- **Oorzaak:** macOS houdt het schijfkopie-volume nog vast (Spotlight of
  een vorige mount).
- **Gevolg:** release-job faalt willekeurig.
- **Oplossing:** voorgesteld: opnieuw proberen met korte pauze (wacht op
  goedkeuring, want het raakt de workflows).
- **Les:** stappen die afhangen van het besturingssysteem met een
  herhaalpoging uitvoeren.

## F27. Lege uitvoer bij omleiden of verouderde mapweergave

- **Symptoom:** `gh ... > bestand` gaf een leeg bestand; een mapweergave
  via de koppeling toonde oude bestanden.
- **Oorzaak:** gh schrijft sommige uitvoer naar stderr; de gekoppelde map
  ververst niet altijd meteen.
- **Gevolg:** verwarring over wat er echt is.
- **Oplossing:** `2>&1` mee omleiden; bij twijfel de uitvoer laten plakken
  of het bestand opnieuw lezen.
- **Les:** bij omleiden altijd ook stderr meenemen.

## F28. Commando dubbel geplakt

- **Symptoom:** "A parameter cannot be found that matches parameter name
  'ForceGet-Process'".
- **Oorzaak:** twee keer hetzelfde commando zonder scheiding geplakt.
- **Gevolg:** niets gestopt; installatie faalde daarna.
- **Oplossing:** opnieuw één keer uitvoeren.
- **Les:** commando's voor de gebruiker kort en per regel houden.

## F29. Windows Setup sloeg de Secure Boot-controle niet over (2026-11-08)

- **Symptoom:** in een Windows 11-VM op WHPX meldt Setup "De pc moet
  beveiligd opstarten ondersteunen". De TPM-controle slaagt wel.
- **Oorzaak:** de omweg (een stick met `autounattend.xml` die de controle
  uitzet) werd alleen gekoppeld bij de knop "Starten vanaf ISO". De
  gebruiker klikte "Starten"; met een lege schijf startte de firmware toch
  van de ISO (tweede opstartbron), dus Setup draaide zonder de omweg.
- **Gevolg:** Windows 11 was niet te installeren op WHPX, hoewel alles
  werkte (WHPX, TPM 2.0).
- **Oplossing:** de omweg hangt nu af van de echte toestand: zit er een ISO
  in de VM, dan gaat het antwoordbestand mee. De test start nu bewust met
  gewoon "Starten".
- **Les:** beslissingen baseren op de werkelijke toestand (wat zit erin,
  wat start er echt), niet op welke knop werd ingedrukt. Tests ook via de
  andere knop laten lopen.

## F30. Knop "Starten vanaf ISO" legde techniek bloot (2026-11-08)

- **Symptoom:** twee startknoppen; de gebruiker weet niet welke te kiezen
  en kiest (logisch) gewoon "Starten".
- **Oorzaak:** de app liet de gebruiker de opstartvolgorde kiezen, terwijl
  YorVM zelf kan zien of de schijf nog leeg is.
- **Gevolg:** verwarring en fouten zoals F29; Windows Setup vroeg bovendien
  "Press any key to boot from CD", wat zonder toets mislukt.
- **Oplossing:** één knop "Starten". Lege schijf en een ISO erin: YorVM
  start vanzelf van de ISO (en drukt de toets voor Windows zelf). Shift+klik
  is de specialistenroute: eenmalig van de ISO (herstel-ISO).
- **Les:** wat de app zelf kan weten, vraagt ze niet aan de gebruiker.
  Specialistenopties bestaan, maar staan niet in de weg (sneltoets, tooltip,
  instellingen).

## F31. Drivers in een zelf geïnstalleerde Windows-VM moesten met de hand gestart worden (2026-11-11)

- **Symptoom:** na een gewone Windows 11-installatie (Starten met een ISO)
  waren de virtio-drivers en de SPICE-agent niet aanwezig. De gebruiker
  moest "Installeer YorVM.cmd" zelf starten. Het scherm hapert daardoor
  ook sneller (geen virtio-beelddriver, geen agent).
- **Onderzoek:** de golf 2-controle (`diagnose\yorvm-golf2.ps1`) toonde dat
  alles aanwezig was: `virtio-win.iso` (837 MB) stond op de computer en de
  driver-cd en het YORVMTOOLS-station hingen aan de laatste start. Het lag dus
  niet aan de download of de koppeling.
- **Oorzaak:** het antwoordbestand dat bij zo'n installatie meegaat
  (`WIN11_BYPASS_UNATTEND`) bevatte alleen het overslaan van de Windows 11-
  controles. De opdracht die na de eerste aanmelding de drivers installeert
  (`FirstLogonCommands`) stond alleen in het antwoordbestand van de volledig
  automatische installatie. Wie zelf door Setup klikt, kreeg dus nooit een
  driverinstallatie.
- **Gevolg:** een van de belangrijkste beloftes van golf 2 (drivers vanzelf)
  gold alleen voor de automatische installatie en niet voor de weg die de
  meeste gebruikers kiezen. Dit bleef onopgemerkt omdat de tests alleen
  controleerden of het bestand er was, niet wat erin stond.
- **Oplossing:** `unattend::manual_windows_xml(bypass)`. Bij elke
  installatiestart van een Windows-VM gaat een antwoordbestand mee met alleen
  `FirstLogonCommands` (WebDAV-instellingen, drivers, gedeelde mappen) voor x64
  en ARM64. De Windows 11-omweg komt er alleen bij als de VM geen TPM of Secure
  Boot kan bieden. Het bestand neemt de installatie niet over: geen accounts,
  geen autologon, geen OOBE-instellingen. Windows bewaart het zelf voor de
  stappen na de eerste herstart, dus op latere starten is het niet nodig.
  Nieuwe test `manual_windows_xml_installs_drivers_and_bypass_only_when_needed`.
- **Bevestigd op 11 november 2026 (echte installatie):** Windows 11 25H2 via
  een gewone Setup (account door de gebruiker zelf aangemaakt, WHPX, TPM 2.0).
  `FirstLogonCommands` draaide: `C:\ProgramData\YorVM\yorvm-guest.log` bevat
  `virtio-win-guest-tools: exitcode 0` en `Setup klaar`. Nog te meten:
  Apparaatbeheer zonder uitroeptekens en automatisch schermformaat.
- **Bestaande VM's:** een VM die al zonder drivers is geïnstalleerd, krijgt
  ze alleen via "Installeer YorVM.cmd" op het YORVMTOOLS-station.
- **Les:** een test die controleert of iets bestaat, bewijst niet dat het
  werkt. Voor elke belofte hoort een test op de inhoud én een bewijs op de
  echte weg (hier: een installatie zonder antwoordbestand van de gebruiker).

## F32. Windows-VM had de klok op UTC in plaats van de lokale tijd (2026-11-11)

- **Symptoom:** tijdens de eerste inrichting van Windows 11 (na de installatie)
  verscheen "Oeps, de internetverbinding is verbroken", ook na "Opnieuw
  proberen". Windows meldde zelf even "Netwerk: verbonden".
- **Onderzoek:** `diagnose\yorvm-net.ps1` toonde dat het netwerk niet de
  oorzaak was. QEMU had 48 verbindingen naar buiten en geen enkele bleef
  hangen, vier gingen naar Microsofts inlogserver (443), en de computer zelf
  haalde de Microsoft-verbindingscontrole zonder problemen op. Norton en de
  firewall blokkeerden niets. In de VM had de netwerkkaart een adres
  (10.0.2.15) en een gateway.
- **Oorzaak (waarschijnlijk, niet los gemeten):** in de QEMU-opdracht stond geen `-rtc`. QEMU
  geeft de hardwareklok dan als UTC door, terwijl Windows verwacht dat hij de
  lokale tijd toont. De klok in de VM wijkt daardoor af met het verschil met
  UTC (in België een uur). Microsoft-inloggen en tijdgevoelige controles
  tijdens de inrichting kunnen daar op stuklopen. Dit is de standaardinstelling
  voor Windows-gasten (libvirt zet dit ook), maar dat dit de melding hier
  veroorzaakte, is nog niet gemeten.
- **Gevolg:** een verkeerde klok in elke Windows-VM, en mogelijk een
  inrichting die niet door het netwerkscherm komt.
- **Oplossing:** `-rtc base=localtime` voor Windows-gasten
  (`core/src/qemu.rs`, test `windows_guests_get_a_local_time_clock`).
- **Bevestigd op 11 november 2026:** met `-rtc base=localtime` toegepast
  werkte het internet in de nieuwe Windows-VM (inrichting kwam door het
  netwerkscherm, surfen werkt) en de klok toonde de lokale tijd. Omdat de fix
  samen met de nieuwe installatie werd getest, is niet los gemeten of alleen de
  klok de oorzaak was. De fix blijft in elk geval correct.
- **Oorspronkelijke controlevraag:** een nieuwe Windows-VM; staat de klok goed en komt de
  inrichting door het netwerkscherm? Zo niet, dan blijft dit een geldige
  verbetering en zoeken we verder: eerst IPv6 in de NAT (Windows kreeg alleen
  een lokaal IPv6-adres), dan de DNS-server van de NAT.
- **Les:** een foutmelding over het netwerk wil niet zeggen dat het netwerk de
  oorzaak is. Meet eerst de verbindingen aan beide kanten voordat je een
  firewall of virusscanner de schuld geeft.

## F33. Na USB-doorgifte weigert QEMU's beheerverbinding (QMP) nieuwe verbindingen (2026-11-11)

- **Symptoom:** in een draaiende Windows 11-VM (WHPX) de USB-stick
  doorgegeven met de USB-knop. De stick verscheen in de VM (Ventoy, H: en
  I:). Daarna: terug aanvinken (teruggeven) gaf direct "No connection could be
  made because the target machine actively refused it. (os error 10061)", twee
  keer achter elkaar. De knop "Afsluiten" in YorVM deed ook niets meer. De
  VM zelf liep gewoon, afsluiten vanuit Windows werkte.
- **Wat dit betekent:** `usb_live` en "Afsluiten" openen elke keer een nieuwe
  QMP-verbinding met `127.0.0.1:<qmp-poort>`. "Geweigerd" wil zeggen dat
  niemand op die poort luistert. QEMU sluit bij een TCP-server zijn luisterpoort
  zodra er een client verbonden is. Er hangt dus waarschijnlijk een verbinding
  vast die na de doorgifte niet meer wordt losgelaten.
- **Meting (yorvm-usb.ps1, 11 november 2026, 20:06):** QEMU luistert nog op de
  QMP-poort, maar er staan 29 verbindingen van YorVM met die poort in
  CLOSE_WAIT (bij QEMU) en FIN_WAIT_2 (bij YorVM). YorVM heeft ze dus gesloten
  en QEMU heeft ze nooit afgehandeld; er is geen enkele ESTABLISHED verbinding.
  Scherm en toetsenbord van de VM werkten op dat moment gewoon, dus QEMU's
  hoofdlus draait, maar de QMP-chardev leest niet. Even later (20:08) werkte
  "Afsluiten" in YorVM wel weer. Er draaide geen usbredirect en de lijst in de
  app toonde niets aangevinkt. De hangende toestand komt en gaat dus.
- **Meting 2 (yorvm-usb2.ps1, 21:44 tot 21:45):** elke 2 seconden de QMP-poort
  geprobeerd. Voor het aanvinken alles in orde, maar het aantal CLOSE_WAIT
  bij QEMU liep van 10 naar 30 (ongeveer een erbij per 2 s) met 0 echte
  verbindingen en geen usbredirect. Op het moment van aanvinken (usbredirect
  start, 4 verbindingen) waren alle volgende probes time-outs.
- **Oorzaak (aannemelijk):** QEMU op Windows sluit een QMP-socket die de client
  al heeft gesloten niet af (CLOSE_WAIT blijft staan). YorVM opende voor elke
  aanroep (lijst-poll, afsluiten, USB, de toetsdrukken bij de start) een nieuwe
  verbinding, dus er lekt steeds een socket bij. Rond de 30 lekken stopt
  QEMU's hoofdlus met het bedienen van nieuwe socketgebeurtenissen (waarschijnlijk
  de grens van de Windows-wachtlijst), en de USB-doorgifte zelf zet het over de
  rand. Daardoor werken terugnemen en Afsluiten niet meer. Niet los bewezen;
  de test hieronder moet het laten zien.
- **Oplossing:** YorVM houdt per VM een enkele vaste QMP-verbinding en zet
  aanroepen achter elkaar (`QmpLease` in de app). De lijst-poll maakt zelf geen
  verbinding meer. De opstarttoetsen voor Windows-ISO's gebruiken de verbinding
  van de start, in plaats van elke seconde een nieuwe. Een stuk verbinding
  wordt weggegooid en bij de volgende aanroep opnieuw gemaakt.
- **Bevestigd (22:04):** met de vaste verbinding blijft CLOSE_WAIT op 2 en
  werken aanvinken en uittrekken. De time-outs van de probe zijn verwacht
  (QEMU bedient maar een QMP-client tegelijk).
- **Te testen:** voor en na een tijd draaien (5 minuten) mag het aantal
  CLOSE_WAIT niet meer groeien; daarna USB aanvinken en weer uitvinken, en
  Afsluiten. `diagnose\yorvm-usb2.ps1` laat dit zien.
- **Meten:** `diagnose\yorvm-usb.ps1` voor en na de doorgifte draaien; het
  toont wie met de QMP-poort verbonden is en welke hulpprocessen draaien.
- **Gevolg:** de gebruiker kan een doorgegeven USB-apparaat niet meer
  terugnemen en de VM niet netjes via YorVM stoppen zolang dit niet is opgelost.
- **Te controleren na het afsluiten van de VM:** of de stick dan weer op de
  computer verschijnt.

## F34. NAT-internet in een bestaande Windows-VM valt weg na een bridged-start (2026-11-11)

- **Symptoom:** de VM `golf2-test` stond op NAT en kreeg eerder wel internet
  (11 november, na de klokfix). Na een start met bridged Wi-Fi en terugzetten
  op NAT toont Windows "Geen internettoegang, alleen toegang tot andere
  apparaten op het lokale netwerk" (Ethernet verbonden). Ook na een verse
  start zonder USB (20:09). Dit lijkt op de melding tijdens de installatie.
- **Gemeten op de computer (Netwerkverbindingen, 11 november 2026):** de brug
  van de bridged-test is blijven staan. Er is een adapter "Netwerkbrug" (naam
  van het netwerk: `deco geerinck-Paridaens 7`), de Wi-Fi-kaart staat als
  "Enabled, Bridged" in die brug, en de TAP-adapter "YorVM golf2-test 1"
  hangt er nog aan. YorVM haalt de brug dus na het stoppen niet weg: de
  wifi-kaart van de computer blijft overbrugd. Dat is bewust zo ontworpen (een
  keer toestemming), maar heeft als bijwerking dat de verbinding van de
  computer nu via de brug loopt.
- **Nog niet bekend:** of die blijvende brug de oorzaak is van "geen
  internet" op NAT in de VM. De computer zelf heeft gewoon internet.
- **Bevestigd op 11 november 2026:** na het verwijderen van de brug (Wi-Fi en
  TAP uit "Netwerkbrug" gehaald) en een herstart op NAT werkte het internet in
  de VM weer. De blijvende brug was dus de oorzaak.
- **Eerste poging mislukte (11 november 2026):** het script zette alleen de
  brugbinding uit (`Disable-NetAdapterBinding -ComponentID ms_bridge`). Het
  toestemmingsvenster kwam en werd goedgekeurd, maar "Netwerkbrug" bleef staan
  in Netwerkverbindingen. Die binding heft de brug dus niet op.
- **Oplossing, tweede poging (nog niet getest):** zodra de laatste overbrugde VM
  stopt, ruimt YorVM de brug op (`core/scripts/windows-unbridge.ps1`,
  `hostsetup::release_windows_bridge`, aangeroepen vanuit `reap` in de app) met
  het gedocumenteerde `netsh bridge destroy <GUID>` (Windows 11 22H2 en
  nieuwer), waarvan de GUID uit `netsh bridge list` komt. De brugbinding
  uitzetten blijft als terugval. Dit vraagt een toestemmingsvenster na elke
  overbrugde sessie. Gekozen door de gebruiker.
- **Bevestigd op 11 november 2026 (tweede poging):** na het stoppen van de
  overbrugde VM en het goedkeuren van het toestemmingsvenster is "Netwerkbrug"
  verdwenen en werkt het netwerk van de computer normaal. F34 is opgelost.
  Log bij problemen: `%TEMP%\yorvm-unbridge.log`.


## F35. Beeld in de VM sprong tussen 64, 32, 21 en 16 fps en haalde nooit een vast tempo (2026-11-12)

- **Symptoom:** bij een vast doel van 30 fps kwam het scherm in de app op
  ongeveer 22 fps, met uitschieters naar 6 tot 15 en soms 40 tot 60. Zonder
  doel (onbeperkt) schommelde het tussen 19 en 42 fps. Reactietijd bleef goed.
- **Aanwijzing in de cijfers:** de fps clusterden rond 64, 32, 21 en 16. Dat
  zijn veelvouden van 15,6 ms, de standaard timerstap van Windows
  (1000/15,6 = 64).
- **Onderzocht en uitgesloten:** het kwam niet door de app (bandbreedte
  onder 10 MB/s, reactie 2 tot 30 ms), niet door het beeldprofiel (Snel,
  Gebalanceerd en Scherp gaven vergelijkbare cijfers) en niet door QEMU's
  VNC-opties. Een setTimeout-klok in de app gaf een extra afronding; die is
  vervangen door requestAnimationFrame.
- **Gemeten oorzaak (12 november 2026):** de Windows-timerstap in de VM. In een
  PowerShell in de VM (niet als beheerder) `timeBeginPeriod(1)` aanroepen en
  die PowerShell open laten, gaf bij doel 30 fps en TestUFO een stabiel
  26 tot 33 fps (gemiddeld ongeveer 30) in plaats van ongeveer 22.
- **Oplossing:** `guest-windows.ps1` kreeg de modus `-Timer`, die
  `timeBeginPeriod(1)` zet en blijft draaien. `-Setup` registreert twee taken
  ("YorVM timer" bij opstarten als SYSTEM en "YorVM timer (gebruiker)" bij
  aanmelden). De aanmeldtaak voor gedeelde mappen start het timerproces ook,
  zodat VM's die al ingesteld zijn het na een nieuwe `-Setup` krijgen.
- **Bestaande VM bijwerken:** open in de VM het station YORVMTOOLS en dubbelklik
  op "Installeer YorVM.cmd" (vraagt beheerdersrechten). Nieuwe VM's krijgen het
  bij de installatie.
- **Nog te bevestigen:** meting na installeren in `golf2-test` met 30 en 60 fps.
- **Eerste installatie werkte niet (12 november 2026):** na de eenmalige stap in
  de VM bestonden de taken, maar er draaide geen timerproces en er kwam geen
  regel in het logboek. Oorzaak: de parameter `-Timer` stond niet in de
  `param(...)`-regel van het script (een vervanging was bij het toevoegen niet
  doorgekomen), dus `-Timer` werd genegeerd. Gevonden door het script met
  PowerShell 7 op Linux te draaien (`Timer=` bleef leeg). Ook bleek het script
  op de computer met CRLF te staan, waardoor het naar het station met CR CR LF
  werd geschreven; dat wordt nu eerst genormaliseerd en getest.

### F35 aanvulling: vast tempo via eigen verzoekklok

Symptoom: bij een ingesteld doel (30 of 60) ongeveer 22 fps, terwijl Onbeperkt ongeveer 45 haalde. Oorzaak: een eigen klok voor beeldverzoeken vertraagde de VM-kant. Oplossing: verzoeken blijven bij noVNC, alleen het tekenen wordt op het raster gezet.

### F35 aanvulling: de VNC-server van QEMU kijkt maar elke 30 ms (2026-11-13)

Symptoom: nooit een vaste 30 fps, gemiddeld 26, ook als de gast meer aanbiedt. Oorzaak (gemeten met QEMU-tracing): vaste klok van 30 ms in de VNC-server en een afremming naar 80 ms na elke lege tik. Oplossing: `patches/qemu/0004-vnc-refresh-option.patch` (optie `refresh=N`), door YorVM meegegeven op Windows met de eigen QEMU-build. Gemeten: Onbeperkt van gemiddeld 26 naar ruim 60 fps. Zie docs/VLOEIEND-BEELD.md.

## F36. Seamless: YorVM krijgt geen vensters door (2026-11-13)

Symptoom: knop Seamless meldt dat er geen vensters binnenkomen, terwijl de controle in de VM toont dat de seamless-agent draait. Oorzaak: de agent draait als gewone gebruiker (alleen die ziet de vensters), maar Windows laat alleen SYSTEM en beheerders naar de virtio-poort schrijven (CreateFile gaf foutcode 5, toegang geweigerd). De agent logde die fout niet. Oplossing: een relay als SYSTEM (taak "YorVM seamless relay") houdt de poort open; de agent schrijft via een lokale pijp die alleen schrijven van aangemelde gebruikers toelaat. Fouten bij het openen komen nu met foutcode in het logboek, en "Controleer YorVM.cmd" toont of seamless verbonden is.

## F37. Automatische Linux-installatie start niet: "The bootindex 0 has already been used" (2026-11-14)

Symptoom: een nieuwe Linux-VM met automatische installatie (Debian 13 netinst) stopt meteen met `ide-cd ... bootindex=0: The bootindex 0 has already been used`. Oorzaak: bij automatische installatie start YorVM de kernel van de ISO rechtstreeks (`-kernel`), en QEMU geeft die kernel zelf bootindex 0; YorVM gaf de installatie-cd ook bootindex 0. Oplossing: met `-kernel` krijgt de cd bootindex 2. Nagebootst met een echte QEMU (0 faalt, 2 start) en vastgelegd in een test. Tweede stap (zelfde dag): na de start zette YorVM de cd via QMP nog eens op bootindex 2 ("na de installatie niet meer vanaf de ISO"); QEMU weigert dat als de cd die waarde al heeft ("The bootindex 2 has already been used"). Met `-kernel` wordt die stap nu overgeslagen; ook nagebootst met een echte QEMU.

## F38. Debian-installatie: "Kon GRUB niet op /dev/sda installeren" (2026-11-14)

Symptoom: de automatische Debian-installatie loopt tot het einde en stopt dan met een fatale fout bij grub-install /dev/sda. Oorzaak: het antwoordbestand zit als kleine USB-stick in de VM en heet daar /dev/sda; de echte (virtio-)schijf is /dev/vda. De preseed zei `grub-installer/bootdev string default`, en dat koos de eerste schijf: de stick. Oplossing: `partman/early_command` zoekt de eerste schijf die niet via USB hangt en zet die voor partman en GRUB. Getest met een nagemaakte installatieomgeving (stick sda, schijf vda: kiest vda); ook geldig voor SATA en NVMe.

## F39. Debian na automatische installatie: qwerty in plaats van het gekozen toetsenbord (2026-11-14)

Symptoom: regio "Nederlands (België)" gekozen, maar na de installatie typt het aanmeldscherm qwerty. Oorzaak: de preseed zette alleen `keyboard-configuration/xkb-keymap`; dat geldt tijdens de installatie, maar het geïnstalleerde systeem leest /etc/default/keyboard. Oplossing: ook `layoutcode` in de preseed, en `late_command` schrijft /etc/default/keyboard met XKBLAYOUT van de regio. Een bestaande VM herstel je met `sudo localectl set-x11-keymap be pc105`.

## F40. App sluiten met een draaiende VM: QEMU blijft draaien en YorVM gaat niet meer open (2026-11-14)

Symptoom: na het sluiten van het venster draaide de VM gewoon door, en een nieuwe start van YorVM deed niets. Ook "Terminal openen..." bleef hangen tijdens een Debian-installatie. Oorzaak: bij afsluiten wachtte YorVM zonder tijdslimiet op QEMU (via een tweede QMP-verbinding die QEMU niet aannam), waardoor het onzichtbare proces bleef bestaan en de enkele-instantie-regel elke nieuwe start doorstuurde naar dat proces. De SSH-knop vroeg om dezelfde reden via QMP een poort aan. Oplossing: de SSH-poort wordt al bij het starten vastgelegd (geen QMP meer), de knop is verborgen tijdens een automatische installatie, sluiten met draaiende VM's schakelt ze eerst netjes uit (aan-uitknop, met de keuze om hard te stoppen) en YorVM sluit pas als alles gestopt is. Alle QEMU-hulpprocessen zitten in een Windows-taakobject van YorVM: stopt YorVM om welke reden ook, dan stopt Windows ze mee. Het afsluiten zelf wacht nooit langer dan 5 s per VM.

### F40 aanvulling: sluiten tijdens het opstarten van een VM

Gevonden bij het zelf testen: kruisje vlak na Starten sloot YorVM meteen, want de VM stond nog niet in de lijst van draaiende VM's (QEMU en TPM starten nog). Oplossing: opstartende VM's tellen mee; tijdens het sluiten starten geen nieuwe VM's meer en een VM die toch nog klaar komt, krijgt meteen de aan-uitknop. Ook de knoppen van de vraag waren Engels (Yes/No): nu Ja/Nee.

## F41. Gevonden bij een volledige testronde in de app (2026-11-14)

- Scherm 2 stond onder scherm 1 en viel buiten het venster (niet volledig zichtbaar). Nu staan alle schermen in de app naast elkaar en worden ze kleiner zodat alles past.
- De knop Seamless bleef oranje (aan) als er geen agent in de VM draait. Nu gaat hij na 4 s weer uit, met de uitleg.
- De titelbalk van het venster bleef licht bij het donkere thema. Volgt nu het gekozen thema.
- YorVM vergat of het venster gemaximaliseerd was. Grootte en maximaliseren worden nu onthouden.
- Het overzicht van een VM toonde het aantal schermen en eigen QEMU-argumenten niet. Staan er nu bij.
- De zelftest controleerde golf 3 en 4 niet. Nu ook: twee schermen, seamless-kanaal, SSH-doorgang en of ssh op de pc staat.

## F42. Het hele venster kon scrollen, met een lege strook bovenaan (2026-11-14)

Symptoom: na het openen (gemaximaliseerd) stond er bovenaan een lege strook en was onderaan de zijbalk (Zelftest, Voorkeuren) afgesneden; de pagina zelf liet zich verschuiven. Oorzaak: twee dingen samen. De pagina mocht als geheel scrollen (alleen horizontaal was dicht), en het maximaliseren gebeurde vanuit JavaScript nadat de pagina al getekend was, waardoor de webview even een andere maat had dan het venster. Oplossing: html en body scrollen nooit meer (alleen het inhoudsdeel rechts mag schuiven, zoals in elke app), en het venster start onzichtbaar: YorVM zet eerst de vorige grootte of maximaliseert in Rust, en toont het venster pas daarna. De grootte wordt bewaard in window.json.

## F43. test-alles.ps1: twee valse fouten (2026-11-14)

- "VNC refresh=N": QEMU vond zijn toetsenbordkaarten niet omdat het script QEMU zonder -L startte (de app geeft die map wel mee). Het script geeft nu -L ...\qemu\share mee.
- "Automatische tests (cargo): 0 geslaagd": de echte uitvoer ging verloren. Het script bewaart die nu in diagnose\cargo-test.txt en toont de eerste foutregel en de exitcode.
- Daarna bleek de echte oorzaak: de tests compileerden niet op Windows (qemu_smoke gebruikte Unix-symlinks; enkele proeven roepen sh aan). Die proeven draaien nu alleen op Linux en macOS (#[cfg(unix)]); de rest draait overal.

## F44. Extra schermen toonden altijd hetzelfde als scherm 1 (2026-11-14)

Symptoom: alle schermen lieten hetzelfde zien, en de VM rekende met een enorm beeld (5120x2160) zodat de tekst piepklein werd. Oorzaak: YorVM gaf de VM wel meerdere uitgangen, maar zei de VM nooit hoe ze te gebruiken; de tekstconsole van Linux toont op elke uitgang hetzelfde, en een bureaublad zonder instructie kiest zelf. Oplossing: per scherm een keuze (uitbreiden, dupliceren, uit), bewaard in de VM en via het YorVM-kanaal (dezelfde virtio-poort als seamless, nu in beide richtingen) naar de agent in de VM gestuurd; die zet het om in xrandr (X11) of gdctl (GNOME op Wayland). In een tekstconsole kan uitbreiden niet: dat staat bij de keuze uitgelegd. Met 3 of 4 schermen staan ze nu in een vierkant van 2 x 2.

## F45. test-alles.ps1: ARM-tests crashen met 0xC0000409 (2026-11-15)

Symptoom: 88 geslaagd, 2 mislukt (tests/arm.rs: "QEMU stopte meteen (exit code: 0xc0000409)"). Oorzaak: de tests zochten QEMU naast het testprogramma (target\debug\deps), vonden daar niets en namen een andere QEMU op de pc (C:\Program Files\qemu), zonder onze patch 0002. Emulatie (TCG), nodig voor ARM op een x86-pc, crasht daarin op Windows 11 (F-patch 0002). De app zelf gebruikt altijd de meegeleverde, gepatchte QEMU. Oplossing: het script zet YORVM_QEMU_DIR op app\src-tauri\qemu, zodat de tests dezelfde QEMU gebruiken als de app; met --no-fail-fast draaien ook alle tests na een mislukte, en de namen van mislukte tests staan in het rapport.
Ook in de code: QemuLocator zoekt bij cargo test en cargo run eerst app\src-tauri\qemu (de meegeleverde, gepatchte QEMU), ook zonder het script.

## F46. Live snapshot op Windows: "State blocked due to missing dirty memory tracking support" (2026-11-15)

Gevonden door test-alles.ps1 (qemu_smoke, features). Oorzaak: QEMU met WHPX (Windows Hypervisor Platform) kan de toestand van een draaiende VM niet bewaren; savevm (snapshot met werkgeheugen) wordt dus geweigerd. Een snapshot maken van een draaiende VM lukte daardoor op Windows nooit. Oplossing: valt savevm op die blokkade, dan maakt YorVM een snapshot van alleen de schijf (blockdev-snapshot-internal-sync), zoals een stroomonderbreking op dat moment, en zegt dat in een melding. Zo'n snapshot terugzetten kan alleen met de VM uit; YorVM legt dat uit in plaats van een QEMU-fout te tonen. Op Linux (KVM) en macOS blijft het werkgeheugen gewoon mee bewaard.

## F47. Hervatten werkt niet; "Display output is not active"; REST-API telt 1 VM bij 2 (2026-11-15)

- De VM stond stil en Hervatten deed niets zichtbaars. Hervatten stuurde altijd `cont`; viel de guest zelf in slaap (Windows-energiebeheer), dan helpt alleen `system_wakeup`. Nu kiest YorVM zelf, wacht tot de VM echt draait, maakt het scherm van de guest wakker met een kleine muisbeweging, en zegt anders waarom (b.v. schijffout bij een volle schijf). De badge toont "slaapstand" of "schijffout" in plaats van altijd "gepauzeerd".
- Windows-VM's zetten hun scherm niet meer uit en gaan niet meer in slaap (powercfg in "YorVM drivers installeren.cmd").
- test-alles.ps1 telde de VM's verkeerd: PowerShell 5.1 geeft een JSON-lijst als één object terug. Nu uitgepakt, met de namen erbij.
- Tests op Windows vonden qemu-img, qemu-io en de BIOS-bestanden niet (die staan niet in PATH): de tests gebruiken nu de locator en -L, zoals de app.

## F48. OVA-import: "disk1.vmdk lijkt een raw-schijf" (2026-11-15)

Gevonden door test-alles.ps1 op Windows. Oorzaak: de eigen tar-lezer van YorVM kende alleen het eenvoudigste tar-formaat. tar op Windows (en GNU tar met --sparse) slaat een schijfbestand met gaten op als "sparse" met een pax-kop: alleen de gevulde stukken plus een kaart. YorVM schreef die kaart en stukken achter elkaar weg, zodat de VMDK onleesbaar werd. Ook OVA's met schijven boven 8 GB (pax-grootte of base-256) en lange bestandsnamen zouden mislukken. Oplossing: de lezer kent nu pax-koppen (pad en grootte), GNU-lange namen, base-256-groottes en GNU sparse 0.1 en 1.0, en bouwt het bestand met de gaten correct terug. Getest met een zelfgemaakte tar en met echte GNU tar --sparse --format=pax.

## F49. Verkenner, Netwerk: "Geen toegang tot \\10.0.2.2@46680" (2026-11-15)

Symptoom: in de Windows-VM toont de Verkenner onder Netwerk een computer 10.0.2.2@poort; openen geeft een netwerkfout. Oorzaak: dat is de WebDAV-server van YorVM voor de gedeelde mappen. Elke map zit achter een geheim token per VM; de wortel van de server weigerde alles (bewust: zonder token niets prijsgeven), en Windows toont dat als fout. De mappen zelf werkten (gekoppeld als station onder Deze pc). Oplossing: de wortel antwoordt nu met een map met één uitlegbestand ("Gedeelde mappen staan onder Deze pc.txt"); het token en de mappen blijven geheim, schrijven in de wortel kan niet.

## F50. Seamless: beeld klopt niet en de muis komt de VM niet meer in (2026-11-15)

Zelf nagespeeld in de app (golf2-test, Windows 11, scherm met 150% schaal):
- Na een klik buiten de seamless-vensters werkte geen enkele klik meer in de VM, ook niet in de app en ook niet na Seamless uit; pas na opnieuw verbinden wel. Oorzaak: noVNC legt bij het indrukken van de muisknop een onzichtbare laag over het hele venster tot de knop loslaat. Laat je los in een ander venster (een seamless-venster of het hoofdvenster), dan blijft die laag liggen en eet hij elke klik op. Oplossing: bij het verlaten van een venster (blur, verborgen) en bij een klik op die laag wordt de vangst losgelaten; in het hoofdvenster, de seamless-vensters en de schermvensters.
- De vensters stonden op de juiste plek, maar de VM had een kleinere resolutie dan je scherm: de taakbalk van de VM hing midden op je bureaublad en het scherm in de app toonde alles nog eens dubbel. Oplossing: bij Seamless krijgt de VM de resolutie van je scherm (en na Seamless uit weer die van het vak in de app), het scherm in de app maakt plaats voor een melding met de knop "Seamless uit", en het hoofdvenster wordt geminimaliseerd zodra de vensters van de VM er zijn.
- Vervolg (zelfde dag): de taakbalk van de VM bleef midden op het scherm. Gemeten: de VM sprong bij Seamless naar 1280x800 in plaats van 1920x1200. Vermoedelijke oorzaak: de virtuele grafische kaart kreeg xres=1920,yres=1080 mee en de Windows-driver weigert een resolutie daarboven (1200 hoog) en valt terug op 1280x800. De kaart krijgt nu minstens de maat van het grootste scherm van de computer. Geldt pas na een herstart van de VM. Nog te bevestigen op de laptop. Ook: YorVM opnieuw openen toont nu altijd het hoofdvenster (niet een los seamless-venster), en de vensters dragen de titel uit de VM.
- Echte oorzaak gevonden en bevestigd op de laptop (16 nov.): in de Windows-VM ontbrak de dienst "VioGpu Resolution Service" (vgpusrv) van de beelddriver. Zonder die dienst volgt Windows de gevraagde resolutie niet en kiest het een standaardmaat (1280x720, 1280x800). De installer van virtio-win registreert de dienst niet. Na "vgpusrv.exe -i" (als beheerder, vanaf de driver-cd, map viogpudo\w11\amd64) volgt de VM het vak weer op een pixel na en staat de taakbalk bij Seamless onderaan. "YorVM drivers installeren.cmd" doet dit nu zelf en "Controleer YorVM.cmd" meldt het als de dienst ontbreekt.

## F51. Windows-VM start met "Display output is not active" (640x480) (2026-11-16)

Symptoom: golf2-test bleef na het starten op een zwart scherm met "Display output is not active". Oorzaak: mijn wijziging bij F50 gaf de virtuele grafische kaart de maat van het grootste scherm mee (xres/yres). Zolang alleen het laptopscherm hing aan de pc bleef dat 1920x1080; met het externe scherm erbij werd het 2560x1440 en kreeg de VM geen beeld meer. Die wijziging was bovendien niet de oplossing van F50 (dat was de resolutiedienst). Oplossing: de kaart staat weer vast op 1920x1080; de resolutie volgt daarna het vak of het werkgebied via de dienst in de VM. Grotere maten dan 1920x1080 zijn werk voor golf 5 (keuze grafische kaart en VRAM), met een test erbij.
- Correctie (16 nov.): de VM liep niet vast. Ze startte alleen traag omdat er eerst een andere VM opstartte; na een tijd kwam het bureaublad gewoon. De vaste maat van 1920x1080 blijft, omdat de wijziging uit F50 niets oploste.

## F52. Losgetrokken venster: dialogen onbruikbaar en venster sprong vanzelf terug (2026-11-16)

Symptoom: in een losgetrokken venster (bijvoorbeeld Kladblok) kon je Bestand > Openen niet gebruiken: het dialoogvenster en menu's verschenen niet en waren niet klikbaar. Bleef het venster even boven het VM-scherm van YorVM staan (bijvoorbeeld met YorVM gemaximaliseerd achter je bureaublad), dan ging het vanzelf terug naar de VM.
Oorzaak: de agent in de VM meldde alleen vensters met een titel en zonder eigenaar, dus dialogen, menu's en keuzelijsten bestonden voor YorVM niet. Het terugsturen keek alleen of de titelbalk 600 ms stilstond boven het VM-scherm, niet of je echt aan het slepen was.
Oplossing: de agent meldt nu alle zichtbare vensters met de eigenaar (o) en een popup-vlag (p). YorVM toont dialogen en menu's van een losgetrokken programma automatisch als eigen vensters zonder rand, op dezelfde plek tegenover het programma, en sluit ze als ze in de VM verdwijnen. Terugsturen gebeurt alleen nog na een sleepbeweging die buiten het VM-scherm begon en erbinnen stopt; stilstaan alleen doet niets. Test: seamless::tests::keeps_owner_and_popup en stap 4a van de testlijst.

## F53. Seamless op het verkeerde scherm en losgetrokken venster boven de VM (2026-11-16)

Symptoom: Seamless was niet klikbaar of sleepbaar terwijl YorVM op het externe scherm (Q24G2) stond. De VM kreeg 1707x920, terwijl het werkgebied van dat scherm anders is. Een losgetrokken venster opende midden op het scherm, dus boven het VM-scherm in YorVM, en leek nog in de VM te zitten.
Oorzaak: de positie en maat van het Seamless-venster kwamen uit window.screen van de webpagina. Met twee schermen met een andere schaal (laptop 150 %, Q24G2 100 %) klopt dat niet: het venster, de uitgesneden vorm en de klikbare plekken lagen niet op dezelfde plek als het beeld. Bij een test op het laptopscherm (door Claude met computer use) werkten klikken, menu's en slepen wel. Dat wees naar de schermberekening. Losgetrokken vensters werden altijd gecentreerd.
Oplossing: de kern berekent het nu zelf in fysieke pixels. seamless_cover legt het Seamless-venster over het werkgebied van het scherm waarop YorVM staat en geeft de VM die maat. seamless_place zet een losgetrokken venster eerst op een ander scherm, dan naast YorVM, en anders midden op het scherm terwijl YorVM zich minimaliseert. Terugsturen telt pas vanaf 1,5 s na het lostrekken en alleen vanaf een rustpositie buiten het VM-scherm.
Nog te doen: menu's in Seamless werden in die test afgesneden. Dat hoort de nieuwe agent (F52) op te lossen, dus "YorVM drivers installeren.cmd" opnieuw uitvoeren in de VM.

## F54. Na Venster lostrekken reageert het scherm in YorVM niet meer (2026-11-16)

Symptoom: na een tweede keer lostrekken bleef het VM-scherm in het hoofdvenster stilstaan. De klok in de VM bleef op 21:19 staan terwijl de pc al 21:35 aanwees. Klikken leek niets te doen, ook niet na "Alles terugsturen". Door Claude nagespeeld met computer use op de laptop.
Oorzaak: het beeld bevroor, niet de muis. noVNC tekent JPEG-stukjes in volgorde, en een stukje dat niet laadt (geen load-gebeurtenis, een fout of een verkeerde maat) legde de hele tekenwachtrij voor altijd stil. Zolang die wachtrij wacht, vraagt noVNC geen nieuw beeld meer. Daarnaast konden onzichtbare titelloze vensters van Windows in de VM als "menu" worden meegenomen en als groot venster boven YorVM komen te liggen.
Oplossing: vendor/novnc/core/display.js slaat een stukje over na een fout, bij een verkeerde maat of na 1 s, zodat het beeld altijd doorloopt. Na lostrekken (Alles terugsturen of het laatste venster terug) verbindt het scherm in YorVM opnieuw, net als na Seamless. Titelloze vensters zonder eigenaar tellen alleen als menu als ze na het lostrekken verschenen en niet groter zijn dan het programma.

## F55. Seamless: na enkele seconden geen muis meer (2026-11-16)

Symptoom: in Seamless werkte de muis eerst goed, maar binnen enkele seconden kwam hij niet meer in de VM-vensters.
Oorzaak (waarschijnlijk): het scherm in het hoofdvenster verbond opnieuw terwijl Seamless aanstond, bijvoorbeeld na lostrekken (F54) of bij het verversen. Een nieuwe verbinding kreeg weer "resolutie volgt het vak". Het hoofdvenster staat dan geminimaliseerd, dus de VM werd naar een kleine maat gezet. Daardoor klopten de vensters en de uitgesneden vorm niet meer met waar je muis stond.
Oplossing: tijdens Seamless volgt een nieuwe verbinding het vak niet en vraagt ze opnieuw de maat van het werkgebied. Seamless starten stuurt losgetrokken vensters terug zonder het scherm opnieuw te verbinden.

## F56. Losgetrokken venster verdwijnt na een tijdje werken (2026-11-16)

Symptoom: na een tijdje veel doen in een losgetrokken venster ging het vanzelf terug naar de VM, en dan kon je er niet meer in.
Oorzaak: de agent meldt sinds F52 ook menu's, tooltips en dialogen, maar de kern hield maar 64 vensters bij (de agent 96), in volgorde van boven naar onder. Hoe meer je deed, hoe meer vensters er in de VM boven het programma kwamen. Viel het programma buiten die 64, dan leek het gesloten en sloot YorVM het losse venster.
Oplossing: kern en agent houden nu 256 vensters bij (regel tot 256 KB). Een losgetrokken venster sluit pas als het 1,5 s lang ontbreekt. Test: seamless::tests::parses_and_cleans met 300 vensters.

## F57. Linux-VM heeft geen YorVM-station (YORVMTOOLS ontbreekt) (2026-11-19)

Symptoom: in een Ubuntu-VM stond installeer-linux.sh nergens. lsblk toonde alleen de schijf (vda) en de installatie-cd (sr0, 2,7 GB), geen USB-stick met het label YORVMTOOLS.
Oorzaak: het YorVM-station werd bij Linux-guests alleen aangekoppeld als gedeelde mappen via WebDAV nodig waren (Windows-host zonder 9p). Zonder gedeelde mappen kreeg een Linux-VM het station dus nooit, terwijl de testlijst (4b) en FEATURES het wel veronderstellen.
Oplossing: het station zit nu bij elke VM (launch.rs). Het is een kleine alleen-lezen USB-stick met installeer-linux.sh en yorvm-check.sh. Een bestaande VM krijgt het bij de volgende start. In Linux staat het daarna als /dev/sda (lsblk) en vaak onder /media/<gebruiker>/YORVMTOOLS; anders `sudo mount -o ro /dev/sda1 /mnt`.
Bevestigd (19 nov.): na de herstart stond de stick als sda (504 MB) met sda1 in lsblk. Aankoppelen moet op de partitie: `sudo mount -o ro /dev/sda1 /mnt`. Met `/dev/sda` (de hele schijf) geeft mount "wrong fs type" (eerst fout in de docs, nu verbeterd).

## F58. VM-scherm toont "Display output is not active" na het vergroten van het YorVM-venster (Linux-tekstconsole) (2026-11-19) (aangepast, nog te bevestigen)

Symptoom: in een Ubuntu-VM zonder bureaublad (tekstconsole) gaf het vergroten van het YorVM-venster "Display output is not active". Het ging pas weg na een herstart van de VM.
Waarschijnlijke oorzaak (nog niet bevestigd): YorVM vraagt de VM bij elke groottewijziging een nieuwe resolutie (SetDesktopSize). Een grafisch bureaublad past zich aan, maar een kale tekstconsole zet de uitgang niet opnieuw aan, waardoor QEMU een leeg scherm meldt.
Te proberen zonder herstart (blind typen kan, het toetsenbord werkt nog): `sudo chvt 2` en dan `sudo chvt 1`. Komt het beeld terug, dan is dit de oorzaak.
Oplossing (code): nieuwe Linux-VM's krijgen de automatische resolutie niet meer standaard (templates.rs: `auto_resize: self.windows_guest`). Windows blijft aan. Bestaande VM's houden hun instelling; in Instellingen (Schermresolutie automatisch aanpassen) is het per VM te zetten. Test: templates::tests::auto_resize_only_for_windows_guests. Nog te doen met de hand: de chvt-test hierboven bevestigen, en een Linux-VM met bureaublad na het vergroten controleren; als het daar goed gaat, kan de standaard later terug naar aan.


## F59. Linux-console: onderste regel half afgesneden (2026-11-19)

Symptoom: in de tekstconsole van een Ubuntu-VM stond de onderste tekstregel half afgesneden, alsof de tekst onderaan verdween.
Oorzaak: YorVM geeft de VM de maat van het vak (hier 792x445). De console tekent regels van 16 pixels hoog, dus 445 pixels is 27 regels en nog 13 pixels van een 28e: een half afgesneden regel. Windows heeft hier geen last van, de Linux-console wel.
Oplossing: bij een Linux-VM vraagt YorVM nu een breedte in stappen van 8 en een hoogte in stappen van 16 (app.js, roundGuestSize). Windows-VM's krijgen nog precies de maat van het vak. Het vak kan daardoor tot 15 pixels groter zijn dan de VM; het beeld wordt dan bijna onmerkbaar geschaald.
Terugscrollen in de console: Shift+PageUp en Shift+PageDown (het muiswiel werkt in een kale Linux-console niet, zonder extra programma's). Test: Linux-tekstconsole, YorVM-venster vergroten of verkleinen; de onderste regel moet altijd heel zijn.

## F60. Seamless in Linux: misleidende melding bij een Wayland-sessie (2026-11-19)

Symptoom: in een Ubuntu-VM met bureaublad (GNOME) zei YorVM bij Seamless en Venster lostrekken: "Voer in de VM Controleer YorVM.cmd uit". Dat is een Windows-bestand. yorvm-check.sh meldde "Sessie X11: FOUT, Wayland".
Oorzaak: Ubuntu start standaard een Wayland-sessie, en Wayland geeft de vensterlijst niet vrij. De agent kan dan niets melden. De melding in YorVM sprak alleen over Windows.
Oplossing: de melding voor Linux-VM's legt nu uit dat een X11-sessie nodig is (afmelden, tandwiel) en verwijst naar installeer-linux.sh, yorvm-check.sh en docs/LINUX-GUEST.md. Schermindeling (uitbreiden, dupliceren, uit) werkt wel in Wayland (gdctl), Seamless niet.
Bevestigd (19 nov.): na installeren van het bureaublad meldt yorvm-check.sh voor het klembord, de agent, x11-utils en de schermen OK.
Correctie (19 nov.): "Ubuntu on Xorg" bestaat in Ubuntu 25.10 en nieuwer niet meer (GNOME is daar alleen Wayland), dus ook niet in 26.04. De melding en de docs verwijzen nu naar een ander X11-bureaublad: `sudo apt install xfce4` en kies "Xfce Session". Bron: aankondiging van Canonical, "Ubuntu 25.10 drops support for GNOME on Xorg" (discourse.ubuntu.com).

## F61. Snapshot verwijderen terwijl de VM draait: "Device 'pflash1' is writable but does not support snapshots" (2026-11-19)

Symptoom: via de REST-API (en dus ook de knop in YorVM) lukte het maken van een snapshot bij een draaiende Windows-VM, maar verwijderen gaf "QMP-fout: Device 'pflash1' is writable but does not support snapshots".
Oorzaak: een VM met UEFI heeft een beschrijfbare firmware-schijf (pflash) die geen snapshots kent. Het commando delvm van QEMU wil alle beschrijfbare schijven meenemen en weigert daarom. Het maken van de snapshot werkte wel, omdat YorVM daar al terugviel op een snapshot van alleen de schijf.
Oplossing: verwijderen valt nu op dezelfde manier terug: als delvm om deze reden weigert, verwijdert YorVM de schijfsnapshot rechtstreeks (blockdev-snapshot-delete-internal-sync). Dezelfde melding geldt nu ook als "toestand geblokkeerd" bij maken en terugzetten, zodat een UEFI-VM op Linux (KVM) ook netjes terugvalt. Test: qmp::tests::delete_snapshot_falls_back_to_disk. Nog te doen met de hand: C stap 4 opnieuw.
Bevestigd (19 nov.): na de nieuwe build maakte en verwijderde de API de snapshot apitest bij de draaiende golf2-test zonder fout; de lijst was daarna leeg.

## F62. Klein venster: knoppen Nieuwe VM en Importeren naast elkaar, te weinig ruimte voor de VM (2026-11-19)

Symptoom: op een klein scherm (het hoofdvenster van YorVM kleiner dan het scherm) stonden Nieuwe VM en Importeren naast elkaar in de zijbalk. De zijbalk nam daardoor veel ruimte in, en de VM kreeg minder.
Oplossing: onder 1100 px breedte staan de knoppen onder elkaar en is de zijbalk smaller (196 px, en 150 px onder 760 px). De kleine schermen houden de keuze Smal, Normaal en Breed. Test: F-test, klein venster, en controleer of de tekst in de zijbalk niet afbreekt.

## F63. Teststart-melding na import niet zichtbaar: groot importscherm bleef voor de kleine melding staan (2026-11-19)

Symptoom: na Importeren bleef het grote importscherm op de voorgrond. De melding "Teststart… (de VM draait kort op een wegwerpkopie)" zat daarachter, zodat het leek of er niets gebeurde.
Oorzaak: het importscherm is een native dialoog (showModal, top layer). De voortgangsmelding was een schermvullende laag die daaronder viel.
Oplossing: het importscherm sluit meteen na klikken op Importeren. De voortgangsmelding is nu een kleine melding linksonder, zonder donkere achtergrond en zonder klikblokkade, met hoge z-index. Bij een fout gaat het importscherm weer open met de foutmelding. Bestanden: app/ui/app.js (import-form, busy), app/ui/style.css (.busy, .busy-box).
Te testen: importeer klein.vmdk en controleer dat het importscherm weg is, de kleine melding met spinner zichtbaar is, en daarna het resultaatvenster verschijnt.
Aanpassing (19 nov.): de teststart na import gaat nu zonder vraag. Standaard aan; in Voorkeuren onder "Importeren" is het uit te zetten (bewaard in localStorage, sleutel yorvm-prefs, veld autotest). Uit = na import alleen de melding "geïmporteerd".
Aanpassing (19 nov.): tijdens een import kan Importeren niet nog eens gestart worden. De knop in de zijbalk en de knop in het importscherm staan uit tot de import klaar of mislukt is (vlag importing in app.js). Test: klik na Importeren nog eens op Importeren; er mag geen tweede import of bestandskiezer komen.
Aanpassing (19 nov.): de voortgangsmelding was nog steeds achter het importscherm te zien (alleen zichtbaar als dat venster dicht was). De melding is nu zelf een modale dialoog (`<dialog id="busy">`, showModal), die altijd bovenop andere dialogen staat. Ze is transparant en staat linksonder. Tijdens het werk is de rest van het scherm daarmee ook geblokkeerd, wat dubbel klikken voorkomt.

## F64. Tijdens een import niets anders kunnen doen, en trage schijfomzetting (2026-11-19)

Symptoom: terwijl de voortgangsmelding stond (modale dialoog), was de rest van de app geblokkeerd. Het omzetten van een schijf bij importeren leek traag.
Oorzaak: (1) de melding was een modale dialoog en maakt de pagina onbruikbaar; (2) qemu-img convert draaide met compressie (-c), wat traag is en een groot deel van de tijd kost.
Oplossing: de meldingen zijn nu een popover (top layer, zonder blokkade, klikken gaan erdoorheen) en kunnen meerdere tegelijk onder elkaar staan. Dialogen die later opengaan komen er niet overheen. Het zware werk draaide al op een aparte thread (spawn_blocking), dus de app blijft bruikbaar. Bij importeren draait qemu-img nu met -m 16 (16 parallelle opdrachten) en -t unsafe (geen flush per blok), zonder -c. Gevolg: sneller, maar de geïmporteerde qcow2 is groter dan een gecomprimeerde. Op een proefschijf was het ongeveer 2 keer zo snel; de snelheid op je echte schijven moet je meten. Exporteren en klonen (disk::convert_with_key) blijven ongewijzigd.
Test: import van ETHHACKPROJ-KALIATTACK (40 GB), en tijdens het omzetten een andere VM openen of starten. Noteer de tijd van de omzetting.

## F65. pfSense (FreeBSD) blijft hangen bij het opstarten na "da0: Write Protected" (2026-11-19)

Symptoom: de geïmporteerde pfSense-VM start, ZFS wordt gemount (`ada0` is de SATA-schijf) maar daarna blijft het scherm minstens 4 minuten op "da0: Write Protected" staan.
Oorzaak (aannemelijk, nog te bevestigen): sinds F57 koppelt YorVM het YorVM-station altijd aan. Dat is een USB-schijf (vvfat, alleen lezen) en FreeBSD ziet die als `da0`. De guest blijft erop wachten.
Oplossing: nieuw veld guest_station per VM (standaard aan), in Instellingen op het tabblad Beeld ("YorVM-station aankoppelen"). Bij importeren van een onbekende gast (pfSense, BSD, appliances) staat het uit. Bestanden: core/src/vm.rs, launch.rs, import.rs, templates.rs, app/ui/app.js, index.html.
Te doen voor de bestaande pfSense-VM: stop de VM, Instellingen, tabblad Beeld, YorVM-station uitzetten, opslaan en opnieuw starten. Of importeer opnieuw (dan staat het al uit).
Correctie (19 nov.): het YorVM-station was niet de oorzaak. Zonder station bleef het scherm op `uhid0` staan en kwam daarna de echte fout (F66). Het veld guest_station blijft (nuttig voor gasten die geen station willen).

## F66. pfSense (FreeBSD) crasht: "Fatal trap 9: general protection fault" in z_rd_int (ZFS) (2026-11-19)

Symptoom: de geïmporteerde pfSense-VM start, ZFS wordt gemount en daarna volgt een kernel panic ("Fatal trap 9: general protection fault while in kernel mode", current process z_rd_int, `db>`). De lange pauze bij `uhid0` was dezelfde start, alleen traag.
Oorzaak (aannemelijk, nog te bevestigen): YorVM geeft de VM onder WHPX de processor "max" (alle functies). FreeBSD gebruikt die in de ZFS-leesroutine (controlesommen met SSE/AVX of XSAVE) en WHPX levert er niet alle van betrouwbaar. De fout zit in de gast-kernel, bij het lezen van de schijf.
Oplossing: nieuw veld cpu_compat per VM (standaard uit). Aan = QEMU krijgt `-cpu Nehalem` (SSE4.2 zonder AVX) in plaats van "max". In Instellingen, tabblad Hardware: "Compatibele processor". Bij importeren van een onbekende gast (pfSense, BSD) staat het aan, en staan geluid en YorVM-station uit. Test: qemu::tests::compat_cpu_uses_nehalem_on_x86_only.
Te doen voor de bestaande pfSense-VM: stop de VM, zet bij Hardware "Compatibele processor" aan, en start opnieuw. Werkt dat niet: probeer qemu64 (zeg het, dan voeg ik die keuze toe).
Bevestigd (19 nov.): met "Compatibele processor" aan start de pfSense-VM zonder crash.
