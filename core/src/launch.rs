//! Start a VM completely: firmware, TPM, screen, QEMU, and then
//! check what really runs. Shared by the app and the CLI.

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

/// Extras when starting that are not in the VM config.
#[derive(Default, Clone, Copy)]
pub struct StartContext<'a> {
    /// Password of an encrypted VM (is not stored anywhere).
    pub password: Option<&'a str>,
    /// Management of the YorNet networks (switches and routers).
    pub nets: Option<&'a YorNetManager>,
}

/// A shared folder as the VM sees it.
#[derive(Debug, Clone, Serialize)]
pub struct ShareView {
    pub name: String,
    pub read_only: bool,
    /// WebDAV address in the VM (Windows, Linux, macOS), if the VM reaches the host via NAT.
    pub webdav_url: Option<String>,
    /// Mount command for Linux guests via virtio-9p (if the host supports it).
    pub mount_9p: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    InApp,
    Window,
    Headless,
}

/// How the TPM requirement was filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TpmMode {
    /// No TPM requested.
    None,
    /// Echte virtuele TPM 2.0 via swtpm.
    Emulated,
    /// swtpm is missing: Windows setup skips the checks via autounattend.xml.
    Bypass,
    /// swtpm is missing and it does not start from an ISO: no TPM.
    Missing,
}

#[derive(Debug, Clone, Serialize)]
pub struct VncInfo {
    pub ws_port: u16,
    pub password: String,
    /// Websocket ports of screen 2 and up (same password).
    #[serde(default)]
    pub extra_ws_ports: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub qmp_port: u16,
    pub vnc: Option<VncInfo>,
    /// Socket of the seamless channel (only with the image in the app).
    #[serde(default)]
    pub seamless_port: Option<u16>,
    /// Port on 127.0.0.1 to SSH (port 22) in the VM, for "Terminal (SSH)".
    #[serde(default)]
    pub ssh_port: Option<u16>,
    /// Accelerator that QEMU really uses.
    pub accelerator: Option<String>,
    /// Native accelerator expected but not obtained (e.g. WHPX is off).
    pub accel_fallback: bool,
    /// Why the native accelerator refused (last lines of its log,
    /// which is kept as qemu-<accel>.log in the VM folder).
    #[serde(default)]
    pub accel_fallback_reason: Option<String>,
    pub tpm: TpmMode,
    pub secure_boot: bool,
    #[serde(default)]
    pub shares: Vec<ShareView>,
    /// Audio backend used (e.g. "pa"), or no sound.
    pub audio: Option<String>,
    /// USB passthrough works with this QEMU.
    pub usb_host: bool,
    /// How USB is passed on: "host" (libusb) or "redir" (Windows: UsbDk).
    pub usb_mode: Option<String>,
    /// This start is an automatic installation.
    pub unattended: bool,
}

pub struct RunningVm {
    pub qemu: Child,
    pub swtpm: Option<Child>,
    pub info: RuntimeInfo,
    /// How the screen is shown (needed to start again after a reboot).
    pub mode: DisplayMode,
    /// Set when the guest (or the Restart button) asked for a reboot. QEMU
    /// then shuts down; the app then starts the VM as a new process.
    pub restart_requested: Arc<AtomicBool>,
    /// Log file of QEMU.
    pub log: PathBuf,
    /// WebDAV server for shared folders (stops together with the VM).
    pub share_server: Option<crate::share::ShareServer>,
    /// Windows: loans per USB device (QEMU id -> usbredirect or USB/IP bridge).
    pub usb_redirs: std::collections::HashMap<String, crate::usbredir::Redirector>,
    /// macOS: USB sticks attached to the VM as a disk (QEMU id -> "diskN").
    pub usb_disks: std::collections::HashMap<String, String>,
}

impl RunningVm {
    /// Give USB devices back to the host (Windows: stop usbredirect,
    /// macOS: attach the sticks again).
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
    /// Must this (stopped) VM be started again because it was a reboot?
    pub fn wants_restart(&self) -> bool {
        self.restart_requested.load(Ordering::SeqCst)
    }

