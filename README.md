# YorVM

**Free virtual machines on Windows, macOS and Linux.** One app, one name, with a native version per platform.

> **YorVM** = "your VMs". Your virtual machines, your data, fully customisable. No account, no telemetry, no vendor lock-in: your VMs are plain qcow2 files that you can take anywhere.

## How it works

YorVM is a type 2 hypervisor on top of **QEMU**. The heavy work (CPU virtualisation) is done by the operating system's built-in hypervisor. YorVM automatically picks the right one per platform:

| Host | Accelerator | Window |
|---|---|---|
| Linux (x64 and ARM64) | KVM | GTK |
| Windows (x64 and ARM64) | Windows Hypervisor Platform (WHPX) | SDL |
| macOS (Apple Silicon and Intel) | Hypervisor.framework (HVF) | Cocoa |
| NetBSD | NVMM | GTK |
| all | TCG (software emulation) as a safety net | |

A VM with the same CPU architecture as the host runs at native speed, also on ARM: ARM VMs on a Snapdragon laptop (WHPX, needs QEMU 11 and Windows 11 24H2 with the updates of May 2025), a Mac with an Apple chip (HVF) or an ARM Linux machine such as a Raspberry Pi 5 (KVM). Other architectures (for example x86 Windows on an ARM Mac) are emulated; that works, but is noticeably slower. The app shows that in advance.

## Project structure

```
core/                 yorvm-core: all logic, platform-independent (Rust)
  src/host.rs         detect host OS/architecture, choose the accelerator
  src/vm.rs           VM configuration
  src/templates.rs    ready-made templates (Linux, Windows, BSD, ARM, RISC-V)
  src/qemu.rs         find QEMU, create disks, build the start command
  src/qmp.rs          QMP client: live snapshots, pausing, shutdown
  src/store.rs        store VMs, snapshots (with a tree), encryption
  src/yornet.rs       YorNet: virtual switch + router (own networks)
  src/devices.rs      USB devices, sound, bridged networks of the host
  src/share.rs        shared folders via WebDAV (local only, secret token)
  src/unattend.rs     automatic installation (Windows, Ubuntu, Debian)
  src/bin/yorvm-cli.rs CLI to use the core without a GUI
  tests/              end-to-end tests with real QEMU (phase 1, phase 2, ARM)
app/
  src-tauri/          desktop app (Tauri 2): a thin shell around yorvm-core
  ui/                 interface (HTML/CSS/JS, no bundler needed)
  app-icon.png        source logo → `npm run icons` makes all sizes
.github/workflows/    CI: an installer per platform (.msi, .dmg, .deb/.AppImage)
```

## Getting started

