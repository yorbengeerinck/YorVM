# YorVM: features and roadmap

Goal: everything VMware Workstation and VirtualBox can do, free, on every platform, and really solve the things their users have complained about for years.

## What VirtualBox and VMware users complain about (research, November 2026)

| Complaint | Who | How YorVM handles it |
|---|---|---|
| Crashes, VMs that get corrupted, data loss | VirtualBox (most mentioned complaint in reviews on Capterra/G2) | QEMU as a proven base; disk check and repair in the app; automatic safety snapshot on every restore; disk locking so a VM can never start twice at the same time |
| USB support unreliable and hard to set up | VirtualBox (USB 2/3 needs the Extension Pack) | USB 3 by default, pass on with one tick (also live), no extra package |
| Outdated interface | VirtualBox | Modern app, light/dark theme, everything in one window |
| Updates no longer work, a Broadcom account is needed to download | VMware (since the takeover by Broadcom) | No account, no login; updates via the app (roadmap) |
| Features behind a paywall (linked clones, custom networks, advanced snapshots) | VMware (historically only in Pro) | Linked clones, own networks (YorNet) and snapshot trees are simply included |
| Guest Additions / VMware Tools must be installed by hand and sometimes do not work | Both | Standard open drivers (virtio, spice-vdagent) that are already in most Linux distributions |
| Vendor lock-in | Both | Import from and export to all major formats |

## Feature comparison

Per OS and architecture: see [docs/PARITY.md](docs/PARITY.md) (rule: every platform can do everything).

Status key: **Yes** = works and tested · **Built** = built, not yet tested on real hardware · **Roadmap** = planned

