//! Een VM volledig opstarten: firmware, TPM, scherm, QEMU, en daarna
//! controleren wat er echt draait. Gedeeld door de app en de CLI.

use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::host::HostInfo;
use crate::qemu::{self, Display, LaunchOptions, QemuLocator};
use crate::qmp::Qmp;
use crate::store::Store;
use crate::vm::{NetMode, VmConfig};
use crate::yornet::{YorNetKind, YorNetManager, YorNetStore};
use crate::{Error, Result};

/// Extra's bij het starten die niet in de VM-config staan.
#[derive(Default, Clone, Copy)]
pub struct StartContext<'a> {
    /// Wachtwoord van een versleutelde VM (wordt nergens bewaard).
    pub password: Option<&'a str>,
    /// Beheer van de YorNet-netwerken (switches en routers).
    pub nets: Option<&'a YorNetManager>,
}

/// Een gedeelde map zoals de VM hem ziet.
#[derive(Debug, Clone, Serialize)]
pub struct ShareView {
    pub name: String,
    pub read_only: bool,
    /// WebDAV-adres in de VM (Windows, Linux, macOS), als de VM via NAT de host bereikt.
    pub webdav_url: Option<String>,
    /// Mount-opdracht voor Linux-guests via virtio-9p (als de host dat ondersteunt).
    pub mount_9p: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    InApp,
    Window,
    Headless,
}

/// Hoe de TPM-eis is ingevuld.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TpmMode {
    /// Geen TPM gevraagd.
    None,
    /// Echte virtuele TPM 2.0 via swtpm.
    Emulated,
    /// swtpm ontbreekt: Windows-setup slaat de controles over via autounattend.xml.
    Bypass,
    /// swtpm ontbreekt en er wordt niet vanaf ISO gestart: geen TPM.
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct VncInfo {
    pub ws_port: u16,
    pub password: String,
    /// Websocket-poorten van scherm 2 en verder (zelfde wachtwoord).
    #[serde(default)]
    pub extra_ws_ports: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub qmp_port: u16,
    pub vnc: Option<VncInfo>,
    /// Socket van het seamless-kanaal (alleen bij beeld in de app).
    #[serde(default)]
    pub seamless_port: Option<u16>,
    /// Poort op 127.0.0.1 naar SSH (poort 22) in de VM, voor "Terminal (SSH)".
    #[serde(default)]
    pub ssh_port: Option<u16>,
    /// Accelerator die QEMU echt gebruikt.
    pub accelerator: Option<String>,
    /// Native accelerator verwacht maar niet gekregen (b.v. WHPX staat uit).
    pub accel_fallback: bool,
    /// Waarom de native accelerator weigerde (laatste regels van zijn log,
    /// dat bewaard blijft als qemu-<accel>.log in de VM-map).
    #[serde(default)]
    pub accel_fallback_reason: Option<String>,
    pub tpm: TpmMode,
    pub secure_boot: bool,
    #[serde(default)]
    pub shares: Vec<ShareView>,
    /// Gebruikte audio-backend (b.v. "pa"), of geen geluid.
    pub audio: Option<String>,
    /// USB-doorgifte werkt met deze QEMU.
    pub usb_host: bool,
    /// Hoe USB doorgegeven wordt: "host" (libusb) of "redir" (Windows: UsbDk).
    pub usb_mode: Option<String>,
    /// Deze start is een automatische installatie.
    pub unattended: bool,
}

pub struct RunningVm {
    pub qemu: Child,
    pub swtpm: Option<Child>,
    pub info: RuntimeInfo,
    /// Hoe het scherm getoond wordt (nodig om na een reboot opnieuw te starten).
    pub mode: DisplayMode,
    /// Gezet als de guest (of de Herstarten-knop) om een reboot vroeg. QEMU
    /// sluit dan af; de app start de VM daarna als nieuw proces.
    pub restart_requested: Arc<AtomicBool>,
    /// Logbestand van QEMU.
    pub log: PathBuf,
    /// WebDAV-server voor gedeelde mappen (stopt samen met de VM).
    pub share_server: Option<crate::share::ShareServer>,
    /// Windows: uitleningen per USB-apparaat (QEMU-id -> usbredirect of USB/IP-brug).
    pub usb_redirs: std::collections::HashMap<String, crate::usbredir::Redirector>,
    /// macOS: USB-sticks die als schijf aan de VM hangen (QEMU-id -> "diskN").
    pub usb_disks: std::collections::HashMap<String, String>,
}

