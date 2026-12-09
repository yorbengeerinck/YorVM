# Phase 5: everything VMware Workstation and VirtualBox can do, built ourselves

Source: the comparison by Yorben (14 Nov. 2026) plus what is in the GUI of both
but not in that list (marked **NEW**). Per feature: what YorVM has now, how we
build it ourselves on QEMU, and where it cannot work per host (rule from PARITY.md:
if it really cannot work on a platform, the app says so honestly and why).

Status: **Yes** = YorVM already has it · **Partly** · **No** = missing.
Platforms: L = Linux host (KVM), W = Windows host (WHPX), M = macOS (HVF).

## 1. CPU and virtualisation

| Feature | Now | How we build it | Limits |
|---|---|---|---|
| Hardware acceleration with fallback | Yes | exists (KVM/WHPX/HVF, TCG as last resort) | |
| Nested virtualisation (Hyper-V/ESXi/KVM inside the VM) | No | checkbox "Nested virtualisation": KVM `-cpu host,+vmx/+svm` (check kvm_intel nested=1 and explain) | W: WHPX does not offer nested VT-x to QEMU; M: only M3+ with macOS 15. The app shows this per host |
| CPU topology (sockets, cores, threads) | No | Hardware tab: sockets/cores/threads separately, `-smp sockets=,cores=,threads=` | |
| CPU model and compatibility (CPUID masking) | No | choice "This computer (host)" or a fixed model (e.g. "x86-64-v2", "Skylake-Client") for portable VMs | |
| Instruction sets selectively (AVX, AVX2, AVX-512) | No | list with ticks; becomes `-cpu …,-avx512f` etc. | |
| Own CPUID flags (like VBoxManage --cpuid-set) | No | advanced field for `+flag/-flag`; QEMU cannot set full leaf values, we say so | |
| Performance counters (vPMC) | No | checkbox, `pmu=on` | W: not via WHPX |
| Paravirtualisation interface (minimal / default / KVM / Hyper-V) | No | choice per VM: Hyper-V enlightenments (`hv_relaxed,hv_vapic,hv_spinlocks,hv_time,hv_synic,hv_stimer…`) for Windows guests, KVM pv for Linux, "minimal" for old systems | W/M: Hyper-V enlightenments only with KVM; the app shows the choice but greyed out |
| **NEW** CPU cap (VirtualBox "Execution cap", %) | No | slider; Linux: cgroup cpu.max, Windows: job-object CPU rate (already in our task object), macOS: process nice + throttle | |
| **NEW** VM priority (VMware "Process priorities") | No | normal/low/high on the QEMU process | |

## 2. Memory

| Feature | Now | How | Limits |
|---|---|---|---|
| Balloon (return memory to the host) | No | `virtio-balloon` with `free-page-reporting=on`; slider "dynamic memory" (min/max) | guest driver: Linux by default, Windows via virtio-win (already installed) |
| Sharing pages between VMs (TPS / Page Fusion) | No | Linux: KSM via `mem-merge=on`; off by default, with the warning about side channels (as VMware) | W/M: the OS does not offer it; the app says so |
| Memory compression before writing to disk | No | Linux: show zswap status and recommend it; otherwise the OS does this itself | not a QEMU feature; explain honestly |
| Huge pages | No | Linux: `-mem-path /dev/hugepages` + `prealloc`, with a check that there are enough | W: requires the "Lock pages in memory" right; app offers to set it |

## 3. Storage