| Feature | VirtualBox | VMware Workstation | YorVM |
|---|---|---|---|
| Windows, macOS and Linux host | Yes | Windows/Linux (Fusion separately for Mac) | Linux: yes · Windows/macOS: built |
| Apple Silicon (ARM) host | limited | via Fusion | Built (HVF) |
| Windows on ARM (Snapdragon) host, native | No | No | Built (WHPX, QEMU 11+) |
| Linux on ARM host (Raspberry Pi, servers), native | No | No | Built (KVM) |
| Windows 11 ARM as guest | limited | via Fusion | Built (NVMe, ramfb, TPM) |
| Hardware acceleration | Yes | Yes | KVM: yes · WHPX/HVF: built, with automatic fallback |
| Emulating other CPU architectures (ARM on x86, RISC-V) | No | No | Yes |
| Snapshots (live and offline) | Yes | Yes | Yes |
| Safety snapshot on restore | No | No | Yes |
| Full clones | Yes | Yes | Yes |
| Linked clones | Yes | Yes | Yes |
| Import OVA/OVF | Yes | Yes | Yes |
| Import VirtualBox machine (.vbox) | n/a | No | Yes |
| Import VMware machine (.vmx) | No | n/a | Yes |
| Export to VMDK/VDI/VHDX/VHD/QCOW2/RAW | partly | partly | Yes, all |
| Enlarge disk | Yes (CLI) | Yes | Yes, in the app |
| Check and repair disk | No | No | Yes |
| NAT + port forwarding | Yes | Yes | Yes |
| Network fully off | Yes | Yes | Yes |
| Shared clipboard | Yes (Guest Additions) | Yes (Tools) | Built (spice-vdagent; tested up to the channel, not yet with a real guest) |
| Screen in the app | Yes | Yes | Yes |
| UEFI + Secure Boot + TPM 2.0 (Windows 11) | Yes | Yes | Yes (tested up to firmware); on Windows hosts with our own yorvm-tpm (built) |
| Own QEMU arguments (full control) | No | No (only edit .vmx) | Yes |
| No account / no telemetry | Yes | No (Broadcom account) | Yes |
| Open source | Yes (except Extension Pack) | No | No (source-available, PolyForm Strict) |
| Bridged network | Yes | Yes | Built (Linux bridge, Windows TAP, macOS socket_vmnet; one-time admin) |
| Own virtual networks (VMware: vmnet + Virtual Network Editor) | Yes (NAT network, host-only) | Yes (Pro) | Yes: YorNet: NAT, host-only, segment; DHCP, port forwarding, bandwidth and packet loss, without admin rights |
| Several network cards per VM | Yes | Yes | Yes, up to 8, fixed MAC address per card |
| Shared folders | Yes | Yes | Yes: virtio-9p (Linux guests) + WebDAV (every guest, every host); mounted straight away with automatic installation |
| Guest drivers (like Guest Additions / VMware Tools) | manual | manual or automatic | Built. Windows: virtio-win is fetched and installed by itself, also with a manually run installation (since 11 Nov.; still to be confirmed on a real installation); Linux: present by default |
| USB passthrough | Yes (Extension Pack) | Yes | Built: at start and live, without an extra package. Windows: the device is lent (UsbDk on x64, usbipd-win on ARM64; no driver swap), the installer handles everything |
| Dragging and dropping files | Yes | Yes | Built: drag onto the window; files land in an exchange folder that the VM sees as a shared folder (switch on per VM; proven on Windows 11 in both directions, see docs/EXCHANGE-FOLDER.md) |
| Automatic screen resolution | Yes | Yes | Built (VNC SetDesktopSize + virtio GPU) |
| Sound | Yes | Yes | Built (HDA on x86, USB audio on ARM; backend chosen automatically per OS) |
| 3D acceleration | Yes (limited) | Yes | Roadmap, phase 4; not built. Windows guests: only experimental, test-signed drivers; on a Windows host EGL/ANGLE is also missing in QEMU (see docs/IMAGE-WITHOUT-VNC.md) |
| Several screens | Yes | Yes | Built: up to 4 per VM (Linux guests): next to each other (2) or in a square (3-4) in the app, or each in its own window; own VNC server per output of the virtio GPU. Per screen extend, duplicate or off (agent in the VM: xrandr on X11, gdctl on GNOME/Wayland). Windows guests: one screen, the viogpudo driver knows only one (MAX_VIEWS = 1) |
| Seamless / Unity mode | Yes | Yes (Windows) | Yes (16 Nov. 2026, Windows guest): two modes: "Tear off window" (a program as its own window on your desktop, with its menus and dialogs) and "Seamless" (all VM windows between your own windows, like VirtualBox), also with several screens. Agent in the guest: Windows (via "Install YorVM drivers.cmd") and Linux with X11 (install-linux.sh); Linux still to be tested (4b, explanation in docs/LINUX-GUEST.md), Wayland and macOS guests not yet. Full "Seamless" works only on a Windows host; on macOS and Linux hosts use "Tear off window" |
| Terminal to the VM | No | No | Built: "Terminal (SSH)" button for Linux VMs: sets up port forwarding to port 22 itself and opens a terminal on the host (Windows Terminal, Terminal on macOS, terminal on Linux). Pasting and your own keyboard work, also without a graphical desktop |
| Encrypted VMs | Yes | Yes | Yes: qcow2 + LUKS (AES-256), password never stored |
| Snapshot tree (branches) visually | Yes | Yes | Yes |
| Command line (CLI) | Yes: VBoxManage | Yes: vmrun | Yes: yorvm-cli |
| REST API / scripting | limited | Yes (Pro) | Built: local API on 127.0.0.1 with a token (start, stop, pause VMs; snapshots); off by default, turned on under Preferences |
| Manage VMs remotely | No | limited (vSphere) | Built: own encrypted tunnel (TLS with a pinned certificate + token, one port): pairing code, start/stop VMs and their screens from another YorVM. Off by default; over the internet with an open port or your own VPN |
| Automatic Windows/Linux installation (unattended) | Yes | Yes (Easy Install) | Built: Windows 10/11 (x64/ARM), Ubuntu, Debian |
| Automatic updates | Yes | No (broken since Broadcom) | Built: signed releases with the Tauri updater; updating from one version to the next is not yet tested by hand |
| PCI/GPU passthrough | No | No | Built: Linux host with KVM and IOMMU (VFIO): the PCI tab shows per device whether it is ready, the IOMMU group, and the commands to bind it to vfio-pci; check before starting. Not yet tested on real hardware |
| Self-test of the computer (real test VM, report to forward) | No | No | Yes |

## Phases

**Phase 1 (done):** renamed to YorVM, change settings, clone (full/linked), import from VirtualBox/VMware/OVA/Hyper-V, export to all formats, port forwarding, network off, disk check and repair, safety snapshots, shared clipboard, own QEMU arguments.

**Phase 2 (built; the proof on real hardware is running, see [docs/TESTLIST-PHASE2.md](docs/TESTLIST-PHASE2.md)):** YorNet (own virtual networks + editor), several network cards, bridged network, USB passthrough, shared folders, sound, automatic screen resolution, encrypted VMs, snapshot tree, automatic installation.

**Phase 4 (provisional, latest version of the app):** automatic updates via the Tauri updater. CI signs the releases and publishes `latest.json`; updating from one version to the next is not yet tested by hand.

**Phase 3:** REST API, drag and drop and themes with an adjustable layout are built (see the table); 3D acceleration and several screens follow with the smooth screen, because they need the same display path.

**Phase 3, smooth screen in the app.** The screen in the app now runs via VNC
(QEMU to noVNC). That sometimes stutters, also with the virtio display driver in the
guest. Built: a measurement in the app (Measure button), image profiles Fast/Balanced/Sharp, `lossy=on` in QEMU VNC, a fixed pace of your choice, and a QEMU patch that lets the VNC server follow the VM (`refresh=N`, patches/qemu/0004). **Status (13 Nov.):** measured on Windows 11 (WHPX): a target of 30 is stable; the ceiling is around 37 images per second and sits in Windows in the VM (display-only driver), not in QEMU, VNC or the app. See docs/SMOOTH-IMAGE.md. Tasks:

