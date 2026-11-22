//! QEMU vinden, schijven maken en het juiste startcommando opbouwen.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::host::{Accelerator, HostInfo, HostOs};
use crate::vm::{Arch, DiskBus, NetMode, Protocol, VmConfig};
use std::collections::HashMap;
use crate::{Error, Result};

/// Waar QEMU staat. Volgorde: env-var `YORVM_QEMU_DIR`, de met de app
/// meegebundelde QEMU, daarna gangbare installatiepaden en PATH.
#[derive(Debug, Clone)]
pub struct QemuLocator {
    pub search_dirs: Vec<PathBuf>,
    /// Map van een meegebundelde QEMU (bevat `share/` met firmware en keymaps).
    pub bundled: Option<PathBuf>,
}

impl Default for QemuLocator {
    fn default() -> Self {
        let mut dirs = Vec::new();
        let mut bundled = None;
        if let Ok(d) = std::env::var("YORVM_QEMU_DIR") {
            dirs.push(PathBuf::from(d));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent() {
                // Windows: naast YorVM.exe. macOS: YorVM.app/Contents/Resources/qemu
                for cand in [parent.join("qemu"), parent.join("../Resources/qemu")] {
                    if cand.join("share").is_dir() && bundled.is_none() {
                        bundled = Some(cand.clone());
                    }
                    dirs.push(cand.join("bin"));
                    // usbredirect met eigen DLL's (Windows), los van die van QEMU
                    dirs.push(cand.join("usbredir"));
                    dirs.push(cand);
                }
                // Secure Boot-firmware met Microsoft-sleutels (meegeleverd op Windows/macOS)
                for fw in [parent.join("firmware").join("x86_64"), parent.join("../Resources/firmware/x86_64")] {
                    if fw.is_dir() {
                        dirs.push(fw);
                    }
                }
            }
        // Tests en ontwikkeling (cargo test, cargo run): de QEMU die met de app
        // wordt meegeleverd (app/src-tauri/qemu, met onze patches) gaat voor een
        // andere QEMU op de pc. Zonder patch 0002 crasht emulatie op Windows 11.
        if bundled.is_none()
            && let Ok(exe) = std::env::current_exe()
        {
            for a in exe.ancestors().skip(1).take(6) {
                let cand = a.join("app").join("src-tauri").join("qemu");
                if cand.join("share").is_dir() {
                    bundled = Some(cand.clone());
                    dirs.push(cand);
                    break;
                }
            }
        }
        if cfg!(windows) {
            dirs.push(PathBuf::from(r"C:\Program Files\qemu"));
        } else if cfg!(target_os = "macos") {
            dirs.push(PathBuf::from("/opt/homebrew/bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
        } else {
            dirs.push(PathBuf::from("/usr/bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        QemuLocator { search_dirs: dirs, bundled }
    }
}

/// UEFI-firmware: alleen-lezen code + een sjabloon voor de NVRAM-variabelen.
#[derive(Debug, Clone, PartialEq)]
pub struct Firmware {
    pub code: PathBuf,
    pub vars_template: PathBuf,
    /// Secure Boot-firmware (vereist SMM).
    pub secure: bool,
}

impl QemuLocator {
    pub fn find(&self, program: &str) -> Option<PathBuf> {
        let file = if cfg!(windows) { format!("{program}.exe") } else { program.to_string() };
        self.search_dirs.iter().map(|d| d.join(&file)).find(|p| p.is_file())
    }

    pub fn system(&self, arch: Arch) -> Result<PathBuf> {
        self.find(arch.qemu_binary())
            .ok_or_else(|| Error::QemuNotFound(arch.qemu_binary().into()))
    }

    pub fn img(&self) -> Result<PathBuf> {
        self.find("qemu-img").ok_or_else(|| Error::QemuNotFound("qemu-img".into()))
    }

    pub fn swtpm(&self) -> Option<PathBuf> {
        self.find("swtpm")
    }

    /// Welke software-TPM deze computer voor `arch` kan gebruiken.
    ///
    /// - Linux/macOS: swtpm, anders yorvm-tpm (via een Unix-socket, werkt
    ///   met elke QEMU).
    /// - Windows: yorvm-tpm via TCP, alleen met de QEMU-build van YorVM
    ///   (gewone Windows-builds van QEMU hebben geen TPM; zie `patches/qemu`).
    ///
    /// `YORVM_TPM=yorvm` dwingt yorvm-tpm af (tests, probleemoplossing).
    pub fn tpm(&self, arch: Arch) -> Option<TpmBin> {
        let windows = cfg!(windows);
        let force_own = std::env::var("YORVM_TPM").is_ok_and(|v| v == "yorvm");
        if !windows && !force_own && let Some(p) = self.swtpm() {
            return Some(TpmBin::Swtpm(p));
        }
        let own = self.find("yorvm-tpm")?;
        let has_emulator = crate::devices::qemu_help(self, arch, &["-tpmdev", "help"])
            .split_whitespace()
            .any(|w| w == "emulator");
        has_emulator.then_some(TpmBin::Yorvm(own))
    }

    /// Data-map voor `-L` (alleen bij een meegebundelde QEMU nodig).
    pub fn data_dir(&self) -> Option<PathBuf> {
        self.bundled.as_ref().map(|b| b.join("share")).filter(|p| p.is_dir())
    }

    fn firmware_roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(d) = self.data_dir() {
            roots.push(d);
        }
        for d in &self.search_dirs {
            roots.push(d.join("share"));
            roots.push(d.join("../share/qemu"));
            roots.push(d.clone());
        }
        roots.extend(
            ["/usr/share/OVMF", "/usr/share/qemu", "/usr/share/AAVMF", "/usr/share/edk2/ovmf",
             "/usr/share/qemu-efi-aarch64", "/opt/homebrew/share/qemu", "/usr/local/share/qemu"]
                .iter()
                .map(PathBuf::from),
        );
        roots
    }

    /// Zoek een passend (code, vars)-paar. Bij `secure` eerst firmware met
    /// vooraf ingeschreven Microsoft-sleutels (Secure Boot meteen actief).
    pub fn uefi(&self, arch: Arch, secure: bool) -> Option<Firmware> {
        let pairs: &[(&str, &str)] = match (arch, secure) {
            (Arch::X86_64, true) => &[
                ("OVMF_CODE_4M.secboot.fd", "OVMF_VARS_4M.ms.fd"),
                ("OVMF_CODE.secboot.fd", "OVMF_VARS.ms.fd"),
                ("OVMF_CODE.secboot.fd", "OVMF_VARS.secboot.fd"),
                ("edk2-x86_64-secure-code.fd", "edk2-i386-vars.fd"),
            ],
            (Arch::X86_64, false) => &[
                ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"),
                ("OVMF_CODE.fd", "OVMF_VARS.fd"),
                ("edk2-x86_64-code.fd", "edk2-i386-vars.fd"),
            ],
            (Arch::Aarch64, _) => &[
                ("edk2-aarch64-code.fd", "edk2-arm-vars.fd"),
                ("AAVMF_CODE.fd", "AAVMF_VARS.fd"),
            ],
            (Arch::Riscv64, _) => &[
                ("edk2-riscv-code.fd", "edk2-riscv-vars.fd"),
                ("RISCV_VIRT_CODE.fd", "RISCV_VIRT_VARS.fd"),
            ],
        };
        let roots = self.firmware_roots();
        for (code, vars) in pairs {
            for r in &roots {
                let (c, v) = (r.join(code), r.join(vars));
                if c.is_file() && v.is_file() {
                    return Some(Firmware { code: c, vars_template: v, secure: secure && arch == Arch::X86_64 });
                }
            }
        }
        None
    }
}

/// Hoe het beeld van de VM getoond wordt.
#[derive(Debug, Clone, PartialEq)]
pub enum Display {
    /// In de YorVM-app via VNC-over-websocket (noVNC). Alleen op 127.0.0.1,
    /// met wachtwoord dat na het starten via QMP gezet wordt.
    InApp { vnc_display: u16, ws_port: u16, extra: Vec<ExtraScreen> },
    /// Eigen QEMU-venster: "cocoa", "gtk", "sdl".
    Window(String),
    /// Geen beeld.
    Headless,
}

/// Extra scherm (scherm 2 en verder): eigen VNC-server op een eigen uitgang
/// van de virtio-GPU (`display=gpu0,head=N`), met hetzelfde wachtwoord.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraScreen {
    pub vnc_display: u16,
    pub ws_port: u16,
}

/// QEMU-id van de VNC-server voor scherm `head` (scherm 1 heet "default").
pub fn vnc_id(head: usize) -> String {
    format!("scherm{}", head + 1)
}

/// Opties die per start verschillen (niet opgeslagen in de VM-config).
/// Beginresolutie van het scherm: 16:9.
pub const DEFAULT_XRES: u32 = 1920;
pub const DEFAULT_YRES: u32 = 1080;

/// Grootste scherm van deze computer (door de app gezet). De virtuele
/// grafische kaart krijgt minstens die maat mee: de Windows-driver (viogpudo)
/// weigert een resolutie boven xres/yres en valt dan terug op 1280x800,
/// waardoor seamless en volledig scherm op een groot scherm niet klopten.
static HOST_W: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static HOST_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_host_screen(w: u32, h: u32) {
    HOST_W.store(w.min(7680), std::sync::atomic::Ordering::Relaxed);
    HOST_H.store(h.min(4320), std::sync::atomic::Ordering::Relaxed);
}

fn gpu_res() -> (u32, u32) {
    // Vast op 1920x1080. Een grotere beginmaat (b.v. 2560x1440 van een extern
    // scherm) liet een Windows-VM starten met "Display output is not active"
    // (F51). De resolutie volgt daarna het vak of het scherm via de
    // resolutiedienst in de VM; de maat van de host wordt alleen onthouden.
    let _ = (HOST_W.load(std::sync::atomic::Ordering::Relaxed), HOST_H.load(std::sync::atomic::Ordering::Relaxed));
    (DEFAULT_XRES, DEFAULT_YRES)
}

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub qmp_port: u16,
    pub display: Display,
    pub boot_from_iso: bool,
    /// UEFI: (code, persoonlijke kopie van de vars).
    pub firmware: Option<(PathBuf, PathBuf)>,
    pub secure_boot: bool,
    /// Verbinding met een draaiende software-TPM.
    pub tpm: Option<TpmEndpoint>,
    /// Map met autounattend.xml (Windows 11-controles overslaan zonder TPM).
    pub unattend_dir: Option<PathBuf>,
    /// `-L`-map voor meegebundelde QEMU.
    pub data_dir: Option<PathBuf>,
    /// Klembord delen (alleen als QEMU qemu-vdagent ondersteunt).
    pub clipboard: bool,
    /// VNC-server kijkt elke N ms naar nieuw beeld (alleen de QEMU-build van YorVM
    /// kent `refresh=N`; `None` = de standaard van QEMU, 30 ms, hooguit 33 fps).
    pub vnc_refresh_ms: Option<u32>,
    /// TCP-poort voor de seamless-agent in de guest (virtio-poort
    /// `org.yorvm.seamless.0`); `None` = geen seamless-kanaal.
    pub seamless_port: Option<u16>,
    /// Poort op 127.0.0.1 die naar poort 22 van de VM loopt (Terminal (SSH)).
    pub ssh_port: Option<u16>,
    /// Tweede QMP-poort, alleen voor gebeurtenissen (b.v. "guest wil herstarten").
    /// Is die gezet, dan sluit QEMU af bij een reboot en start YorVM een nieuw
    /// proces: robuuster dan een reset binnen hetzelfde proces (WHPX!).
    pub events_port: Option<u16>,
    /// Te gebruiken accelerator. `None` = QEMU laten kiezen uit de lijst
    /// (native, met TCG als vangnet).
    pub accel: Option<Accelerator>,
    /// Poort van de draaiende YorNet-switch per netwerk-id.
    pub yornet_ports: HashMap<String, u16>,
    /// Audio-backend van de host (b.v. "pa", "coreaudio", "dsound"); `None` = geen geluid.
    pub audio: Option<String>,
    /// Gedeelde mappen via virtio-9p (Linux/macOS-host).
    pub virtfs: bool,
    /// USB-doorgifte beschikbaar in deze QEMU-build.
    pub usb_host: bool,
    /// Bestand met het wachtwoord van een versleutelde schijf (wordt na het starten gewist).
    pub secret_file: Option<PathBuf>,
    /// Automatische Linux-installatie: kernel + initrd uit de ISO, met eigen opstartregel.
    pub direct_kernel: Option<DirectKernel>,
    /// Windows: USB via usbredir + UsbDk (QEMU-id van het apparaat -> TCP-poort).
    pub usb_redir_ports: HashMap<String, u16>,
    /// macOS: USB-sticks als schijf (QEMU-id van het apparaat -> /dev/rdiskN).
    pub usb_disks: HashMap<String, PathBuf>,
    /// Extra cd-station (b.v. de virtio-win-drivers voor Windows-guests).
    pub extra_cd: Option<PathBuf>,
    /// Map voor het YorVM-station in de guest (script + gedeelde mappen).
    pub tools_dir: Option<PathBuf>,
}

/// Rechtstreeks een kernel starten (alleen bij de eerste start van een
/// automatische Linux-installatie; daarna start de VM gewoon van de schijf).
#[derive(Debug, Clone, PartialEq)]
pub struct DirectKernel {
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub append: String,
}

/// Komma's in waarden moeten in QEMU-opties verdubbeld worden
/// (anders wordt een pad met een komma als twee opties gelezen).
pub fn qesc(p: impl AsRef<std::ffi::OsStr>) -> String {
    p.as_ref().to_string_lossy().replace(',', ",,")
}

/// Interval (ms) voor de VNC-server van QEMU, of `None` voor de standaard van QEMU.
///
/// De optie `refresh=N` bestaat alleen in de QEMU-build van YorVM
/// (`patches/qemu/0004`); een andere QEMU weigert ze en start dan niet. Die build
/// herkennen we op Windows aan `yorvm-tpm` naast QEMU (zelfde bouwscript).
/// `YORVM_VNC_REFRESH=N` dwingt een waarde af, `0` zet de optie uit.
pub fn vnc_refresh_ms(locator: &QemuLocator) -> Option<u32> {
    if let Ok(v) = std::env::var("YORVM_VNC_REFRESH") {
        return v.trim().parse::<u32>().ok().filter(|n| (1..=1000).contains(n));
    }
    (cfg!(windows) && locator.find("yorvm-tpm").is_some()).then_some(4)
}

impl LaunchOptions {
    pub fn simple(qmp_port: u16, display: Display) -> Self {
        LaunchOptions {
            qmp_port, display, boot_from_iso: false, firmware: None, secure_boot: false,
            tpm: None, unattend_dir: None, data_dir: None, accel: None,
            clipboard: false,
            vnc_refresh_ms: None,
            seamless_port: None,
            ssh_port: None,
            events_port: None,
            yornet_ports: HashMap::new(),
            audio: None,
            virtfs: false,
            usb_host: false,
            secret_file: None,
            direct_kernel: None,
            usb_redir_ports: HashMap::new(),
            usb_disks: HashMap::new(),
            extra_cd: None,
            tools_dir: None,
        }
    }
}

/// Bouwt de QEMU-argumenten. Puur (geen I/O), dus goed testbaar.
pub fn build_args(vm: &VmConfig, disk: &Path, host: &HostInfo, opts: &LaunchOptions) -> Vec<String> {
    let (xres, yres) = gpu_res();
    let mut a: Vec<String> = Vec::new();
    let mut push = |s: &str| a.push(s.to_string());

    if let Some(d) = &opts.data_dir {
        push("-L");
        push(&d.display().to_string());
    }

    push("-name");
    push(&vm.name);

    // Windows verwacht dat de hardwareklok de lokale tijd toont (QEMU geeft
    // standaard UTC door). Zonder dit staat de klok in de VM een of meer uren
    // fout, wat inloggen bij Microsoft en updates tijdens de installatie
    // verstoort.
    if vm.windows_guest {
        push("-rtc");
        push("base=localtime");
    }
    push("-machine");
    if opts.secure_boot {
        push(&format!("{},smm=on", vm.arch.machine()));
        push("-global");
        push("driver=cfi.pflash01,property=secure,value=on");
    } else if vm.arch == Arch::Aarch64 && opts.accel == Some(Accelerator::Kvm) {
        // KVM op ARM gebruikt de interruptcontroller (GIC) van de echte
        // processor; de standaard (GICv2) bestaat op de meeste ARM-servers niet.
        push("virt,gic-version=max");
    } else {
        push(vm.arch.machine());
    }

    let accels = match opts.accel {
        Some(a) => vec![a],
        None => host.accelerators_for(vm.arch),
    };
    for accel in &accels {
        push("-accel");
        push(accel.qemu_name());
    }


    // "host" geeft de beste prestaties, maar werkt niet onder TCG. WHPX
    // ondersteunt "host" niet betrouwbaar, dus daar "max".
    // Op Windows-ARM (WHPX) is "host" juist vereist; op Windows-x86 negeert
    // QEMU de waarde en gebruiken we het veilige "max".
    let cpu_host = host.is_native(vm.arch)
        && !accels.contains(&Accelerator::Tcg)
        && !(host.os == HostOs::Windows && vm.arch == Arch::X86_64);
    push("-cpu");
    push(if vm.cpu_compat && vm.arch == Arch::X86_64 {
        "Nehalem"
    } else if cpu_host {
        "host"
    } else {
        "max"
    });

    push("-smp");
    push(&vm.cpus.to_string());
    push("-m");
    push(&vm.memory_mb.to_string());

    if let Some((code, vars)) = &opts.firmware {
        push("-drive");
        push(&format!("if=pflash,format=raw,unit=0,readonly=on,file={}", qesc(code)));
        push("-drive");
        push(&format!("if=pflash,format=raw,unit=1,file={}", qesc(vars)));
    }

    // Hoofdschijf (eventueel versleuteld: het wachtwoord komt uit een tijdelijk bestand)
    let mut disk_opts = format!("file={},format=qcow2,if=none,id=disk0", qesc(disk));
    if let Some(sf) = &opts.secret_file {
        push("-object");
        push(&format!("secret,id=yorvm-key,format=raw,file={}", qesc(sf)));
        disk_opts.push_str(",encrypt.key-secret=yorvm-key");
    }
    push("-drive");
    push(&disk_opts);
    push("-device");
    match vm.disk_bus {
        DiskBus::Virtio => push("virtio-blk-pci,drive=disk0,id=yorvm-disk,bootindex=1"),
        DiskBus::Sata => push("ide-hd,drive=disk0,bus=ide.0,id=yorvm-disk,bootindex=1"),
        DiskBus::Nvme => push("nvme,drive=disk0,serial=yorvm0001,id=yorvm-disk,bootindex=1"),
    }

    // Installatie-ISO
    if let Some(iso) = &vm.iso {
        push("-drive");
        push(&format!("file={},media=cdrom,if=none,id=cd0,readonly=on", qesc(iso)));
        // Met -kernel (automatische Linux-installatie) neemt QEMU zelf
        // bootindex 0 voor de kernel; de cd mag die dan niet ook claimen.
        let idx = if opts.boot_from_iso && opts.direct_kernel.is_none() { 0 } else { 2 };
        if vm.arch == Arch::X86_64 {
            push("-device");
            push(&format!("ide-cd,drive=cd0,bus=ide.1,id=yorvm-cd,bootindex={idx}"));
        } else {
            push("-device");
            push("virtio-scsi-pci,id=scsi0");
            push("-device");
            push(&format!("scsi-cd,drive=cd0,bus=scsi0.0,id=yorvm-cd,bootindex={idx}"));
        }
    }

    // Tweede cd-station (drivers en hulpprogramma's voor de guest)
    if let Some(cd) = &opts.extra_cd {
        push("-drive");
        push(&format!("file={},media=cdrom,if=none,id=cd1,readonly=on", qesc(cd)));
        push("-device");
        if vm.arch == Arch::X86_64 {
            push("ide-cd,drive=cd1,bus=ide.2,id=yorvm-cd2");
        } else {
            if vm.iso.is_none() {
                push("virtio-scsi-pci,id=scsi0");
                push("-device");
            }
            push("scsi-cd,drive=cd1,bus=scsi0.0,id=yorvm-cd2");
        }
    }

    // Rechtstreeks een kernel starten (automatische Linux-installatie)
    if let Some(k) = &opts.direct_kernel {
        push("-kernel");
        push(&k.kernel.display().to_string());
        push("-initrd");
        push(&k.initrd.display().to_string());
        push("-append");
        push(&k.append);
    }

    // Netwerk: één netdev + kaart per adapter, elk met een eigen vast MAC-adres.
    let mut any_nic = false;
    for (i, mode) in vm.nics().into_iter().enumerate() {
        let netdev = match mode {
            NetMode::None => continue,
            NetMode::Nat => {
                // User-mode NAT werkt overal zonder admin-rechten.
                let mut n = format!("user,id=net{i}");
                if i == 0 {
                    for pf in &vm.port_forwards {
                        let proto = match pf.protocol { Protocol::Tcp => "tcp", Protocol::Udp => "udp" };
                        let bind = if pf.expose_to_lan { "" } else { "127.0.0.1" };
                        n.push_str(&format!(",hostfwd={proto}:{bind}:{}-:{}", pf.host_port, pf.guest_port));
                    }
                    if let Some(p) = opts.ssh_port {
                        n.push_str(&format!(",hostfwd=tcp:127.0.0.1:{p}-:22"));
                    }
                }
                n
            }
            NetMode::Yornet(id) => match opts.yornet_ports.get(id) {
                Some(port) => format!("stream,id=net{i},server=off,addr.type=inet,addr.host=127.0.0.1,addr.port={port}"),
                None => continue, // netwerk niet gestart: kaart zonder kabel liever dan een crash
            },
            NetMode::Bridged(value) => {
                // `value` = de echte netwerkkaart (of brug); YorVM maakt zelf de
                // TAP-adapter/brug/dienst aan (zie hostsetup.rs).
                let target = crate::hostsetup::bridge_target(host.os, &vm.id, i, value);
                match host.os {
                    // Wifi onder Linux: via de wifi-bridge (MAC-vertaling), zoals een YorNet
                    HostOs::Linux if opts.yornet_ports.contains_key(&format!("wifi:{value}")) => {
                        let port = opts.yornet_ports[&format!("wifi:{value}")];
                        format!("stream,id=net{i},server=off,addr.type=inet,addr.host=127.0.0.1,addr.port={port}")
                    }
                    // Brug via qemu-bridge-helper
                    HostOs::Linux => format!("bridge,id=net{i},br={}", qesc(&target)),
                    // TAP-adapter (OpenVPN tap-windows6) in een Windows-netwerkbrug
                    HostOs::Windows => format!("tap,id=net{i},ifname={}", qesc(&target)),
                    // socket_vmnet (Apple vmnet, bridged) via een Unix-socket
                    _ => format!("stream,id=net{i},server=off,addr.type=unix,addr.path={}", qesc(&target)),
                }
            }
        };
        push("-netdev");
        push(&netdev);
        push("-device");
        push(&format!("{},netdev=net{i},mac={},id=yorvm-nic{i}", vm.nic.qemu_name(), vm.mac(i)));
        any_nic = true;
    }
    if !any_nic {
        push("-nic");
        push("none");
    }

    // Gedeeld klembord via de SPICE-agent in de guest (werkt ook over VNC).
    if opts.clipboard {
        push("-chardev");
        push("qemu-vdagent,id=vdagent,clipboard=on");
        push("-device");
        push("virtio-serial-pci,id=yorvm-vser");
        push("-device");
        push("virtserialport,chardev=vdagent,name=com.redhat.spice.0,id=yorvm-vdport");
    }
    // Seamless: de agent in de guest schrijft vensterposities naar deze poort.
    if let Some(p) = opts.seamless_port {
        if !opts.clipboard {
            push("-device");
            push("virtio-serial-pci,id=yorvm-vser");
        }
        push("-chardev");
        push(&format!("socket,id=seamless,host=127.0.0.1,port={p},server=on,wait=off"));
        push("-device");
        push(&format!("virtserialport,chardev=seamless,name={},id=yorvm-seamless", crate::seamless::PORT_NAME));
    }

    // Grafisch + invoer. USB 3 (xHCI) overal: snel genoeg voor doorgegeven
    // USB 3-apparaten, en Windows 8+/Linux hebben de driver standaard.
    // Meer dan een scherm: de GPU krijgt een id (voor `display=` van de extra
    // VNC-servers) en evenveel uitgangen.
    let screens = match &opts.display {
        Display::InApp { extra, .. } => extra.len() + 1,
        _ => vm.effective_screens() as usize,
    };
    if vm.arch == Arch::X86_64 && screens > 1 {
        push("-vga");
        push("none");
        push("-device");
        push(&format!("virtio-vga,id=gpu0,max_outputs={screens},xres={xres},yres={yres}"));
        push("-device");
        push("qemu-xhci,id=xhci,p2=8,p3=8");
    } else if vm.arch == Arch::X86_64 {
        push("-vga");
        push("virtio");
        // Beginresolutie 16:9 (Full HD) in plaats van de 4:3 van de VGA-kaart;
        // met automatisch aanpassen volgt de guest daarna het venster.
        push("-global");
        push(&format!("virtio-vga.xres={xres}"));
        push("-global");
        push(&format!("virtio-vga.yres={yres}"));
        push("-device");
        push("qemu-xhci,id=xhci,p2=8,p3=8");
    } else {
        // Windows op ARM toont tijdens het opstarten alleen beeld via een
        // eenvoudige framebuffer; virtio-gpu werkt daar niet mee.
        push("-device");
        push(if vm.windows_guest {
            "ramfb".to_string()
        } else {
            format!("virtio-gpu-pci,id=gpu0,max_outputs={screens},xres={xres},yres={yres}")
        }.as_str());
        push("-device");
        push("qemu-xhci,id=xhci,p2=8,p3=8");
        push("-device");
        push("usb-kbd,bus=xhci.0");
    }
    let usb_bus = "xhci.0";
    push("-device");
    push(&format!("usb-tablet,bus={usb_bus}"));

    // PCI-doorgifte (VFIO): alleen op een Linux-host; launch controleert vooraf
    // of de apparaten klaar zijn.
    if host.os == HostOs::Linux {
        for d in &vm.pci_devices {
            for x in crate::pci::qemu_args(d) {
                push(&x);
            }
        }
    }

    // USB-doorgifte: op vendor/product-id, dus ook als het apparaat later
    // ingeprikt wordt, gaat het naar de VM.
    // Windows: via usbredir + UsbDk (apparaat wordt uitgeleend, geen driverwissel).
    for d in &vm.usb_devices {
        if let Some(port) = opts.usb_redir_ports.get(&d.qemu_id()) {
            for x in crate::usbredir::qemu_args(d, *port, usb_bus) {
                push(&x);
            }
        } else if let Some(raw) = opts.usb_disks.get(&d.qemu_id()) {
            // macOS: USB-stick als schijf (macOS houdt opslag anders zelf vast)
            for x in crate::macusb::qemu_args(d, raw, usb_bus) {
                push(&x);
            }
        } else if opts.usb_host {
            push("-device");
            push(&format!(
                "usb-host,vendorid=0x{:04x},productid=0x{:04x},id={},bus={usb_bus}",
                d.vendor_id, d.product_id, d.qemu_id()
            ));
        }
    }

    // YorVM-station (alleen-lezen USB-stick met script + lijst gedeelde mappen)
    if let Some(dir) = &opts.tools_dir {
        push("-drive");
        push(&format!(
            "file=fat:ro:{},format=raw,if=none,id=yorvmtools,readonly=on,file.label={}",
            qesc(dir),
            crate::guest::TOOLS_LABEL
        ));
        push("-device");
        push(&format!("usb-storage,drive=yorvmtools,bus={usb_bus},removable=on"));
    }

    // Geluid (uitvoer + microfoon). x86: Intel HDA (driver zit in Windows en
    // Linux); ARM/RISC-V: USB-audio, want Windows op ARM heeft geen HDA-driver.
    if let (true, Some(backend)) = (vm.sound, &opts.audio) {
        push("-audiodev");
        push(&format!("{backend},id=snd0"));
        if vm.arch == Arch::X86_64 {
            push("-device");
            push("intel-hda,id=yorvm-hda");
            push("-device");
            push("hda-duplex,audiodev=snd0,bus=yorvm-hda.0");
        } else {
            push("-device");
            push(&format!("usb-audio,audiodev=snd0,bus={usb_bus},multi=on"));
        }
    }

    // Gedeelde mappen via virtio-9p (snel, Linux-guests mounten met één regel).
    // Windows-guests en Windows-hosts gebruiken de WebDAV-share (zie share.rs).
    if opts.virtfs {
        for (i, sf) in vm.shares.iter().enumerate() {
            let ro = if sf.read_only { ",readonly=on" } else { "" };
            push("-virtfs");
            push(&format!("local,path={},mount_tag={},security_model=none,id=share{i}{ro}", qesc(&sf.path), sf.name));
        }
    }

    // TPM 2.0
    if let Some(ep) = &opts.tpm {
        push("-chardev");
        match ep {
            TpmEndpoint::Unix(sock) => {
                push(&format!("socket,id=chrtpm,path={}", sock.display()));
                push("-tpmdev");
                push("emulator,id=tpm0,chardev=chrtpm");
            }
            // Windows: controle én commando's over TCP (QEMU-patch data-addr).
            TpmEndpoint::Tcp { ctrl, data } => {
                push(&format!("socket,id=chrtpm,host=127.0.0.1,port={ctrl}"));
                push("-tpmdev");
                push(&format!("emulator,id=tpm0,chardev=chrtpm,data-addr=127.0.0.1:{data}"));
            }
        }
        push("-device");
        push(if vm.arch == Arch::X86_64 { "tpm-tis,tpmdev=tpm0" } else { "tpm-tis-device,tpmdev=tpm0" });
    }

    // Antwoordbestand als virtuele USB-stick (alleen-lezen FAT van een map).
    // Label CIDATA: zo vindt cloud-init (Ubuntu autoinstall) het ook.
    if let Some(dir) = &opts.unattend_dir {
        push("-drive");
        push(&format!("file=fat:ro:{},format=raw,if=none,id=unattend,readonly=on,file.label=CIDATA", qesc(dir)));
        push("-device");
        push(&format!("usb-storage,drive=unattend,bus={usb_bus},removable=on"));
    }

    match &opts.display {
        Display::InApp { vnc_display, ws_port, extra } => {
            push("-display");
            push("none");
            push("-vnc");
            // Snelle klok van de VNC-server (QEMU-patch 0004, zie docs/VLOEIEND-BEELD.md).
            let refresh = opts.vnc_refresh_ms.map(|n| format!(",refresh={n}")).unwrap_or_default();
            push(&format!("127.0.0.1:{vnc_display},websocket=127.0.0.1:{ws_port},password=on,lossy=on{refresh}"));
            for (i, s) in extra.iter().enumerate() {
                let head = i + 1;
                push("-vnc");
                push(&format!(
                    "127.0.0.1:{},websocket=127.0.0.1:{},password=on,lossy=on{refresh},id={},display=gpu0,head={head}",
                    s.vnc_display, s.ws_port, vnc_id(head)
                ));
            }
        }
        Display::Window(w) => {
            push("-display");
            push(w);
        }
        Display::Headless => {
            push("-display");
            push("none");
        }
    }

    push("-qmp");
    push(&format!("tcp:127.0.0.1:{},server=on,wait=off", opts.qmp_port));
    if let Some(ev) = opts.events_port {
        push("-qmp");
        push(&format!("tcp:127.0.0.1:{ev},server=on,wait=off"));
        // Reboot = afsluiten; YorVM start daarna een vers proces.
        push("-action");
        push("reboot=shutdown");
    }

    a.extend(vm.extra_args.iter().cloned());
    a
}

/// Maak een nieuwe qcow2-schijf (groeit dynamisch, neemt dus weinig ruimte in).
pub fn create_disk(locator: &QemuLocator, path: &Path, size_gb: u32) -> Result<()> {
    let status = background(&mut Command::new(locator.img()?))
        .args(["create", "-f", "qcow2"])
        .arg(path)
        .arg(format!("{size_gb}G"))
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(Error::Qemu(format!("qemu-img create faalde ({status})")));
    }
    Ok(())
}

/// Op Windows geen zwart consolevenster openen voor achtergrondprocessen.
fn background(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Hulpprocessen (QEMU, swtpm, usbredir, netwerk) in een Windows-taakobject
/// van YorVM zetten. Ze blijven kindprocessen van YorVM, en stopt YorVM om
/// welke reden ook (ook een crash of Taakbeheer), dan sluit Windows ze mee af.
/// Er blijft dus nooit een losse QEMU achter. Op andere systemen doet dit niets.
pub fn contain(child: &Child) {
    #[cfg(windows)]
    winjob::assign(child);
    #[cfg(not(windows))]
    let _ = child;
}

#[cfg(windows)]
mod winjob {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    #[repr(C)]
    struct BasicLimit {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    }

    /// Het taakobject leeft zo lang als YorVM; de handle wordt nooit gesloten,
    /// Windows sluit hem bij het einde van het proces en stopt dan alles erin.
    fn job() -> Option<usize> {
        static JOB: OnceLock<Option<usize>> = OnceLock::new();
        *JOB.get_or_init(|| unsafe {
            let h = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut info: ExtendedLimit = std::mem::zeroed();
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &info as *const ExtendedLimit as *const c_void,
                std::mem::size_of::<ExtendedLimit>() as u32,
            );
            (ok != 0).then_some(h as usize)
        })
    }

    pub fn assign(child: &std::process::Child) {
        if let Some(h) = job() {
            unsafe {
                AssignProcessToJobObject(h as *mut c_void, child.as_raw_handle() as *mut c_void);
            }
        }
    }
}

/// `Command` zonder consolevenster (Windows).
pub fn background_cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    background(&mut c);
    c
}

/// Start QEMU. Alle uitvoer gaat naar `log` (qemu.log in de VM-map).
///
/// Belangrijk: de uitvoer wordt continu weggeschreven. Een volle, ongelezen
/// pipe laat QEMU anders vastlopen zodra het veel waarschuwingen schrijft
/// (op Windows is die buffer maar enkele KB).
pub fn spawn(locator: &QemuLocator, arch: Arch, args: &[String], log: &Path) -> Result<Child> {
    let mut file = std::fs::File::create(log)?;
    use std::io::Write;
    let _ = writeln!(file, "# {} {}", arch.qemu_binary(), args.join(" "));
    let mut cmd = Command::new(locator.system(arch)?);
    // QEMU zoekt een keymap eerst als los bestand in de werkmap. Op Windows
    // staat in C:\Windows\System32 een map "en-US"; vanuit die werkmap faalt
    // VNC dan met "Could not open 'en-us': Permission denied". Daarom draait
    // QEMU altijd in de VM-map.
    if let Some(dir) = log.parent().filter(|d| d.is_absolute() && d.is_dir()) {
        cmd.current_dir(dir);
    }
    let mut child = background(&mut cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    contain(&child);
    if let Some(mut err) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut err, &mut file);
        });
    }
    Ok(child)
}