| Feature | Now | How | Limits |
|---|---|---|---|
| **NEW** Multiple disks per VM (add, remove, attach existing) | No (1 disk) | `disks: Vec<Disk>` in vm.json; each disk its own controller, size, format; migration of old vm.json | this is the basis for the rest of this chapter |
| Controllers: IDE, SATA, SCSI (LSI Logic, BusLogic*, VMware PVSCSI, virtio-scsi), SAS (megasas), NVMe, virtio-blk | Partly (virtio, SATA, NVMe) | choose per disk; QEMU has `ide-hd`, `lsi53c895a`, `megasas-gen2`, `pvscsi`, `virtio-scsi` | *BusLogic does not exist in QEMU: imported BusLogic VMs go to LSI (we say so) |
| Independent disks (persistent / non-persistent) | No | persistent: outside snapshots (own raw/qcow2 without internal snapshots); non-persistent: `snapshot=on` (changes gone when shut down) | |
| Preallocated or growing | Partly (growing) | choice when creating: `preallocation=falloc/full` | |
| Split into 2 GB pieces (FAT32) | No | on export to VMDK: `subformat=twoGbMaxExtentSparse` | |
| Monolithic or multiple files | No | same, choice on export | |
| 4Kn / 512e sectors | No | per disk `logical_block_size`/`physical_block_size` | |
| Encryption per VM | Yes (LUKS) | extend: also encrypt NVRAM, TPM state and vm.json | |
| Shrink / defragment / enlarge disk | Partly (enlarge) | "Compact": in the guest zero free space (Linux fstrim via `discard=unmap`, Windows via `defrag /L` with the agent), then `qemu-img convert` to a new compact copy | |
| Pass through a real disk or partition (RDM / -rawdisk) | No | L: `/dev/sdX` or partition; W: `\\.\PhysicalDriveN` (administrator); M: `/dev/rdiskN`. Big warning, never the system disk | administrator rights; the app handles the prompt |
| Formats: VDI, VMDK, VHD/VHDX, QCOW/QCOW2, QED, Parallels HDD, RAW | Partly (import/export of most) | attach every disk in every format (QEMU reads them natively) or convert | QED and Parallels: read-only or convert |
| Differencing disks (delta chains visible) | Partly (snapshots internal) | media manager (see below) shows backing chains of qcow2 | |
| Built-in iSCSI initiator | No | disk "iSCSI target" (portal, IQN, LUN, CHAP) via `iscsi://`; check the bundled QEMU for libiscsi, otherwise we build it in | |
| **NEW** Media manager (VirtualBox Virtual Media Manager) | No | window with all disks and ISOs, which VM uses them, size, chain; copy, move, detach, delete | |
| **NEW** Multiple CD/DVD drives, swap ISO while the VM runs | No (1 ISO, at start) | list CD drives; QMP `blockdev-change-medium` and `eject` in the toolbar | |
| **NEW** Floppy drive (.img/.flp) | No | `-drive if=floppy` (x86) | |
| **NEW** Disk I/O limits (VirtualBox bandwidth groups) | No | per disk MB/s and IOPS: `throttling.*` | |
| **NEW** Cache mode per disk (VirtualBox "Use host I/O cache") | No | choice none/writeback/writethrough/unsafe | |

## 4. Network

| Feature | Now | How | Limits |
|---|---|---|---|
| NAT with port forwarding | Yes | extend: own subnet, DNS server, DHCP start, TFTP/boot file (`net=`, `dns=`, `dhcpstart=`, `tftp=`, `bootfile=`) | |
| Host-only, NAT network, internal networks with a name | Yes, YorNet | | |
| Bridged | Yes, built | | |
| Own virtual switches with an editor (vmnet0..19) | Yes, YorNet | | |
| NIC models: e1000, e1000e, vmxnet3, rtl8139, PCnet, i82559, virtio | Partly (virtio, e1000) | extend the list; vmxnet3 helps VMware imports without a driver swap | PCnet-FAST III: QEMU has `pcnet` (PCnet-PCI II) |
| Promiscuous policy (deny / VMs only / all) | No | in the YorNet switch: filter frames on MAC per policy; bridged: same filter in our TAP bridge | |
| Bandwidth limit per card | Partly (YorNet) | also for NAT: route NAT through a YorNet port when there is a limit | |
| Packet capture to .pcap | No | button "Record network traffic" per card: `filter-dump` (QMP `object-add` while the VM runs) | |
| Set MTU | No | virtio `host_mtu`, YorNet MTU | |
| UDP tunnel / generic backends (VBox Generic driver) | No | network type "UDP tunnel" (`-netdev dgram`/`socket,udp=`), VDE on Linux/macOS | VDE not on Windows |
| **NEW** MAC address policy on cloning (all new / NAT only / keep) | Partly (always new?) | choice in the clone window | |
| **NEW** Cable connected/disconnected while the VM runs | No | QMP `set_link` in the toolbar | |
| **NEW** Statistics per card (received/sent) | No | QMP `query-rx-filter` + YorNet counters in the VM overview | |

