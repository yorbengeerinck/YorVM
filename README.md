# YorVM

**Gratis virtuele machines op Windows, macOS en Linux.** Eén app, één naam, met per platform een eigen native versie.

> **YorVM** = "your VMs". Jouw virtuele machines, jouw data, volledig aanpasbaar. Geen account, geen telemetrie, geen vendor lock-in: je VM's zijn gewone qcow2-bestanden die je overal mee naartoe kunt nemen.

## Hoe het werkt

YorVM is een type 2-hypervisor bovenop **QEMU**. Het zware werk (CPU-virtualisatie) doet de ingebouwde hypervisor van het besturingssysteem. YorVM kiest per platform automatisch de juiste:

| Host | Accelerator | Venster |
|---|---|---|
| Linux | KVM | GTK |
| Windows | Windows Hypervisor Platform (WHPX) | SDL |
| macOS | Hypervisor.framework (HVF) | Cocoa |
| NetBSD | NVMM | GTK |
| alles | TCG (software-emulatie) als vangnet | |

Een VM met dezelfde CPU-architectuur als de host draait op native snelheid. Andere architecturen (bijvoorbeeld x86-Windows op een ARM-Mac) worden geëmuleerd; dat werkt, maar is merkbaar trager. De app toont dat vooraf.

## Projectstructuur

```
core/                 yorvm-core: alle logica, platformonafhankelijk (Rust)
  src/host.rs         host-OS/architectuur detecteren, accelerator kiezen
  src/vm.rs           VM-configuratie
  src/templates.rs    kant-en-klare sjablonen (Linux, Windows, BSD, ARM, RISC-V)
  src/qemu.rs         QEMU vinden, schijven maken, startcommando opbouwen
  src/qmp.rs          QMP-client: live snapshots, pauzeren, afsluiten
  src/store.rs        VM's opslaan + offline snapshots
  src/bin/yorvm-cli.rs CLI om de kern zonder GUI te gebruiken
  tests/qemu_smoke.rs end-to-end test met echte QEMU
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
- **Windows:** QEMU-installer van qemu.org; zet *Windows Hypervisor Platform* aan via "Windows-onderdelen in- of uitschakelen".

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

Push een tag (bijvoorbeeld `git tag v0.1.0 && git push --tags`). GitHub Actions bouwt dan:
- Windows: `.msi` en `.exe`
- macOS: `.dmg` voor Apple Silicon en voor Intel
- Linux: `.deb`, `.rpm` en `.AppImage`

Alles komt in één concept-release, onder dezelfde naam.

## Wat al werkt

- VM's aanmaken vanuit sjablonen, met eigen CPU, geheugen en schijfgrootte
- **Scherm in de app** (noVNC via QEMU's VNC-websocket, alleen op 127.0.0.1, met een willekeurig wachtwoord per start). Een apart QEMU-venster kan ook nog ("apart venster").
- Starten (vanaf schijf of ISO), pauzeren, hervatten, netjes afsluiten, geforceerd stoppen, Ctrl+Alt+Del
- Snapshots: live (VM draait) en offline (VM uit), terugzetten en verwijderen
- **Windows 11:** UEFI + Secure Boot (OVMF met Microsoft-sleutels) + TPM 2.0 via `swtpm`. Elke VM krijgt een eigen NVRAM en TPM-staat.
  Is `swtpm` er niet (b.v. op Windows-hosts), dan koppelt YorVM bij een installatie vanaf ISO een virtuele USB-stick met `autounattend.xml`, die de TPM-, Secure Boot- en RAM-controles van Windows Setup uitschakelt.
- **Controle van de versnelling:** YorVM start eerst met alleen de native accelerator (KVM/WHPX/HVF). Weigert QEMU die, dan start YorVM opnieuw met emulatie en toont uitleg hoe je het oplost. De app laat dus altijd zien welke versnelling echt actief is.
- **QEMU meegeleverd** in de Windows- en macOS-installers (`scripts/bundle-qemu-*.{ps1,sh}`, automatisch in CI). Linux-pakketten gebruiken de QEMU van de distributie.
- Bij afsluiten van YorVM worden draaiende VM's gestopt; geen achtergebleven processen
- Geen zwarte consolevensters op Windows
- Licht en donker thema volgen het OS

## Getest vs. nog niet getest

| Onderdeel | Status |
|---|---|
| YorVM, CLI, snapshots, QMP | getest met echte QEMU 8.2 (Linux) |
| Windows 11-setup: Secure Boot + swtpm, bypass zonder swtpm | getest tot in de UEFI-firmware (Linux, TCG) |
| Scherm in de app + toetsenbord | getest (Linux/WebKitGTK) |
| Terugval van native accelerator naar TCG | getest (gesimuleerd: KVM gevraagd zonder /dev/kvm) |
| WHPX op Windows, HVF op macOS | **nog niet getest** – vereist echte hardware |
| Bundel-scripts voor Windows/macOS, signing | **nog niet getest** – draaien voor het eerst in CI |
| Volledige Windows 11-installatie met echte ISO | **nog niet getest** |

## Roadmap

1. Bovenstaande "nog niet getest"-punten verifiëren op een Windows-pc en een Mac.
2. virtio-win-drivers automatisch toevoegen voor snellere Windows-guests.
3. Gedeelde mappen (virtiofs/9p) en klembord delen (spice-vdagent).
4. Bridged netwerk en port forwarding via de UI.
5. Echte code signing (Windows Authenticode, Apple Developer ID + notarisatie).
6. Automatische updates via de Tauri-updater.
7. Geluid (VNC heeft geen audio; overstappen op SPICE of een audio-websocket).

## Licentie

noVNC (in `app/ui/vendor/novnc`) valt onder MPL-2.0. QEMU valt onder GPLv2. Bundel je QEMU mee, dan moet je de broncode van die QEMU-versie beschikbaar stellen. YorVM zelf mag je een eigen licentie geven; GPLv3 of Apache-2.0 zijn logische keuzes.