    /// Is QEMU still active? Cleans up swtpm when QEMU has stopped.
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

/// Can the first accelerator for this guest do SMM (needed for Secure Boot)?
/// WHPX cannot (QEMU then refuses to start).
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

/// IP address of the host as the VM sees it (for WebDAV), if there is a NAT card.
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
    // PCI passthrough: only Linux host, and only if the devices are really ready
    // (otherwise QEMU would stop with a vague VFIO error).
    if !vm.pci_devices.is_empty() {
        if host.os != crate::host::HostOs::Linux {
            return Err(Error::Invalid("PCI passthrough is only possible on a Linux host. Remove the PCI devices in the settings.".into()));
        }
        crate::pci::check(&crate::pci::host_root(), &vm.pci_devices).map_err(Error::Invalid)?;
    }
    // With the exchange folder that is simply an extra
    // shared folder.
    let with_exchange;
    let vm = if vm.exchange {
        with_exchange = crate::exchange::with_exchange_share(vm, &dir)?;
        &with_exchange
    } else {
        vm
    };
    // Plain "Start": if the disk is still empty and there is an ISO, it starts
    // the VM by itself from the ISO (installation). Specialists can
    // start an installed VM once from the ISO (boot_iso = true).
    let boot_iso = vm.iso.is_some() && (boot_iso || crate::disk::is_blank(&store.disk_path(&vm.id)));
    let mut opts = LaunchOptions::simple(qemu::free_port()?, Display::Headless);
    opts.boot_from_iso = boot_iso;
    opts.data_dir = loc.data_dir();
    opts.clipboard = vm.clipboard && qemu::supports_chardev(loc, vm.arch, "qemu-vdagent");
    opts.vnc_refresh_ms = qemu::vnc_refresh_ms(loc);

