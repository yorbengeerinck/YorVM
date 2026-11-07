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
use crate::vm::VmConfig;
use crate::{Error, Result};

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
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub qmp_port: u16,
    pub vnc: Option<VncInfo>,
    /// Accelerator die QEMU echt gebruikt.
    pub accelerator: Option<String>,
    /// Native accelerator verwacht maar niet gekregen (b.v. WHPX staat uit).
    pub accel_fallback: bool,
    pub tpm: TpmMode,
    pub secure_boot: bool,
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
}

impl RunningVm {
    /// Moet deze (gestopte) VM opnieuw gestart worden omdat het een reboot was?
    pub fn wants_restart(&self) -> bool {
        self.restart_requested.load(Ordering::SeqCst)
    }

    /// Is QEMU nog actief? Ruimt swtpm op als QEMU gestopt is.
    pub fn alive(&mut self) -> bool {
        let alive = matches!(self.qemu.try_wait(), Ok(None));
        if !alive {
            if let Some(t) = &mut self.swtpm {
                let _ = t.kill();
                let _ = t.wait();
            }
        }
        alive
    }
}

pub fn start(
    store: &Store,
    loc: &QemuLocator,
    host: &HostInfo,
    vm: &VmConfig,
    boot_iso: bool,
    mode: DisplayMode,
) -> Result<RunningVm> {
    let dir = store.vm_dir(&vm.id);
    let boot_iso = boot_iso && vm.iso.is_some();
    let mut opts = LaunchOptions::simple(qemu::free_port()?, Display::Headless);
    opts.boot_from_iso = boot_iso;
    opts.data_dir = loc.data_dir();
    opts.clipboard = vm.clipboard && qemu::supports_chardev(loc, vm.arch, "qemu-vdagent");

    // --- Firmware ---
    let mut secure = false;
    if vm.uses_uefi() {
        let fw = if vm.secure_boot {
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
    let swtpm_bin = if vm.tpm { loc.swtpm() } else { None };
    let tpm_mode = match (vm.tpm, swtpm_bin.is_some(), boot_iso) {
        (false, _, _) => TpmMode::None,
        (true, true, _) => TpmMode::Emulated,
        (true, false, true) => TpmMode::Bypass,
        (true, false, false) => TpmMode::Missing,
    };
    if boot_iso && (tpm_mode == TpmMode::Bypass || (vm.secure_boot && !secure)) {
        let ud = dir.join("unattend");
        std::fs::create_dir_all(&ud)?;
        std::fs::write(ud.join("autounattend.xml"), qemu::WIN11_BYPASS_UNATTEND)?;
        opts.unattend_dir = Some(ud);
    }

    // --- Accelerator: eerst native alleen; weigert QEMU die, dan TCG. ---
    // Zo weten we zeker welke versnelling echt actief is.
    let candidates = host.accelerators_for(vm.arch);
    let mut last_err = None;
    for (i, accel) in candidates.iter().enumerate() {
        let mut o = opts.clone();
        o.accel = Some(*accel);
        match attempt(store, loc, host, vm, o, mode, swtpm_bin.as_deref(), &dir) {
            Ok(mut run) => {
                run.info.accel_fallback = i > 0;
                run.info.tpm = tpm_mode;
                run.info.secure_boot = secure;
                return Ok(run);
            }
            Err(e) => last_err = Some(e),
        }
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
    swtpm: Option<&std::path::Path>,
    dir: &std::path::Path,
) -> Result<RunningVm> {
    let mut swtpm_child = None;
    if let Some(bin) = swtpm {
        let (child, sock) = qemu::spawn_swtpm(bin, &dir.join("tpm"))?;
        swtpm_child = Some(child);
        opts.tpm_socket = Some(sock);
    }

    let password = qemu::random_password();
    opts.display = match mode {
        DisplayMode::InApp => Display::InApp { vnc_display: qemu::free_vnc_display()?, ws_port: qemu::free_port()? },
        DisplayMode::Window => Display::Window(host.default_display().into()),
        DisplayMode::Headless => Display::Headless,
    };

    opts.events_port = Some(qemu::free_port()?);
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

    if opts.boot_from_iso {
        q.boot_iso_only_once()?;
    }

    let vnc = match opts.display {
        Display::InApp { ws_port, .. } => {
            q.set_vnc_password(&password)?;
            Some(VncInfo { ws_port, password })
        }
        _ => None,
    };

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
        mode,
        restart_requested,
        log,
        qemu: child,
        swtpm: swtpm_child,
        info: RuntimeInfo {
            qmp_port: opts.qmp_port,
            vnc,
            accelerator: opts.accel.map(|a| a.qemu_name().to_string()),
            accel_fallback: false,
            tpm: TpmMode::None,
            secure_boot: false,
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
