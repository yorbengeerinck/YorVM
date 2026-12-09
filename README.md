# YorVM

**Gratis virtuele machines op Windows, macOS en Linux.** Eén app, één naam, met per platform een eigen native versie.

> **YorVM** = "your VMs". Jouw virtuele machines, jouw data, volledig aanpasbaar. Geen account, geen telemetrie, geen vendor lock-in: je VM's zijn gewone qcow2-bestanden die je overal mee naartoe kunt nemen.

## Hoe het werkt

YorVM is een type 2-hypervisor bovenop **QEMU**. Het zware werk (CPU-virtualisatie) doet de ingebouwde hypervisor van het besturingssysteem. YorVM kiest per platform automatisch de juiste:

| Host | Accelerator | Venster |
|---|---|---|
| Linux (x64 en ARM64) | KVM | GTK |
| Windows (x64 en ARM64) | Windows Hypervisor Platform (WHPX) | SDL |
| macOS (Apple Silicon en Intel) | Hypervisor.framework (HVF) | Cocoa |
| NetBSD | NVMM | GTK |
| alles | TCG (software-emulatie) als vangnet | |

Een VM met dezelfde CPU-architectuur als de host draait op native snelheid, ook op ARM: ARM-VM's op een Snapdragon-laptop (WHPX, vereist QEMU 11 en Windows 11 24H2 met de updates van mei 2025), een Mac met Apple-chip (HVF) of een ARM-Linux-machine zoals een Raspberry Pi 5 (KVM). Andere architecturen (bijvoorbeeld x86-Windows op een ARM-Mac) worden geëmuleerd; dat werkt, maar is merkbaar trager. De app toont dat vooraf.

## Projectstructuur

```
core/                 yorvm-core: alle logica, platformonafhankelijk (Rust)
  src/host.rs         host-OS/architectuur detecteren, accelerator kiezen
  src/vm.rs           VM-configuratie
  src/templates.rs    kant-en-klare sjablonen (Linux, Windows, BSD, ARM, RISC-V)
  src/qemu.rs         QEMU vinden, schijven maken, startcommando opbouwen
  src/qmp.rs          QMP-client: live snapshots, pauzeren, afsluiten
  src/store.rs        VM's opslaan, snapshots (met boom), versleutelen
  src/yornet.rs       YorNet: virtuele switch + router (eigen netwerken)
  src/devices.rs      USB-apparaten, geluid, bridged netwerken van de host
  src/share.rs        gedeelde mappen via WebDAV (alleen lokaal, geheim token)
  src/unattend.rs     automatische installatie (Windows, Ubuntu, Debian)
  src/bin/yorvm-cli.rs CLI om de kern zonder GUI te gebruiken
  tests/              end-to-end tests met echte QEMU (golf 1, golf 2, ARM)
app/
  src-tauri/          desktop-app (Tauri 2): dunne schil rond yorvm-core
  ui/                 interface (HTML/CSS/JS, geen bundler nodig)
  app-icon.png        bronlogo → `npm run icons` maakt alle formaten
.github/workflows/    CI: per platform een installer (.msi, .dmg, .deb/.AppImage)
```

## Aan de slag