    // --- Devices that depend on the host and the QEMU build ---
    use crate::devices;
    opts.usb_host = devices::supports_device(loc, vm.arch, "usb-host");
    let redir_backend = crate::usbredir::backend(loc, host, vm.arch);
    let redir = redir_backend.is_some();
    if redir {
        for d in &vm.usb_devices {
            opts.usb_redir_ports.insert(d.qemu_id(), qemu::free_port()?);
        }
    }
    // macOS: USB sticks (storage) as disk; macOS otherwise keeps them to itself.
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
            return Err(Error::Invalid(format!("shared folder '{}' does not exist (any more): {}", sf.name, sf.path.display())));
        }
    }

    // --- YorNet: start (or reuse) switch and router ---
    let net_store = YorNetStore::at(store.root());
    for n in vm.nics() {
        if let NetMode::Yornet(id) = n {
            let mgr = ctx.nets.ok_or_else(|| Error::Invalid("YorNet networks only work from the app".into()))?;
            let net = net_store.get(id)?;
            opts.yornet_ports.insert(id.clone(), mgr.ensure(&net, loc, host)?);
        }
    }

    // --- Bridged: set up the TAP adapter/bridge/service automatically ---
    for (i, n) in vm.nics().into_iter().enumerate() {
        if let NetMode::Bridged(value) = n {
            crate::hostsetup::ensure_bridge(host, loc, &vm.id, i, value)?;
            if host.os == crate::host::HostOs::Linux && crate::hostsetup::is_wifi(value) {
                let mgr = ctx.nets.ok_or_else(|| Error::Invalid("bridged over wifi only works from the app".into()))?;
                opts.yornet_ports.insert(format!("wifi:{value}"), mgr.ensure_wifi(value)?);
            }
        }
    }

    // --- Encrypted disk: password in a temporary file, deleted after the start ---
    let key = store.key_for(vm, ctx.password, loc)?;
    opts.secret_file = key.as_ref().map(|k| k.path().to_path_buf());

    // --- Shared folders: WebDAV server before QEMU, so that the YorVM station in the
    //     guest knows the right addresses straight away ---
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

    // --- YorVM station in the guest ---
    // Always, also with Linux guests: it holds install-linux.sh (seamless,
    // screen layout) and yorvm-check.sh, and with WebDAV the shared folders (F57).
    // A Windows guest also gets the virtio-win CD.
    let needs_tools = vm.guest_station;
    if needs_tools {
        let td = dir.join("guest-tools");
        crate::guest::write_tools_dir(&td, &share_urls)?;
        opts.tools_dir = Some(td);
    }
    if vm.windows_guest {
        opts.extra_cd = crate::guest::virtio_win(store.root());
    }

    // --- Automatic installation (only the first start from the ISO) ---
    let mut unattended = false;
    if boot_iso && vm.unattended_pending {
        if let Some(p) = crate::unattend::prepared(&dir) {
            opts.unattend_dir = Some(p.media_dir);
            opts.direct_kernel = p.kernel;
            unattended = true;
        }
    } else if !vm.unattended_pending {
        // Installation over: clean up files with password data.
        crate::unattend::cleanup(&dir);
    }

    // --- Firmware ---
    // Secure Boot in OVMF requires SMM, and WHPX does not support SMM ("System
    // Management Mode not supported by this hypervisor"). Met Secure Boot zou
    // such a VM therefore always falls back to the slow TCG. That is why on WHPX the
    // normal UEFI; for the Windows 11 installation then the
    // answer file in (see below, vm.secure_boot && !secure).
    let smm_ok = smm_supported(host, vm.arch);
    let mut secure = false;
    if vm.uses_uefi() {
        let fw = if vm.secure_boot && smm_ok {
            loc.uefi(vm.arch, true).or_else(|| loc.uefi(vm.arch, false))
        } else {
            loc.uefi(vm.arch, false)
        }
        .or_else(|| vm.firmware.clone().map(|c| qemu::Firmware { vars_template: c.clone(), code: c, secure: false }))
        .ok_or_else(|| Error::Qemu("UEFI firmware not found for this architecture".into()))?;
        secure = fw.secure;
        // Each VM gets its own copy of the NVRAM (boot order, keys).
        let vars = dir.join(if secure { "efivars-secure.fd" } else { "efivars.fd" });
        if !vars.exists() {
            std::fs::copy(&fw.vars_template, &vars)?;
        }
        opts.firmware = Some((fw.code, vars));
        opts.secure_boot = secure;
    }

    // --- Answer file (only needed with a Windows installation without TPM/SB) ---
    // Do not depend on how it was started: with an empty disk the
    // firmware starts from the ISO anyway (second boot source), and then
    // Windows Setup runs just as well. If there is an ISO in the VM, an
    // installation can run. Setup only reads this file during the
    // installation; afterwards it does nothing.
    let install_media = boot_iso || vm.iso.is_some();
    let swtpm_bin = if vm.tpm { loc.tpm(vm.arch) } else { None };
    let tpm_mode = match (vm.tpm, swtpm_bin.is_some(), install_media) {
        (false, _, _) => TpmMode::None,
        (true, true, _) => TpmMode::Emulated,
        (true, false, true) => TpmMode::Bypass,
        (true, false, false) => TpmMode::Missing,
    };
    // At the start of a Windows installation that the user goes through
    // (booting from the ISO) an answer file always goes along that, after the
    // first sign-in, installs the drivers. Windows keeps it itself for the
    // later steps, so on later starts it is no longer needed. The
    // Windows 11 workaround is only in it if the VM cannot offer a TPM or Secure Boot,
    // and stays as long as there is an ISO in the VM (as before).
    let needs_bypass = tpm_mode == TpmMode::Bypass || (vm.secure_boot && !secure);
    let first_install_boot = boot_iso && vm.windows_guest;
    if !unattended && ((install_media && needs_bypass) || first_install_boot) {
        let ud = dir.join("unattend-bypass");
        std::fs::create_dir_all(&ud)?;
        std::fs::write(ud.join("autounattend.xml"), crate::unattend::manual_windows_xml(needs_bypass))?;
        opts.unattend_dir = Some(ud);
    }

    // --- Accelerator: native only first; if QEMU refuses that, then TCG. ---
    // That way we know for sure which acceleration is really active.
    let candidates = host.accelerators_for(vm.arch);
    let mut last_err = None;
    let mut fallback_reason: Option<String> = None;
    for (i, accel) in candidates.iter().enumerate() {
        let mut o = opts.clone();
        o.accel = Some(*accel);
        let run_once = || attempt(store, loc, host, vm, o.clone(), mode, swtpm_bin.as_ref(), &dir);
        let mut result = run_once();
        // A free port can be taken again before QEMU binds it: one retry picks new ports.
        // The first message is the SSH forward, the second one VNC or its websocket.
        let port_taken = ["Could not set up host forwarding rule", "Failed to find an available port"];
        if matches!(&result, Err(Error::Qemu(m)) if port_taken.iter().any(|e| m.contains(e))) {
            result = run_once();
        }
        match result {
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
                // Windows: lend devices to the VM (UsbDk or usbipd-win).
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
                    // Once: after this start simply from the disk.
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
                drop(key); // QEMU has read the password; file gone.
                return Ok(run);
            }
            // Wrong password etc.: another accelerator does not help.
            Err(e @ Error::Invalid(_)) => {
                last_err = Some(e);
                break;
            }
            Err(e) => {
                // The next attempt overwrites qemu.log: keep this log apart
                // and remember the reason, otherwise it cannot be found.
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
    // Not started: give the USB sticks back to macOS straight away.
    for disk in mac_disks.values() {
        crate::macusb::release(disk);
    }
    Err(last_err.unwrap_or_else(|| Error::Qemu("no accelerator available".into())))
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
    // Terminal (SSH): with Linux and other non-Windows guests with NAT, set up straight away a
    // passage to port 22 (no QMP needed when clicking).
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
                return Err(Error::Invalid("wrong password".into()));
            }
            return Err(Error::Qemu(format!("QEMU stopped at once ({status}): {}", qemu::log_tail(&log, 5).trim())));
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
    // a few seconds without a key. YorVM presses that key itself, only
    // shortly after the start: Setup only appears much later. This happens over the
    // connection that is already open (every extra QMP connection costs on Windows a
    // lekkend socket in QEMU).
    let mut key_presses = 0u64;
    // With -kernel the CD already has bootindex 2 (F37); setting 2 again is refused by QEMU.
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
                    break; // VM already stopped
                }
            }
        });
    }

    // Listen to events: if the guest asks for a reboot, remember that.
    let restart_requested = Arc::new(AtomicBool::new(false));
    if let Some(ev_port) = opts.events_port {
        // Connect first (here, synchronously), so no reboot is missed.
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

/// Explanation for the user if the native accelerator did not work.
pub fn accel_help(host: &HostInfo) -> &'static str {
    use crate::host::HostOs::*;
    match host.os {
        Windows => "Turn on 'Windows Hypervisor Platform' via 'Turn Windows features on or off' and restart. Also check that virtualisation (VT-x/AMD-V) is on in the BIOS. On an ARM PC (Snapdragon) at least Windows 11 24H2 with the May 2025 updates is needed.",
        MacOs => "Hypervisor.framework is not available. Are you running YorVM inside a VM yourself, or is the hypervisor entitlement missing on the QEMU binary?",
        Linux => "No access to /dev/kvm. Turn on virtualisation in the BIOS and add your user to the group 'kvm'.",
        _ => "Hardware acceleration is not available on this system.",
    }
}

/// Folder of a VM (for TPM state and NVRAM), handy for tests.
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
        // ARM guest on an x64 PC runs under TCG: no problem.
        assert!(smm_supported(&win, Arch::Aarch64));
        let none = HostInfo { native_accel: None, ..win.clone() };
        assert!(smm_supported(&none, Arch::X86_64));
        let linux = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
        assert!(smm_supported(&linux, Arch::X86_64));
    }
}