## 5. Snapshots, cloning, exchange

| Feature | Now | How | Limits |
|---|---|---|---|
| Snapshot tree with branches | Yes | | |
| Live snapshots with or without memory | Partly (with) | choice "without memory" (disk only, faster, smaller) | |
| Consistent snapshots (quiesce, VSS) | No | qemu-guest-agent `guest-fsfreeze-freeze/thaw` around the snapshot; Windows: VSS via qemu-ga | agent in the guest needed (included in virtio-win; Linux: qemu-guest-agent) |
| AutoProtect (automatic snapshots with a retention policy) | No | per VM: every X hours/days, keep N; runs in the app and via the CLI | |
| Full and linked clones | Yes | | |
| Export/import OVF/OVA with manifest and signing | Partly (import yes, export only disks) | export OVA/OVF 1.0/2.0 with `.mf` (SHA-256) and optionally a certificate; check on import | |
| **NEW** Suspend and "Save state" (VMware Suspend, VBox Save state) | No | on close or button: memory to a file (`migrate` to file), next start resumes exactly there | this is also the clean-shutdown alternative for F40 |
| **NEW** Show memory of a snapshot (with/without) | No | in the tree | |

## 6. Display and 3D

| Feature | Now | How | Limits |
|---|---|---|---|
| Choice of graphics card (like VBoxVGA/VMSVGA/VBoxSVGA) | No (virtio-vga fixed) | choice: virtio-vga, std VGA, VMware SVGA, QXL, Cirrus, ramfb; imported VMware VMs keep VMware SVGA (their driver then works at once) | |
| Configurable VRAM | No | for VGA/QXL/VMware SVGA (`vgamem_mb`, `vram_size`) | virtio-gpu has no fixed VRAM |
| Multiple monitors (VMware 10, VBox 8) | Partly (4, Linux) | up to 8 with the same approach; extend/duplicate per screen (built) | Windows guest: 1 (driver) |
| Resolution up to 8K | Partly | `xres/yres/max_outputs` + EDID up to 7680x4320 | |
| 3D acceleration | No | Linux host + Linux guest: virgl (OpenGL) and Venus (Vulkan) via `-display dbus`/gtk-gl; Windows guest: no WDDM 3D driver exists (open) | honest: no DirectX in Windows guests without our own signed driver |
| Remote display (VRDP/VRDE) | Partly (own tunnel) | additionally: external VNC port with password and TLS for any VNC client; RDP gateway (FreeRDP server) as an extra | |
| **NEW** Screenshot of the VM | No | button, QMP `screendump` to PNG | |
| **NEW** Video recording of the VM (VirtualBox "Recording") | No | button "Record": frames from QEMU (screendump or VNC) to ffmpeg (WebM/MP4), with sound from the audio backend | |
| **NEW** Scaled mode (VirtualBox "Scaled mode", VMware "Stretch") | Partly | choice: fit, 100%, stretch | |

## 7. USB and peripherals

| Feature | Now | How | Limits |
|---|---|---|---|
| USB 1.1 / 2.0 / 3.x controller | Partly (xHCI) | choice per VM: OHCI, EHCI, xHCI | |
| Filters on vendor, product, revision, serial number | Partly (vendor/product) | extend with revision and serial number | |
| Automatically attach when plugged in (policy) | No | rules "always to this VM / ask / never"; the app watches for new devices and passes them on | |
| Smartcard reader | No | `usb-ccid` + `ccid-card-passthru` (libcacard is in our Windows build) or pass the whole USB device | |
| Webcam | Partly (as USB device) | explicit button "Pass through webcam"; built-in laptop webcams are usually USB | |
| Bluetooth | Partly (as USB device) | same for the Bluetooth adapter | |
| **NEW** Serial ports (to file, pipe, TCP, real COM port) | No | up to 4: `-serial file:/pipe:/tcp:/COMn` and a built-in console in the app | |
| **NEW** Parallel port | No | `-parallel` (x86) | |
| **NEW** Printer (VMware ThinPrint) | No | via shared folder + IPP passthrough: the host printer as a network printer in the VM | |