/// Laatste regels van een logbestand (voor foutmeldingen).
pub fn log_tail(log: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let all: Vec<&str> = text.lines().filter(|l| !l.starts_with("# ")).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Software-TPM die YorVM kan starten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TpmBin {
    Swtpm(PathBuf),
    Yorvm(PathBuf),
}

/// Waar QEMU de TPM vindt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TpmEndpoint {
    /// Controlesocket; het commandokanaal gaat via CMD_SET_DATAFD.
    Unix(PathBuf),
    /// Twee lokale TCP-poorten (Windows).
    Tcp { ctrl: u16, data: u16 },
}

/// Start de gekozen TPM voor een VM; hij stopt vanzelf als QEMU stopt.
pub fn spawn_tpm(bin: &TpmBin, state_dir: &Path) -> Result<(Child, TpmEndpoint)> {
    match bin {
        TpmBin::Swtpm(p) => spawn_swtpm(p, state_dir).map(|(c, s)| (c, TpmEndpoint::Unix(s))),
        TpmBin::Yorvm(p) => spawn_yorvm_tpm(p, state_dir),
    }
}

/// Start yorvm-tpm en lees de poorten (of het socketpad) uit zijn eerste regel.
pub fn spawn_yorvm_tpm(bin: &Path, state_dir: &Path) -> Result<(Child, TpmEndpoint)> {
    use std::io::BufRead;
    std::fs::create_dir_all(state_dir)?;
    let mut cmd = Command::new(bin);
    cmd.arg("--state").arg(state_dir);
    if !cfg!(windows) {
        cmd.arg("--ctrl").arg(format!("unix:{}", state_dir.join("yorvm-tpm.sock").display()));
    }
    let mut child = background(&mut cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    contain(&child);
    let out = child.stdout.take().ok_or_else(|| Error::Qemu("yorvm-tpm zonder uitvoer".into()))?;
    if let Some(mut e) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        });
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let mut r = std::io::BufReader::new(out);
        let _ = r.read_line(&mut line);
        let _ = tx.send(line);
        let _ = std::io::copy(&mut r, &mut std::io::sink());
    });
    let line = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(l) => l,
        Err(_) => {
            let _ = child.kill();
            return Err(Error::Qemu("yorvm-tpm startte niet op tijd".into()));
        }
    };
    parse_tpm_banner(&line).ok_or_else(|| {
        let _ = child.kill();
        Error::Qemu(format!("yorvm-tpm: onverwachte uitvoer {line:?}"))
    }).map(|ep| (child, ep))
}