Vereisten: [Rust](https://rustup.rs), Node.js 20+, QEMU. Voor Windows 11-guests ook OVMF en swtpm (Linux: `sudo apt install ovmf swtpm swtpm-tools`, macOS: `brew install swtpm`).

- **Linux:** `sudo apt install qemu-system-x86 qemu-system-arm qemu-utils qemu-efi-aarch64 libwebkit2gtk-4.1-dev librsvg2-dev`
- **macOS:** `brew install qemu`
- **Windows:** `winget install --id SoftwareFreedomConservancy.QEMU -e` (het bundelscript doet dit zelf als QEMU ontbreekt). Voor gebruikers van YorVM is niets nodig: de installer zet *Windows Hypervisor Platform* aan en installeert de TAP-driver.

```bash
# YorVM testen
cargo test -p yorvm-core

# App in ontwikkelmodus
cd app
npm install
npm run icons
npm run dev

# Installer voor je huidige platform
npm run build
```

Staat QEMU op een ongewone plek? Zet `YORVM_QEMU_DIR` naar die map.

### CLI

```bash
cargo run -p yorvm-core --bin yorvm-cli -- templates
cargo run -p yorvm-core --bin yorvm-cli -- create linux-x86 "Ubuntu" --iso ~/ubuntu.iso
cargo run -p yorvm-core --bin yorvm-cli -- start ubuntu --iso
cargo run -p yorvm-core --bin yorvm-cli -- snapshot ubuntu create schoon
```

## Releases per platform

- **Elke push / pull request** (`build.yml`): tests + installers voor alle platformen, te downloaden onder *Actions → Artifacts*.
- **Officiële release** (`release.yml`): push een versietag, b.v. `git tag v0.2.0 && git push origin v0.2.0`. Het versienummer van de app en de installers wordt automatisch uit de tag gehaald; je hoeft niets met de hand aan te passen. De installers voor Windows (`.msi`, `.exe`), macOS (Apple Silicon + Intel `.dmg`) en Linux (`.deb`, `.rpm`, `.AppImage`) komen in één concept-release, die jij na controle publiceert.

## Elk platform kan alles

Elke functie werkt op Windows, macOS en Linux, op x86_64 en ARM64. De volledige vergelijking, met de enkele beperkingen die van het OS of QEMU zelf komen en het plan per beperking: **[docs/PARITEIT.md](docs/PARITEIT.md)**. Afspraken voor nieuwe functies: **[CONTRIBUTING.md](CONTRIBUTING.md)**.

## Beveiliging en updates

Zie **[SECURITY.md](SECURITY.md)**. Kort: elke dag een automatische controle van alle afhankelijkheden (`security.yml`), Dependabot voor automatische updates, alle GitHub Actions vastgepind op exacte versies, en officiële releases altijd zonder cache gebouwd.

## Wat al werkt

Volledig overzicht, vergelijking met VirtualBox/VMware en roadmap: **[FEATURES.md](FEATURES.md)**.

- VM's aanmaken vanuit sjablonen; **alle instellingen achteraf wijzigen** (CPU, geheugen, schijf vergroten, ISO, firmware, TPM, netwerk, eigen QEMU-argumenten)
- **Importeren** uit VirtualBox (`.vbox`), VMware (`.vmx`), OVA/OVF en losse schijven (`.vdi`, `.vmdk`, `.vhd(x)`, `.qcow2`, `.img`); het origineel blijft onaangeroerd
- **Exporteren** naar VMDK, VDI, VHDX, VHD, QCOW2 en RAW: je data is nooit opgesloten
- **Klonen**: volledig of gekoppeld (gedeelde alleen-lezen basis, wordt automatisch opgeruimd)
- **Snapshots**: live en offline; terugzetten maakt eerst automatisch een vangnet-snapshot
- **Schijf controleren en herstellen**
- **Netwerk**: tot 8 netwerkkaarten per VM; NAT met port forwarding, bridged, of volledig uit
- **YorNet** (zoals vmnet bij VMware): eigen virtuele netwerken (NAT, host-only, segment) met DHCP, port forwarding, bandbreedte- en pakketverliessimulatie; een editor toont welke VM welk IP heeft. Zonder admin-rechten.
- **USB-doorgifte** bij het starten en live, USB 3
- **Gedeelde mappen**: virtio-9p voor Linux, WebDAV voor elke guest (alleen bereikbaar vanaf je eigen pc)
- **Geluid**, **automatische schermresolutie**
- **Versleutelde VM's** (AES-256/LUKS; wachtwoord wordt nooit bewaard)
- **Snapshot-boom** met takken en "je bent hier"
- **Automatische installatie** van Windows 10/11, Ubuntu en Debian
- **Ondertekende updates** van YorVM zelf (Tauri-updater)
- **Drivers in Windows-VM's vanzelf:** YorVM haalt de virtio-win-cd (Red Hat/Fedora) één keer op; bij een automatische installatie installeert Windows daarmee zelf de drivers, klembord-agent en QEMU-agent, en koppelt het bij elke aanmelding de gedeelde mappen.
- **Niets apart installeren:** de installer (Windows: setup.exe, Linux: .deb/.rpm) zet hardwareversnelling, TAP-driver, UsbDk (USB zonder driverwissel), USB- en KVM-rechten en bridge-rechten zelf klaar. Ontbreekt toch iets, dan toont de app "Nu regelen" (één toestemmingsvenster). Bridged netwerk maakt zelf de TAP-adapter, netwerkbrug of macOS-dienst aan.
- **Gedeeld klembord** (spice-vdagent in de guest), werkt samen met live snapshots
- **Scherm in de app** (noVNC, alleen 127.0.0.1, willekeurig wachtwoord per start) of een apart venster
- **Windows 11**: UEFI + Secure Boot + TPM 2.0 via swtpm; zonder swtpm worden de setup-controles overgeslagen
- **Versnelling**: eerst native (KVM/WHPX/HVF), anders automatisch emulatie met uitleg
- **QEMU meegeleverd** in de Windows- en macOS-installers
- Geen account, geen telemetrie, open formaten

## Getest vs. nog niet getest

| Onderdeel | Status |
|---|---|
| Kern, CLI, import/export, klonen, snapshots, schijfcontrole, port forwarding | getest met echte QEMU 8.2 (60 automatische tests) |
| YorNet: switch, router, DHCP tussen twee echte VM's | getest (iPXE vraagt een adres aan via DHCP) |
| Versleutelde VM's, gedeelde mappen (WebDAV + 9p), USB-/geluid-/netwerkkaarten in QEMU | getest met echte QEMU |
| Automatische installatie: bestanden, ISO-herkenning, eenmalige USB-stick | getest; een volledige Windows-/Ubuntu-installatie nog niet |
| Interface golf 2 | getest in een browser met nagebootste app (geen fouten); nog niet in de echte app |
| USB met echte apparaten, bridged op echte hardware, geluid via luidsprekers, updater | **nog niet getest** |
| Volledige app-flow (instellingen, import, klonen, live snapshot, scherm, klembordpaneel) | getest in de app (Linux/WebKitGTK) |
| Windows 11: Secure Boot + swtpm, bypass zonder swtpm | getest tot in de UEFI-firmware |
| Klembord met een echte guest (spice-vdagent) | **nog niet getest**: kanaal werkt, guest-kant niet geverifieerd |
| WHPX op Windows, HVF op macOS | **nog niet getest**: vereist echte hardware |
| Bundel-scripts Windows/macOS, signing | **nog niet getest**: draaien voor het eerst in CI |

## Licentie

YorVM valt onder de **PolyForm Strict License 1.0.0** (zie `LICENSE`). Je mag de code lezen en gebruiken voor toegestane doelen, maar niet aanpassen en niet verspreiden. Dat is bron-beschikbaar, niet open source.
Meegeleverde onderdelen: QEMU (GPLv2), noVNC (MPL-2.0), Tauri (MIT/Apache-2.0).