## 8. Integration with the guest

| Feature | Now | How | Limits |
|---|---|---|---|
| Time synchronisation without drift, configurable | Partly | `rtc driftfix=slew` + qemu-ga `guest-set-time` after pause/resume; interval configurable | |
| Clipboard per direction (off / host to VM / VM to host / both) | Partly (on/off) | choice, enforced in the app (which does the synchronisation) | |
| Drag and drop per direction | Partly (host to VM) | VM to host via the exchange folder that the app follows | |
| Shared folders read-only per folder, automatically mounted | Yes | | |
| Unity / Seamless | Partly (Windows, Linux X11) | Wayland: via a GNOME extension in the agent (window list over D-Bus) | |
| Own drivers (SVGA, net, mouse, audio) | Yes (virtio-win) | | |
| Automatic screen resolution | Yes | | |
| **NEW** Commands and files in the guest (VIX, vmrun runProgramInGuest, VBox guestcontrol) | No | qemu-guest-agent: `guest-exec`, `guest-file-*`; in the REST API, CLI (`yorvm-cli guest run/copy`) and a button "File to VM" | agent in the guest |
| **NEW** Guest information (IP addresses, OS, signed-in users) in the overview | No | qemu-ga `guest-network-get-interfaces`, `guest-get-osinfo`, `guest-get-users` | |
| **NEW** Key combinations and capture key (VBox Host key, VMware Ctrl+Alt) | Partly | configurable capture key, menu with combinations (Ctrl+Alt+F1..F12, PrtSc, Win key) | |

## 9. Scripting and automation

| Feature | Now | How | Limits |
|---|---|---|---|
| CLI (VBoxManage / vmrun) | Yes, yorvm-cli | align: every button in the app also in the CLI (keep a list and test it) | |
| Readable config | Yes, vm.json | | |
| SDK (Python, …) | Partly, REST API | OpenAPI description + bundled Python client | |
| Teleportation / live migration between hosts | No | QEMU migration through our TLS tunnel to another YorVM; disk along via NBD mirror; CPU model must match on both (see chapter 1) | |
| Headless running | Yes | | |
| Record/replay (deterministic) | No | mode "Record for debugging": `-icount rr=record` | only with emulation (TCG), so slow; say so clearly |
| **NEW** VM groups and folders in the list (VBox groups, VMware library) | No | groups with drag, collapse, start per group | |
| **NEW** View log in the app (VBox "Show Log") | Partly (path) | window with qemu.log and app log, search, copy | |
| **NEW** Start automatically at sign-in / with the host | No | per VM "start with YorVM" and a service/task for headless start at boot | |

## 10. Security and isolation

| Feature | Now | How | Limits |
|---|---|---|---|
| vTPM 2.0, Secure Boot, encryption | Yes | | |
| Hardening (backdoor APIs off etc.) | No | profile "Hardened": `vmport=off`, no shared clipboard/folders/USB, no guest agent, Linux: `-sandbox on` (seccomp), QEMU as a separate user | |
| Paravirt choice as compat/security | No | see chapter 1 | |
| **NEW** Restricted VM (VMware "restricted VM": password to change settings) | No | settings lock with a password, expiry date | |

## Order (proposal)

1. Foundation: multiple disks and CD drives, controllers, NIC models, graphics card (everything that extends vm.json; with migration and tests).
2. Save state (suspend), consistent snapshots, AutoProtect, OVA export.
3. CPU: topology, model, nested virtualisation, paravirt, limits.
4. Memory: balloon, KSM, huge pages.
5. Network: packet capture, cable, NAT options, promiscuous policy, MTU, UDP tunnel.
6. USB rules, serial/parallel ports, smartcard.
7. Guest agent: commands/files, guest info, time, clipboard per direction.
8. Media manager, groups, log, screenshot, video recording.
9. Migration, record/replay, hardening, restricted VM, VNC/RDP for third parties.
10. At every step: test-all.ps1, self-test and TESTLIST updated.