/// `YORVM-TPM ctrl=40875 data=36095` of `YORVM-TPM ctrl=/pad/yorvm-tpm.sock`.
pub fn parse_tpm_banner(line: &str) -> Option<TpmEndpoint> {
    let rest = line.trim().strip_prefix("YORVM-TPM ")?;
    let mut ctrl = None;
    let mut data = None;
    for part in rest.split_whitespace() {
        if let Some(v) = part.strip_prefix("ctrl=") {
            ctrl = Some(v.to_string());
        } else if let Some(v) = part.strip_prefix("data=") {
            data = v.parse::<u16>().ok();
        }
    }
    let ctrl = ctrl?;
    match (ctrl.parse::<u16>(), data) {
        (Ok(c), Some(d)) => Some(TpmEndpoint::Tcp { ctrl: c, data: d }),
        (Err(_), None) => Some(TpmEndpoint::Unix(PathBuf::from(ctrl))),
        _ => None,
    }
}

/// Start swtpm voor een VM. Stopt vanzelf (`--terminate`) zodra QEMU de
/// verbinding sluit. De TPM-staat blijft bewaard in `state_dir`.
pub fn spawn_swtpm(swtpm: &Path, state_dir: &Path) -> Result<(Child, PathBuf)> {
    std::fs::create_dir_all(state_dir)?;
    let sock = state_dir.join("swtpm.sock");
    let _ = std::fs::remove_file(&sock);
    let mut child = background(&mut Command::new(swtpm))
        .arg("socket")
        .arg("--tpm2")
        .arg("--tpmstate")
        .arg(format!("dir={}", state_dir.display()))
        .arg("--ctrl")
        .arg(format!("type=unixio,path={}", sock.display()))
        .arg("--terminate")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    contain(&child);
    let start = Instant::now();
    while !sock.exists() {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(Error::Qemu(format!("swtpm stopte meteen ({st})")));
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            return Err(Error::Qemu("swtpm-socket verscheen niet".into()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok((child, sock))
}

/// Ondersteunt deze QEMU een bepaald chardev-type (b.v. "qemu-vdagent")?
pub fn supports_chardev(locator: &QemuLocator, arch: Arch, kind: &str) -> bool {
    crate::devices::qemu_help(locator, arch, &["-chardev", "help"]).split_whitespace().any(|w| w == kind)
}

/// Vraag het OS om een vrije TCP-poort.
pub fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

/// Vrij VNC-displaynummer (poort 5900 + n).
pub fn free_vnc_display() -> Result<u16> {
    free_vnc_display_except(&[])
}

/// Vrij VNC-nummer dat nog niet in `taken` staat (voor meerdere schermen).
pub fn free_vnc_display_except(taken: &[u16]) -> Result<u16> {
    (10..200u16)
        .filter(|n| !taken.contains(n))
        .find(|n| std::net::TcpListener::bind(("127.0.0.1", 5900 + n)).is_ok())
        .ok_or_else(|| Error::Qemu("geen vrije VNC-poort".into()))
}

/// Willekeurig VNC-wachtwoord (VNC gebruikt max. 8 tekens).
pub fn random_password() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut h = RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    let mut x = h.finish();
    (0..8).map(|_| { let c = CHARS[(x % CHARS.len() as u64) as usize] as char; x /= CHARS.len() as u64; c }).collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn windows_guests_get_a_local_time_clock() {
        let host = HostInfo::detect();
        let opts = opts();
        let win = templates::find("windows11").unwrap().instantiate("W");
        let a = build_args(&win, std::path::Path::new("/d.qcow2"), &host, &opts);
        let i = a.iter().position(|x| x == "-rtc").expect("-rtc voor Windows");
        assert_eq!(a[i + 1], "base=localtime");
        let lin = templates::find("linux-x86").unwrap().instantiate("L");
        assert!(!build_args(&lin, std::path::Path::new("/d.qcow2"), &host, &opts).contains(&"-rtc".to_string()));
    }

    #[test]
    fn tpm_banner_and_windows_tcp_args() {
        assert_eq!(parse_tpm_banner("YORVM-TPM ctrl=40875 data=36095\n"), Some(TpmEndpoint::Tcp { ctrl: 40875, data: 36095 }));
        assert_eq!(parse_tpm_banner("YORVM-TPM ctrl=/vm/tpm/yorvm-tpm.sock"), Some(TpmEndpoint::Unix("/vm/tpm/yorvm-tpm.sock".into())));
        assert_eq!(parse_tpm_banner("iets anders"), None);
        assert_eq!(parse_tpm_banner("YORVM-TPM ctrl=12"), None, "TCP zonder datapoort");
    }
    use super::*;
    use crate::templates;

    fn opts() -> LaunchOptions {
        let mut o = LaunchOptions::simple(4444, Display::Headless);
        o.boot_from_iso = true;
        o
    }

    #[test]
    fn linux_guest_with_two_screens() {
        let host = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Twee");
        vm.screens = 2;
        let mut o = opts();
        o.display = Display::InApp { vnc_display: 12, ws_port: 6080, extra: vec![ExtraScreen { vnc_display: 13, ws_port: 6081 }] };
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-vga none -device virtio-vga,id=gpu0,max_outputs=2,xres=1920,yres=1080"));
        assert!(a.contains("-vnc 127.0.0.1:12,websocket=127.0.0.1:6080,password=on,lossy=on "));
        assert!(a.contains("-vnc 127.0.0.1:13,websocket=127.0.0.1:6081,password=on,lossy=on,id=scherm2,display=gpu0,head=1"));
        // Seamless-kanaal, ook zonder klembord (dan met eigen virtio-serial).
        o.seamless_port = Some(7001);
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-chardev socket,id=seamless,host=127.0.0.1,port=7001,server=on,wait=off"));
        assert!(a.contains("virtserialport,chardev=seamless,name=org.yorvm.seamless.0"));
        assert_eq!(a.matches("virtio-serial-pci").count(), 1);
        o.seamless_port = None;
        // Een scherm: zoals vroeger.
        o.display = Display::InApp { vnc_display: 12, ws_port: 6080, extra: Vec::new() };
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-vga virtio"));
        assert!(!a.contains("max_outputs"));
        // Windows-guests houden een scherm (de driver kent er maar een).
        let mut win = templates::find("windows11").unwrap().instantiate("W");
        win.screens = 3;
        assert_eq!(win.effective_screens(), 1);
        vm.screens = 9;
        assert_eq!(vm.effective_screens(), 4);
    }

    #[test]
    fn linux_kvm_args() {
        let host = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Test");
        vm.iso = Some("/tmp/ubuntu.iso".into());
        let a = build_args(&vm, Path::new("/tmp/d.qcow2"), &host, &opts()).join(" ");
        assert!(a.contains("-accel kvm -accel tcg"));
        assert!(a.contains("-cpu max")); // TCG als vangnet -> geen "host"
        let mut o = opts();
        o.accel = Some(Accelerator::Kvm);
        let a = build_args(&vm, Path::new("/tmp/d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-accel kvm -cpu host"));
        assert!(a.contains("virtio-blk-pci"));
        assert!(a.contains("ide-cd,drive=cd0,bus=ide.1,id=yorvm-cd,bootindex=0"));
        assert!(a.contains("tcp:127.0.0.1:4444"));
    }

    #[test]
    fn compat_cpu_uses_nehalem_on_x86_only() {
        let host = HostInfo { os: HostOs::Windows, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Whpx) };
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Test");
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &opts()).join(" ");
        assert!(a.contains("-cpu max"));
        vm.cpu_compat = true;
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &opts()).join(" ");
        assert!(a.contains("-cpu Nehalem") && !a.contains("-cpu max"));
    }

    #[test]
    fn x86_guest_on_apple_silicon_is_emulated() {
        let host = HostInfo { os: HostOs::MacOs, arch: Some(Arch::Aarch64), native_accel: Some(Accelerator::Hvf) };
        let vm = templates::find("windows10").unwrap().instantiate("Win");
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &opts()).join(" ");
        assert!(a.contains("-accel tcg"));
        assert!(!a.contains("hvf"));
        assert!(a.contains("-cpu max"));
        assert!(a.contains("e1000"));
    }

    #[test]
    fn arm_guest_on_apple_silicon_uses_hvf_and_uefi() {
        let host = HostInfo { os: HostOs::MacOs, arch: Some(Arch::Aarch64), native_accel: Some(Accelerator::Hvf) };
        let mut vm = templates::find("linux-arm").unwrap().instantiate("Arm");
        vm.iso = Some("a.iso".into());
        let mut o = opts();
        o.firmware = Some(("/fw/code.fd".into(), "/vm/vars.fd".into()));
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-machine virt"));
        assert!(a.contains("-accel hvf -accel tcg"));
        assert!(a.contains("unit=0,readonly=on,file=/fw/code.fd"));
        assert!(a.contains("unit=1,file=/vm/vars.fd"));
        assert!(a.contains("scsi-cd"));
    }

    #[test]
    fn windows11_secure_boot_tpm_and_in_app_display() {
        let host = HostInfo { os: HostOs::Windows, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Whpx) };
        let vm = templates::find("windows11").unwrap().instantiate("Win11");
        let mut o = opts();
        o.secure_boot = true;
        o.firmware = Some(("code.fd".into(), "vars.fd".into()));
        // Windows: yorvm-tpm via TCP (QEMU-patch data-addr).
        o.tpm = Some(TpmEndpoint::Tcp { ctrl: 41001, data: 41002 });
        o.display = Display::InApp { vnc_display: 12, ws_port: 6080, extra: Vec::new() };
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-machine q35,smm=on"));
        assert!(a.contains("property=secure,value=on"));
        assert!(a.contains("-accel whpx -accel tcg"));
        assert!(a.contains("-cpu max"));
        assert!(a.contains("tpm-tis,tpmdev=tpm0"));
        assert!(a.contains("-chardev socket,id=chrtpm,host=127.0.0.1,port=41001"));
        assert!(a.contains("-tpmdev emulator,id=tpm0,chardev=chrtpm,data-addr=127.0.0.1:41002"));
        assert!(a.contains("-display none -vnc 127.0.0.1:12,websocket=127.0.0.1:6080,password=on,lossy=on"));
        assert!(!a.contains("refresh="));
        let mut fast = o.clone();
        fast.vnc_refresh_ms = Some(4);
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &fast).join(" ");
        assert!(a.contains("password=on,lossy=on,refresh=4 "));
    }

    #[test]
    fn port_forwards_and_clipboard() {
        use crate::vm::{PortForward, Protocol};
        let host = HostInfo::detect();
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Srv");
        vm.port_forwards = vec![
            PortForward { protocol: Protocol::Tcp, host_port: 2222, guest_port: 22, expose_to_lan: false },
            PortForward { protocol: Protocol::Udp, host_port: 5353, guest_port: 53, expose_to_lan: true },
        ];
        let mut o = opts();
        o.clipboard = true;
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-netdev user,id=net0,hostfwd=tcp:127.0.0.1:2222-:22,hostfwd=udp::5353-:53"));
        let mut o2 = o.clone();
        o2.ssh_port = Some(40022);
        let a2 = build_args(&vm, Path::new("d.qcow2"), &host, &o2).join(" ");
        assert!(a2.contains("hostfwd=udp::5353-:53,hostfwd=tcp:127.0.0.1:40022-:22"));
        assert!(a.contains(&format!("-device virtio-net-pci,netdev=net0,mac={},id=yorvm-nic0", vm.mac(0))));
        assert!(a.contains("qemu-vdagent,id=vdagent,clipboard=on"));
        vm.network = crate::vm::NetMode::None;
        vm.port_forwards.clear();
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &opts()).join(" ");
        assert!(a.contains("-nic none"));
        assert!(!a.contains("vdagent"));
    }

    #[test]
    fn events_port_makes_reboot_a_shutdown() {
        let host = HostInfo::detect();
        let vm = templates::find("linux-x86").unwrap().instantiate("R");
        let mut o = opts();
        o.events_port = Some(5000);
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-qmp tcp:127.0.0.1:5000,server=on,wait=off -action reboot=shutdown"));
    }

    #[test]
    fn windows_on_arm_with_whpx() {
        let host = HostInfo { os: HostOs::Windows, arch: Some(Arch::Aarch64), native_accel: Some(Accelerator::Whpx) };
        let vm = templates::find("windows11-arm").unwrap().instantiate("Win ARM");
        let mut o = opts();
        o.accel = Some(Accelerator::Whpx);
        o.unattend_dir = Some("/vm/unattend".into());
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-machine virt -accel whpx -cpu host"));
        assert!(a.contains("nvme,drive=disk0"));
        assert!(a.contains("-device ramfb"));
        assert!(!a.contains("virtio-gpu"));
        assert!(a.contains("usb-tablet,bus=xhci.0"));
        assert!(a.contains("usb-storage,drive=unattend,bus=xhci.0"));
        assert!(!a.contains("ehci"));
    }

    #[test]
    fn linux_on_arm_with_kvm_uses_host_gic() {
        let host = HostInfo { os: HostOs::Linux, arch: Some(Arch::Aarch64), native_accel: Some(Accelerator::Kvm) };
        let vm = templates::find("linux-arm").unwrap().instantiate("Pi");
        let mut o = opts();
        o.accel = Some(Accelerator::Kvm);
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-machine virt,gic-version=max -accel kvm -cpu host"));
        assert!(a.contains("virtio-gpu-pci"));
    }

    #[test]
    fn multiple_nics_yornet_and_bridged() {
        use crate::vm::NetMode;
        let host = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Net");
        vm.network = NetMode::Yornet("yornet8".into());
        vm.extra_nics = vec![NetMode::Nat, NetMode::Bridged("br0".into()), NetMode::Yornet("ontbreekt".into())];
        let mut o = opts();
        o.yornet_ports.insert("yornet8".into(), 4100);
        let a = build_args(&vm, Path::new("d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("-netdev stream,id=net0,server=off,addr.type=inet,addr.host=127.0.0.1,addr.port=4100"));
        assert!(a.contains("-netdev user,id=net1 "));
        assert!(a.contains("-netdev bridge,id=net2,br=br0"));
        assert!(!a.contains("net3")); // netwerk niet gestart: geen kaart
        assert_ne!(vm.mac(0), vm.mac(1));
        assert!(a.contains(&vm.mac(2)));
        let win = HostInfo { os: HostOs::Windows, ..host.clone() };
        assert!(build_args(&vm, Path::new("d"), &win, &o).join(" ").contains(&format!("-netdev tap,id=net2,ifname=YorVM {} 3", vm.id)));
        let mac = HostInfo { os: HostOs::MacOs, ..host };
        vm.extra_nics = vec![NetMode::Bridged("/opt/homebrew/var/run/socket_vmnet.bridged.en0".into())];
        assert!(build_args(&vm, Path::new("d"), &mac, &o).join(" ")
            .contains("stream,id=net1,server=off,addr.type=unix,addr.path=/opt/homebrew/var/run/socket_vmnet.bridged.en0"));
    }

    #[test]
    fn usb_sound_shares_encryption_and_kernel() {
        use crate::vm::{SharedFolder, UsbDevice};
        let host = HostInfo::detect();
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Alles");
        vm.usb_devices = vec![UsbDevice { vendor_id: 0x046d, product_id: 0xc52b, name: "Logitech".into() }];
        vm.shares = vec![SharedFolder { name: "docs".into(), path: "/home/jij/Mijn, docs".into(), read_only: true }];
        let mut o = opts();
        o.usb_host = true;
        o.audio = Some("pa".into());
        o.virtfs = true;
        o.secret_file = Some("/vm/key".into());
        o.direct_kernel = Some(DirectKernel { kernel: "/vm/vmlinuz".into(), initrd: "/vm/initrd".into(), append: "autoinstall".into() });
        let a = build_args(&vm, Path::new("/vm/d.qcow2"), &host, &o).join(" ");
        assert!(a.contains("usb-host,vendorid=0x046d,productid=0xc52b,id=usb-046d-c52b,bus=xhci.0"));
        assert!(a.contains("-audiodev pa,id=snd0 -device intel-hda,id=yorvm-hda -device hda-duplex,audiodev=snd0"));
        assert!(a.contains("local,path=/home/jij/Mijn,, docs,mount_tag=docs,security_model=none,id=share0,readonly=on"));
        assert!(a.contains("-object secret,id=yorvm-key,format=raw,file=/vm/key -drive file=/vm/d.qcow2,format=qcow2,if=none,id=disk0,encrypt.key-secret=yorvm-key"));
        assert!(a.contains("-kernel /vm/vmlinuz -initrd /vm/initrd -append autoinstall"));
        // -kernel neemt bootindex 0: de installatie-cd mag dat dan niet ook (F37).
        let mut with_iso = vm.clone();
        with_iso.iso = Some("/iso/debian.iso".into());
        let mut ob = o.clone();
        ob.boot_from_iso = true;
        let ab = build_args(&with_iso, Path::new("/vm/d.qcow2"), &host, &ob).join(" ");
        assert!(ab.contains("id=yorvm-cd,bootindex=2") && !ab.contains("bootindex=0"), "{ab}");
        // Windows-variant: usbredir in plaats van usb-host
        let mut o2 = o.clone();
        o2.usb_redir_ports.insert("usb-046d-c52b".into(), 4000);
        o2.extra_cd = Some("/cache/virtio-win.iso".into());
        let a2 = build_args(&vm, Path::new("/vm/d.qcow2"), &host, &o2).join(" ");
        assert!(a2.contains("usb-redir,chardev=chr-usb-046d-c52b") && !a2.contains("usb-host"));
        assert!(a2.contains("file=/cache/virtio-win.iso,media=cdrom,if=none,id=cd1,readonly=on -device ide-cd,drive=cd1,bus=ide.2"));
        o2.tools_dir = Some("/vm/guest-tools".into());
        let a3 = build_args(&vm, Path::new("d"), &host, &o2).join(" ");
        assert!(a3.contains("file=fat:ro:/vm/guest-tools,format=raw,if=none,id=yorvmtools,readonly=on,file.label=YORVMTOOLS"));
        // Zonder ondersteuning: niets van dat alles.
        let a = build_args(&vm, Path::new("d"), &host, &LaunchOptions::simple(1, Display::Headless)).join(" ");
        assert!(!a.contains("usb-host") && !a.contains("audiodev") && !a.contains("virtfs") && !a.contains("secret"));
        // ARM: USB-audio
        let mut arm = templates::find("windows11-arm").unwrap().instantiate("A");
        arm.sound = true;
        let a = build_args(&arm, Path::new("d"), &host, &o).join(" ");
        assert!(a.contains("usb-audio,audiodev=snd0,bus=xhci.0"));
    }

    #[test]
    fn bundled_secure_boot_firmware_has_microsoft_keys() {
        // Zelfde firmware als de Windows- en macOS-installers meeleveren.
        let fw = Path::new(env!("CARGO_MANIFEST_DIR")).join("../firmware/x86_64");
        let loc = QemuLocator { search_dirs: vec![fw.clone()], bundled: None };
        let f = loc.uefi(Arch::X86_64, true).expect("firmware gevonden");
        assert!(f.secure && f.code.ends_with("OVMF_CODE_4M.secboot.fd") && f.vars_template.ends_with("OVMF_VARS_4M.ms.fd"));
        // De Microsoft-certificaten staan echt in de NVRAM (UTF-16 "Microsoft").
        let vars = std::fs::read(&f.vars_template).unwrap();
        let needle: Vec<u8> = b"Microsoft Corporation".to_vec();
        assert!(vars.windows(needle.len()).any(|w| w == needle.as_slice()), "MS-sleutels ingeschreven");
        // Controlesom klopt met SHA256SUMS
        let sums = std::fs::read_to_string(fw.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("OVMF_VARS_4M.ms.fd") && sums.contains("OVMF_CODE_4M.secboot.fd"));
    }

    #[test]
    fn password_is_8_chars() {
        let p = random_password();
        assert_eq!(p.len(), 8);
        assert_ne!(p, random_password());
    }
}