Requirements: [Rust](https://rustup.rs), Node.js 20+, QEMU. For Windows 11 guests also OVMF and swtpm (Linux: `sudo apt install ovmf swtpm swtpm-tools`, macOS: `brew install swtpm`).

- **Linux:** `sudo apt install qemu-system-x86 qemu-system-arm qemu-utils qemu-efi-aarch64 libwebkit2gtk-4.1-dev librsvg2-dev`
- **macOS:** `brew install qemu`
- **Windows:** `winget install --id SoftwareFreedomConservancy.QEMU -e` (the bundle script does this itself if QEMU is missing). For users of YorVM nothing is needed: the installer turns on *Windows Hypervisor Platform* and installs the TAP driver.

```bash
# Test YorVM
cargo test -p yorvm-core
# yorvm-tpm also needs libtpms (see docs/TPM-WINDOWS.md)

# App in development mode
cd app
npm install
npm run icons
npm run dev

# Installer for your current platform
npm run build
```

Is QEMU in an unusual place? Set `YORVM_QEMU_DIR` to that folder.

### CLI

```bash
cargo run -p yorvm-core --bin yorvm-cli -- templates
cargo run -p yorvm-core --bin yorvm-cli -- create linux-x86 "Ubuntu" --iso ~/ubuntu.iso
cargo run -p yorvm-core --bin yorvm-cli -- start ubuntu --iso
cargo run -p yorvm-core --bin yorvm-cli -- snapshot ubuntu create clean
```

## Releases per platform

- **Every push / pull request** (`build.yml`): tests + installers for all platforms, to download under *Actions → Artifacts*.
- **Official release** (`release.yml`): push a version tag, e.g. `git tag v0.2.0 && git push origin v0.2.0`. The version number of the app and the installers is taken from the tag automatically; you do not need to change anything by hand. The installers for Windows (`.msi`, `.exe`), macOS (Apple Silicon + Intel `.dmg`) and Linux (`.deb`, `.rpm`, `.AppImage`) end up in one draft release, which you publish after checking it.

## Every platform can do everything

Every feature works on Windows, macOS and Linux, on x86_64 and ARM64. The full comparison, with the few limits that come from the OS or QEMU itself and the plan for each limit: **[docs/PARITY.md](docs/PARITY.md)**. Rules for new features: **[CONTRIBUTING.md](CONTRIBUTING.md)**.

## Security and updates

See **[SECURITY.md](SECURITY.md)**. In short: a daily automatic check of all dependencies (`security.yml`), Dependabot for automatic updates, all GitHub Actions pinned to exact versions, and official releases always built without cache.

## What already works

Full overview, comparison with VirtualBox/VMware and roadmap: **[FEATURES.md](FEATURES.md)**.

- Create VMs from templates; **change all settings afterwards** (CPU, memory, enlarge the disk, ISO, firmware, TPM, network, own QEMU arguments)
- **Import** from VirtualBox (`.vbox`), VMware (`.vmx`), OVA/OVF and loose disks (`.vdi`, `.vmdk`, `.vhd(x)`, `.qcow2`, `.img`); the original stays untouched
- **Export** to VMDK, VDI, VHDX, VHD, QCOW2 and RAW: your data is never locked in
- **Cloning**: full or linked (shared read-only base, cleaned up automatically)
- **Snapshots**: live and offline; restoring first makes a safety snapshot automatically
- **Check and repair the disk**
- **Network**: up to 8 network cards per VM; NAT with port forwarding, bridged, or fully off
- **YorNet** (like vmnet in VMware): own virtual networks (NAT, host-only, segment) with DHCP, port forwarding, bandwidth and packet-loss simulation; an editor shows which VM has which IP. Without admin rights.
- **USB passthrough** at start and live, USB 3
- **Shared folders**: virtio-9p for Linux, WebDAV for every guest (only reachable from your own PC)
- **Sound**, **automatic screen resolution**
- **Encrypted VMs** (AES-256/LUKS; the password is never stored)
- **Snapshot tree** with branches and "you are here"
- **Automatic installation** of Windows 10/11, Ubuntu and Debian
- **Signed updates** of YorVM itself (Tauri updater)
- **Drivers in Windows VMs automatically:** YorVM fetches the virtio-win CD (Red Hat/Fedora) once; with an automatic installation Windows installs the drivers, clipboard agent and QEMU agent itself, and mounts the shared folders at every sign-in.
- **Install nothing separately:** the installer (Windows: setup.exe, Linux: .deb/.rpm) sets up hardware acceleration, the TAP driver, UsbDk (USB without a driver swap), USB and KVM rights and bridge rights itself. If something is still missing, the app shows "Set up now" (one permission window). Bridged networking creates the TAP adapter, network bridge or macOS service itself.
- **Shared clipboard** (spice-vdagent in the guest), works together with live snapshots
- **Screen in the app** (noVNC, only 127.0.0.1, random password per start) or a separate window
- **Windows 11**: UEFI + Secure Boot + TPM 2.0 via swtpm; without swtpm the setup checks are skipped
- **Acceleration**: native first (KVM/WHPX/HVF), otherwise automatically emulation with an explanation
- **QEMU bundled** in the Windows and macOS installers
- No account, no telemetry, open formats

## Tested vs. not yet tested

| Part | Status |
|---|---|
| Core, CLI, import/export, cloning, snapshots, disk check, port forwarding | tested with real QEMU 8.2 (60 automatic tests) |
| YorNet: switch, router, DHCP between two real VMs | tested (iPXE requests an address via DHCP) |
| Encrypted VMs, shared folders (WebDAV + 9p), USB/sound/network cards in QEMU | tested with real QEMU |
| Automatic installation: files, ISO recognition, one-time USB stick | tested; a full Windows/Ubuntu installation not yet |
| Interface phase 2 | tested in a browser with a simulated app (no errors); not yet in the real app |
| USB with real devices, bridged on real hardware, sound through speakers, updater | **not yet tested** |
| Full app flow (settings, import, cloning, live snapshot, screen, clipboard panel) | tested in the app (Linux/WebKitGTK) |
| Windows 11: Secure Boot + swtpm, bypass without swtpm | tested up to the UEFI firmware |
| Clipboard with a real guest (spice-vdagent) | **not yet tested**: the channel works, the guest side is not verified |
| WHPX on Windows, HVF on macOS | **not yet tested**: needs real hardware |
| Bundle scripts Windows/macOS, signing | **not yet tested**: running for the first time in CI |

## License

YorVM is under the **PolyForm Strict License 1.0.0** (see `LICENSE`). You may read the code and use it for permitted purposes, but not modify or redistribute it. That is source-available, not open source.
Bundled components: QEMU (GPLv2), noVNC (MPL-2.0), Tauri (MIT/Apache-2.0).