impl RunningVm {
    /// USB-apparaten teruggeven aan de host (Windows: usbredirect stoppen,
    /// macOS: sticks opnieuw koppelen).
    fn release_usb(&mut self) {
        for (_, mut r) in self.usb_redirs.drain() {
            r.stop();
        }
        for (_, disk) in self.usb_disks.drain() {
            crate::macusb::release(&disk);
        }
    }
}

impl Drop for RunningVm {
    fn drop(&mut self) {
        self.release_usb();
    }
}

impl RunningVm {
    /// Moet deze (gestopte) VM opnieuw gestart worden omdat het een reboot was?
    pub fn wants_restart(&self) -> bool {
        self.restart_requested.load(Ordering::SeqCst)
    }

    /// Is QEMU nog actief? Ruimt swtpm op als QEMU gestopt is.
    pub fn alive(&mut self) -> bool {
        let alive = matches!(self.qemu.try_wait(), Ok(None));
        if !alive
            && let Some(t) = &mut self.swtpm {
                let _ = t.kill();
                let _ = t.wait();
            }
        if !alive {
            self.release_usb();
        }
        alive
    }
}

/// Kan de eerste versneller voor deze guest SMM (nodig voor Secure Boot)?
/// WHPX kan het niet (QEMU weigert dan te starten).
pub fn smm_supported(host: &HostInfo, arch: crate::vm::Arch) -> bool {
    !(arch == crate::vm::Arch::X86_64
        && host.accelerators_for(arch).first() == Some(&crate::host::Accelerator::Whpx))
}

pub fn start(
    store: &Store,
    loc: &QemuLocator,
    host: &HostInfo,
    vm: &VmConfig,
    boot_iso: bool,
    mode: DisplayMode,
) -> Result<RunningVm> {
    start_with(store, loc, host, vm, boot_iso, mode, StartContext::default())
}