1. Measure: images per second and delay in the app compared with "separate
   window", per host and hypervisor.
2. Quick wins: tune noVNC for localhost (no or light compression), and
   investigate the adaptive refresh of QEMU VNC (slows down after a quiet period).
3. Structural: a display without VNC, with shared memory between QEMU and the
   app (QEMU D-Bus display on Linux, SPICE or an own channel on Windows and
   macOS), with 3D via virtio-gpu/virgl or Venus where the guest knows it.
   Investigated on 13 Nov. 2026: the bundled QEMU already supports
   `-display dbus` with shared memory (ScanoutMap) on Windows. Plan and step 0
   (trial measurement): see docs/IMAGE-WITHOUT-VNC.md. VNC turns out to be the
   ceiling (about 25 fps on video).

**Phase 3, importing that simply works (the second trump card).** Importing from
VirtualBox, VMware, OVA and Hyper-V already exists (phase 1). The difference with
the rest becomes: an imported VM starts without manual work, and if that is not
possible YorVM honestly says why. Tasks:

1. **Compatibility report before the import.** Now there are only loose warnings. The
   report shows per VM: firmware (BIOS or UEFI), disk controller, network card,
   snapshots, TPM and BitLocker, and gives each point a status: Native, Adapted,
   Conditional or Not supported, with the reason.
2. **Test start after the import** on a copy, with a log. The original stays
   untouched. If the start fails, the app says what went wrong.
3. **Safe start profiles for old Windows and Linux VMs.** A VM that expected another
   controller (INACCESSIBLE_BOOT_DEVICE) first starts with SATA/AHCI and e1000, and
   only switches to virtio once the drivers are in it. This prevents the best-known
   migration problem.
4. **Repair recipes.** Every fix from docs/BUGS.md that a user runs into becomes a
   recognisable recipe that the app itself suggests or applies, only if it is safe
   and reversible.
5. **Take snapshot chains and linked disks fully along** (now: base disk or the
   current state).
6. **Untrusted input.** An imported disk is untrusted. Inspection and conversion run
   with limited rights in their own temporary folder and with strict checks of size
   and format.

**Status (12 Nov.):** point 1 (report with four statuses in the import window),
2 (test start on a throwaway copy, with a screen check and log), 3 (start on
SATA/AHCI and e1000, unless the source already had virtio or NVMe), 4 (repair recipes:
disk to SATA, card to e1000, switch firmware; settings only, reversible),
5 (disk chains are merged; a VirtualBox differencing disk falls back to the base disk
and says so) and 6 (format must match the extension, no disk chain outside the source
folder, limits on configuration and OVA) are built and proven with tests on Linux. Not yet
tried on a real imported Windows VM: that is point 7.

7. **Proof instead of promises.** The test matrix (see "native first") grows with real
   imported VMs. A green tick in the matrix means: really tested on that combination, with a date.

**Phase 3 and 4, must: native first, everywhere.** The trump card of YorVM: every VM
runs on the native hypervisor of the host (KVM on Linux, HVF/Virtualization on
macOS, WHPX on Windows), on every OS and on x64 and ARM64. Emulation (TCG) is only
the last resort if the native start really fails, and every fall back to TCG counts
as a bug we fix. Tasks:

1. **Every fall back to TCG visible and investigated.** The reason is already in the
   app and the self-test (`qemu-<accel>.log`); collect them and fix them.
2. **Patch bugs in QEMU itself** as already happened for WHPX (TPM PPI,
   `0003-whpx-unaligned-unmap.patch`) and offer them upstream.
3. **Secure Boot on WHPX:** our own OVMF build with Secure Boot without SMM, so that
   Windows 11 with Secure Boot runs natively (now: without Secure Boot).
4. **Test matrix:** per host (Windows, macOS, Linux; x64 and ARM64) a VM is started
   with UEFI, TPM, Secure Boot, USB, sound and several screens natively, in CI and in
   the self-test. Every combination that does not start natively is an open task.
5. **Another architecture than the host** (e.g. an x86 guest on an ARM PC): a CPU
   cannot run the instructions of another architecture without translation. Native
   first means here: offer the guest in the architecture of the host (Windows 11 ARM,
   Linux ARM64) and only let individual apps inside the guest be translated (Prism in
   Windows ARM, Rosetta for Linux on macOS, FEX or box64 on Linux ARM). A complete
   foreign machine via TCG remains only for those who really want it (e.g. an old system
   without an ARM version).

**Phase 4:** seamless mode, GPU passthrough, managing VMs remotely.

## Feedback

Follow the reviews of VirtualBox and VMware and the issues of YorVM itself. Every phase starts with the question: what do users ask for most now?