/// IP-adres van de host zoals de VM het ziet (voor WebDAV), als er een NAT-kaart is.
fn host_ip_for_guest(vm: &VmConfig, nets: &YorNetStore) -> Option<String> {
    vm.nics().into_iter().find_map(|n| match n {
        NetMode::Nat => Some("10.0.2.2".to_string()),
        NetMode::Yornet(id) => nets.get(id).ok().filter(|y| y.kind == YorNetKind::Nat).map(|y| y.gateway().to_string()),
        _ => None,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn start_with(
    store: &Store,
    loc: &QemuLocator,
    host: &HostInfo,
    vm: &VmConfig,
    boot_iso: bool,
    mode: DisplayMode,
    ctx: StartContext,
) -> Result<RunningVm> {
    let dir = store.vm_dir(&vm.id);
    // PCI-doorgifte: alleen Linux-host, en alleen als de apparaten echt klaar zijn
    // (anders zou QEMU met een vage VFIO-fout stoppen).
    if !vm.pci_devices.is_empty() {
        if host.os != crate::host::HostOs::Linux {
            return Err(Error::Invalid("PCI-doorgifte kan alleen op een Linux-host. Haal de PCI-apparaten weg in de instellingen.".into()));
        }
        crate::pci::check(&crate::pci::host_root(), &vm.pci_devices).map_err(Error::Invalid)?;
    }
    // Met uitwisselmap erbij is dat voor de rest van de start gewoon een extra
    // gedeelde map.
    let with_exchange;
    let vm = if vm.exchange {
        with_exchange = crate::exchange::with_exchange_share(vm, &dir)?;
        &with_exchange
    } else {
        vm
    };
    // Gewoon "Starten": is de schijf nog leeg en zit er een ISO in, dan start
    // de VM vanzelf van de ISO (installatie). Specialisten kunnen een
    // geïnstalleerde VM eenmalig van de ISO starten (boot_iso = true).
    let boot_iso = vm.iso.is_some() && (boot_iso || crate::disk::is_blank(&store.disk_path(&vm.id)));
    let mut opts = LaunchOptions::simple(qemu::free_port()?, Display::Headless);
    opts.boot_from_iso = boot_iso;
    opts.data_dir = loc.data_dir();
    opts.clipboard = vm.clipboard && qemu::supports_chardev(loc, vm.arch, "qemu-vdagent");
    opts.vnc_refresh_ms = qemu::vnc_refresh_ms(loc);

    // --- Apparaten die van de host en de QEMU-build afhangen ---
    use crate::devices;
    opts.usb_host = devices::supports_device(loc, vm.arch, "usb-host");
    let redir_backend = crate::usbredir::backend(loc, host, vm.arch);
    let redir = redir_backend.is_some();
    if redir {
        for d in &vm.usb_devices {
            opts.usb_redir_ports.insert(d.qemu_id(), qemu::free_port()?);
        }
    }
    // macOS: USB-sticks (opslag) als schijf; macOS houdt die anders zelf vast.
    let mut mac_disks = std::collections::HashMap::new();
    if host.os == crate::host::HostOs::MacOs {
        for d in &vm.usb_devices {
            if let Some(disk) = crate::macusb::disk_for(d) {
                crate::macusb::prepare(&disk)?;
                opts.usb_disks.insert(d.qemu_id(), crate::macusb::raw_path(&disk));
                mac_disks.insert(d.qemu_id(), disk);
            }
        }
    }
    opts.audio = if vm.sound { devices::audio_backend(loc, host, vm.arch) } else { None };
    opts.virtfs = !vm.shares.is_empty() && devices::supports_virtfs(loc, host, vm.arch);
    for sf in &vm.shares {
        if !sf.path.is_dir() {
            return Err(Error::Invalid(format!("gedeelde map '{}' bestaat niet (meer): {}", sf.name, sf.path.display())));
        }
    }

    // --- YorNet: switch en router starten (of hergebruiken) ---
    let net_store = YorNetStore::at(store.root());
    for n in vm.nics() {
        if let NetMode::Yornet(id) = n {
            let mgr = ctx.nets.ok_or_else(|| Error::Invalid("YorNet-netwerken werken alleen vanuit de app".into()))?;
            let net = net_store.get(id)?;
            opts.yornet_ports.insert(id.clone(), mgr.ensure(&net, loc, host)?);
        }
    }

    // --- Bridged: TAP-adapter/brug/dienst automatisch klaarzetten ---
    for (i, n) in vm.nics().into_iter().enumerate() {
        if let NetMode::Bridged(value) = n {
            crate::hostsetup::ensure_bridge(host, loc, &vm.id, i, value)?;
            if host.os == crate::host::HostOs::Linux && crate::hostsetup::is_wifi(value) {
                let mgr = ctx.nets.ok_or_else(|| Error::Invalid("bridged via wifi werkt alleen vanuit de app".into()))?;
                opts.yornet_ports.insert(format!("wifi:{value}"), mgr.ensure_wifi(value)?);
            }
        }
    }

    // --- Versleutelde schijf: wachtwoord in een tijdelijk bestand, gewist na de start ---
    let key = store.key_for(vm, ctx.password, loc)?;
    opts.secret_file = key.as_ref().map(|k| k.path().to_path_buf());

    // --- Gedeelde mappen: WebDAV-server vóór QEMU, zodat het YorVM-station in de
    //     guest meteen de juiste adressen kent ---
    let host_ip = host_ip_for_guest(vm, &net_store);
    let mut share_server = match (&host_ip, vm.shares.is_empty()) {
        (Some(_), false) => Some(crate::share::ShareServer::start(
            &vm.shares,
            crate::share::preferred_port(&vm.id),
            crate::share::token_for(&dir)?,
        )?),
        _ => None,
    };
    let share_urls: Vec<(String, String)> = match (&share_server, &host_ip) {
        (Some(srv), Some(ip)) => vm.shares.iter().map(|sf| (sf.name.clone(), srv.url(ip, &sf.name))).collect(),
        _ => Vec::new(),
    };

    // --- YorVM-station in de guest ---
    // Altijd, ook bij Linux-guests: daarop staan installeer-linux.sh (seamless,
    // schermindeling) en yorvm-check.sh, en bij WebDAV de gedeelde mappen (F57).
    // Windows-guest krijgt bovendien de virtio-win-cd.
    let needs_tools = vm.guest_station;
    if needs_tools {
        let td = dir.join("guest-tools");
        crate::guest::write_tools_dir(&td, &share_urls)?;
        opts.tools_dir = Some(td);
    }
    if vm.windows_guest {
        opts.extra_cd = crate::guest::virtio_win(store.root());
    }

    // --- Automatische installatie (alleen de eerste start vanaf de ISO) ---
    let mut unattended = false;
    if boot_iso && vm.unattended_pending {
        if let Some(p) = crate::unattend::prepared(&dir) {
            opts.unattend_dir = Some(p.media_dir);
            opts.direct_kernel = p.kernel;
            unattended = true;
        }
    } else if !vm.unattended_pending {
        // Installatie voorbij: bestanden met wachtwoordgegevens opruimen.
        crate::unattend::cleanup(&dir);
    }

    // --- Firmware ---
    // Secure Boot in OVMF vereist SMM, en WHPX ondersteunt geen SMM ("System
    // Management Mode not supported by this hypervisor"). Met Secure Boot zou
    // zo'n VM dus altijd op het trage TCG terugvallen. Daarom op WHPX de
    // gewone UEFI; voor de Windows 11-installatie springt dan het
    // antwoordbestand in (zie hieronder, vm.secure_boot && !secure).
    let smm_ok = smm_supported(host, vm.arch);
    let mut secure = false;
    if vm.uses_uefi() {
        let fw = if vm.secure_boot && smm_ok {
            loc.uefi(vm.arch, true).or_else(|| loc.uefi(vm.arch, false))
        } else {
            loc.uefi(vm.arch, false)
        }
        .or_else(|| vm.firmware.clone().map(|c| qemu::Firmware { vars_template: c.clone(), code: c, secure: false }))
        .ok_or_else(|| Error::Qemu("UEFI-firmware niet gevonden voor deze architectuur".into()))?;
        secure = fw.secure;
        // Elke VM krijgt een eigen kopie van de NVRAM (bootvolgorde, sleutels).
        let vars = dir.join(if secure { "efivars-secure.fd" } else { "efivars.fd" });
        if !vars.exists() {
            std::fs::copy(&fw.vars_template, &vars)?;
        }
        opts.firmware = Some((fw.code, vars));
        opts.secure_boot = secure;
    }

    // --- Antwoordbestand (alleen nodig bij Windows-installatie zonder TPM/SB) ---
    // Niet afhangen van hoe er gestart werd: met een lege schijf start de
    // firmware sowieso van de ISO (tweede opstartbron), en dan draait
    // Windows Setup net zo goed. Zit er een ISO in de VM, dan kan er dus
    // een installatie lopen. Setup leest dit bestand alleen tijdens de
    // installatie; daarna doet het niets.
    let install_media = boot_iso || vm.iso.is_some();
    let swtpm_bin = if vm.tpm { loc.tpm(vm.arch) } else { None };
    let tpm_mode = match (vm.tpm, swtpm_bin.is_some(), install_media) {
        (false, _, _) => TpmMode::None,
        (true, true, _) => TpmMode::Emulated,
        (true, false, true) => TpmMode::Bypass,
        (true, false, false) => TpmMode::Missing,
    };
    // Bij de start van een Windows-installatie die de gebruiker zelf doorloopt
    // (opstart van de ISO) gaat er altijd een antwoordbestand mee dat na de
    // eerste aanmelding de drivers installeert. Windows bewaart het zelf voor de
    // latere stappen, dus op volgende starten is het niet meer nodig. De
    // Windows 11-omweg zit er alleen in als de VM geen TPM of Secure Boot kan
    // bieden, en blijft zolang er een ISO in de VM zit (zoals voorheen).
    let needs_bypass = tpm_mode == TpmMode::Bypass || (vm.secure_boot && !secure);
    let first_install_boot = boot_iso && vm.windows_guest;
    if !unattended && ((install_media && needs_bypass) || first_install_boot) {
        let ud = dir.join("unattend-bypass");
        std::fs::create_dir_all(&ud)?;
        std::fs::write(ud.join("autounattend.xml"), crate::unattend::manual_windows_xml(needs_bypass))?;
        opts.unattend_dir = Some(ud);
    }

    // --- Accelerator: eerst native alleen; weigert QEMU die, dan TCG. ---
    // Zo weten we zeker welke versnelling echt actief is.
    let candidates = host.accelerators_for(vm.arch);
    let mut last_err = None;
    let mut fallback_reason: Option<String> = None;
    for (i, accel) in candidates.iter().enumerate() {
        let mut o = opts.clone();
        o.accel = Some(*accel);
        match attempt(store, loc, host, vm, o, mode, swtpm_bin.as_ref(), &dir) {
            Ok(mut run) => {
                run.info.accel_fallback = i > 0;
                run.info.accel_fallback_reason = fallback_reason.take();
                run.info.tpm = tpm_mode;
                run.info.secure_boot = secure;
                run.info.audio = opts.audio.clone();
                run.info.usb_host = opts.usb_host || redir;
                run.usb_disks = std::mem::take(&mut mac_disks);
                run.info.usb_mode = match redir_backend {
                    Some(crate::usbredir::Backend::UsbDk) => Some("redir".into()),
                    Some(crate::usbredir::Backend::UsbIp) => Some("usbip".into()),
                    None if opts.usb_host => Some("host".into()),
                    None => None,
                };
                // Windows: apparaten uitlenen aan de VM (UsbDk of usbipd-win).
                if let Some(b) = redir_backend {
                    for d in &vm.usb_devices {
                        if let Some(port) = opts.usb_redir_ports.get(&d.qemu_id())
                            && let Ok(r) = crate::usbredir::spawn(loc, d, *port, b) {
                                run.usb_redirs.insert(d.qemu_id(), r);
                            }
                    }
                }
                run.info.unattended = unattended;
                if unattended {
                    // Eenmalig: na deze start gewoon van de schijf.
                    let mut saved = store.get(&vm.id)?;
                    saved.unattended_pending = false;
                    store.save(&saved)?;
                }
                if !vm.shares.is_empty() {
                    let server = share_server.take();
                    run.info.shares = vm
                        .shares
                        .iter()
                        .map(|sf| ShareView {
                            name: sf.name.clone(),
                            read_only: sf.read_only,
                            webdav_url: server.as_ref().zip(host_ip.as_deref()).map(|(s, ip)| s.url(ip, &sf.name)),
                            mount_9p: opts.virtfs.then(|| {
                                format!("sudo mkdir -p /mnt/{n} && sudo mount -t 9p -o trans=virtio,version=9p2000.L {n} /mnt/{n}", n = sf.name)
                            }),
                        })
                        .collect();
                    run.share_server = server;
                }
                drop(key); // QEMU heeft het wachtwoord gelezen; bestand weg.
                return Ok(run);
            }
            // Fout wachtwoord e.d.: een andere accelerator helpt niet.
            Err(e @ Error::Invalid(_)) => {
                last_err = Some(e);
                break;
            }
            Err(e) => {
                // De volgende poging overschrijft qemu.log: dit log apart
                // bewaren en de reden onthouden, anders is ze onvindbaar.
                if i + 1 < candidates.len() {
                    let _ = std::fs::copy(dir.join("qemu.log"), dir.join(format!("qemu-{}.log", accel.qemu_name())));
                    if fallback_reason.is_none() {
                        fallback_reason = Some(format!("{}: {e}", accel.qemu_name()));
                    }
                }
                last_err = Some(e);
            }
        }
    }
    // Niet gestart: USB-sticks meteen teruggeven aan macOS.
    for disk in mac_disks.values() {
        crate::macusb::release(disk);
    }
    Err(last_err.unwrap_or_else(|| Error::Qemu("geen accelerator beschikbaar".into())))
}

#[allow(clippy::too_many_arguments)]
fn attempt(
    store: &Store,
    loc: &QemuLocator,
    host: &HostInfo,
    vm: &VmConfig,
    mut opts: LaunchOptions,
    mode: DisplayMode,
    swtpm: Option<&qemu::TpmBin>,
    dir: &std::path::Path,
) -> Result<RunningVm> {
    let mut swtpm_child = None;
    if let Some(bin) = swtpm {
        let (child, ep) = qemu::spawn_tpm(bin, &dir.join("tpm"))?;
        swtpm_child = Some(child);
        opts.tpm = Some(ep);
    }

    let password = qemu::random_password();
    opts.display = match mode {
        DisplayMode::InApp => {
            let first = qemu::free_vnc_display()?;
            let mut taken_vnc = vec![first];
            let ws_port = qemu::free_port()?;
            let mut taken_ws = vec![ws_port];
            let mut extra = Vec::new();
            for _ in 1..vm.effective_screens() {
                let d = qemu::free_vnc_display_except(&taken_vnc)?;
                taken_vnc.push(d);
                let mut p = qemu::free_port()?;
                while taken_ws.contains(&p) {
                    p = qemu::free_port()?;
                }
                taken_ws.push(p);
                extra.push(qemu::ExtraScreen { vnc_display: d, ws_port: p });
            }
            Display::InApp { vnc_display: first, ws_port, extra }
        }
        DisplayMode::Window => Display::Window(host.default_display().into()),
        DisplayMode::Headless => Display::Headless,
    };

    opts.events_port = Some(qemu::free_port()?);
    if matches!(opts.display, Display::InApp { .. }) {
        opts.seamless_port = Some(qemu::free_port()?);
    }
    // Terminal (SSH): bij Linux- en andere niet-Windows-guests met NAT meteen een
    // doorgang naar poort 22 klaarzetten (geen QMP nodig bij het klikken).
    let has_ssh_forward = vm.port_forwards.iter().any(|p| p.guest_port == 22 && p.protocol == crate::vm::Protocol::Tcp);
    if !vm.windows_guest && vm.network == crate::vm::NetMode::Nat && !has_ssh_forward {
        opts.ssh_port = Some(qemu::free_port()?);
    }
    let log = dir.join("qemu.log");
    let args = qemu::build_args(vm, &store.disk_path(&vm.id), host, &opts);
    let mut child = match qemu::spawn(loc, vm.arch, &args, &log) {
        Ok(c) => c,
        Err(e) => {
            kill(&mut swtpm_child);
            return Err(e);
        }
    };

    let start = Instant::now();
    let mut q = loop {
        if let Ok(Some(status)) = child.try_wait() {
            std::thread::sleep(Duration::from_millis(100)); // log laten wegschrijven
            kill(&mut swtpm_child);
            if std::fs::read_to_string(&log).unwrap_or_default().contains("Invalid password") {
                return Err(Error::Invalid("verkeerd wachtwoord".into()));
            }
            return Err(Error::Qemu(format!("QEMU stopte meteen ({status}): {}", qemu::log_tail(&log, 5).trim())));
        }
        match Qmp::connect(opts.qmp_port) {
            Ok(q) => break q,
            Err(_) if start.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                let _ = child.kill();
                kill(&mut swtpm_child);
                return Err(e);
            }
        }
    };

    // Windows-ISO's vragen "Press any key to boot from CD or DVD" en vallen na
    // een paar seconden zonder toets terug. YorVM drukt die toets zelf, alleen
    // kort na de start: Setup verschijnt pas veel later. Dit gebeurt over de
    // verbinding die al open is (elke extra QMP-verbinding kost op Windows een
    // lekkend socket in QEMU).
    let mut key_presses = 0u64;
    // Met -kernel heeft de cd al bootindex 2 (F37); nog eens 2 zetten weigert QEMU.
    if opts.boot_from_iso && opts.direct_kernel.is_none() {
        q.boot_iso_only_once()?;
        if vm.windows_guest && opts.direct_kernel.is_none() {
            key_presses = if opts.accel == Some(crate::host::Accelerator::Tcg) { 40 } else { 10 };
        }
    }

    let vnc = match opts.display {
        Display::InApp { ws_port, ref extra, .. } => {
            q.set_vnc_password(&password)?;
            for head in 1..=extra.len() {
                q.set_vnc_password_for(&qemu::vnc_id(head), &password)?;
            }
            let extra_ws_ports = extra.iter().map(|s| s.ws_port).collect();
            Some(VncInfo { ws_port, password, extra_ws_ports })
        }
        _ => None,
    };

    if key_presses > 0 {
        std::thread::spawn(move || {
            for _ in 0..key_presses {
                std::thread::sleep(Duration::from_secs(1));
                if q.send_key("ret").is_err() {
                    break; // VM al gestopt
                }
            }
        });
    }

    // Luister naar gebeurtenissen: vraagt de guest om een reboot, onthoud dat.
    let restart_requested = Arc::new(AtomicBool::new(false));
    if let Some(ev_port) = opts.events_port {
        // Eerst verbinden (hier, synchroon), zodat geen enkele reboot gemist wordt.
        let mut ev = Qmp::connect(ev_port)?;
        let flag = restart_requested.clone();
        std::thread::spawn(move || {
            while let Ok(msg) = ev.next_event() {
                if msg["event"] == "SHUTDOWN"
                    && msg["data"]["reason"].as_str().is_some_and(|r| r.contains("reset"))
                {
                    flag.store(true, Ordering::SeqCst);
                }
            }
        });
    }

    Ok(RunningVm {
        share_server: None,
        usb_redirs: Default::default(),
        usb_disks: Default::default(),
        mode,
        restart_requested,
        log,
        qemu: child,
        swtpm: swtpm_child,
        info: RuntimeInfo {
            qmp_port: opts.qmp_port,
            vnc,
            seamless_port: opts.seamless_port,
            ssh_port: opts.ssh_port,
            accelerator: opts.accel.map(|a| a.qemu_name().to_string()),
            accel_fallback: false,
            accel_fallback_reason: None,
            tpm: TpmMode::None,
            secure_boot: false,
            shares: Vec::new(),
            audio: None,
            usb_host: false,
            usb_mode: None,
            unattended: false,
        },
    })
}

fn kill(c: &mut Option<Child>) {
    if let Some(c) = c {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Uitleg voor de gebruiker als de native accelerator niet werkte.
pub fn accel_help(host: &HostInfo) -> &'static str {
    use crate::host::HostOs::*;
    match host.os {
        Windows => "Zet 'Windows Hypervisor Platform' aan via 'Windows-onderdelen in- of uitschakelen' en herstart. Controleer ook of virtualisatie (VT-x/AMD-V) aan staat in het BIOS. Op een ARM-pc (Snapdragon) is minstens Windows 11 24H2 met de updates van mei 2025 nodig.",
        MacOs => "Hypervisor.framework is niet beschikbaar. Draai je YorVM zelf in een VM, of ontbreekt het hypervisor-entitlement op de QEMU-binary?",
        Linux => "Geen toegang tot /dev/kvm. Zet virtualisatie aan in het BIOS en voeg je gebruiker toe aan de groep 'kvm'.",
        _ => "Hardwareversnelling is op dit systeem niet beschikbaar.",
    }
}

/// Map van een VM (voor TPM-staat en NVRAM), handig voor tests.
pub fn vm_files(store: &Store, id: &str) -> Vec<PathBuf> {
    std::fs::read_dir(store.vm_dir(id))
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod smm_tests {
    use super::smm_supported;
    use crate::host::{Accelerator, HostInfo, HostOs};
    use crate::vm::Arch;

    #[test]
    fn whpx_has_no_smm_but_tcg_and_kvm_do() {
        let win = HostInfo { os: HostOs::Windows, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Whpx) };
        assert!(!smm_supported(&win, Arch::X86_64));
        // ARM-guest op een x64-pc draait onder TCG: geen probleem.
        assert!(smm_supported(&win, Arch::Aarch64));
        let geen = HostInfo { native_accel: None, ..win.clone() };
        assert!(smm_supported(&geen, Arch::X86_64));
        let linux = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
        assert!(smm_supported(&linux, Arch::X86_64));
    }
}
