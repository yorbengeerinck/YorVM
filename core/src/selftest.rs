//! Self-test: automatically checks on this computer what YorVM needs,
//! with real (short) trials instead of only "is it installed".
//!
//! Meant for testers and support: one button in the app (or
//! `yorvm-cli selftest`), and the result is a text file on the
//! desktop, ready to send on.
//!
//! Proeven:
//! - QEMU present, version and accelerators in the build
//! - really start a VM (YorVM's own start code) with UEFI and TPM: which
//!   accelerator really works, and does the software TPM start along
//! - YorNet (switch + router)
//! - shared folders (WebDAV server, real HTTP request)
//! - encrypted disk (LUKS: correct and wrong password)
//! - geluid, 9p-mappen, USB-weg
//! - the checks of "Set up computer"

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::host::{HostInfo, HostOs};
use crate::qemu::QemuLocator;
use crate::vm::Arch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Skip,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Warn => "LET OP",
            Status::Fail => "FAIL",
            Status::Skip => "SKIPPED",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub key: String,
    pub title: String,
    pub status: Status,
    pub detail: String,
    pub ms: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub items: Vec<Item>,
}

impl Report {
    pub fn failures(&self) -> usize {
        self.items.iter().filter(|i| i.status == Status::Fail).count()
    }

    /// Leesbaar rapport (platte tekst).
    pub fn text(&self) -> String {
        let mut s = String::new();
        s.push_str("YorVM-zelftest\n==============\n\n");
        s.push_str(&format!("YorVM: {}\nSysteem: {} ({})\n\n", self.app_version, self.os, self.arch));
        for i in &self.items {
            s.push_str(&format!("[{}] {} ({} ms)\n", i.status.label(), i.title, i.ms));
            for line in i.detail.lines() {
                s.push_str(&format!("    {line}\n"));
            }
        }
        let n = |st: Status| self.items.iter().filter(|i| i.status == st).count();
        s.push_str(&format!(
            "\nSummary: {} OK, {} warnings, {} failed, {} skipped\n",
            n(Status::Ok),
            n(Status::Warn),
            n(Status::Fail),
            n(Status::Skip)
        ));
        s
    }
}

fn item(key: &str, title: &str, t0: Instant, r: (Status, String)) -> Item {
    Item { key: key.into(), title: title.into(), status: r.0, detail: r.1, ms: t0.elapsed().as_millis() }
}

fn first_line(out: &std::process::Output) -> String {
    let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    all.lines().next().unwrap_or_default().trim().to_string()
}

/// Run all trials. `progress` gets the title of each trial before it starts.
pub fn run(loc: &QemuLocator, host: &HostInfo, app_version: &str, progress: &dyn Fn(&str)) -> Report {
    let arch = host.arch.unwrap_or(Arch::X86_64);
    let mut items = Vec::new();
    let tmp = std::env::temp_dir().join(format!("yorvm-zelftest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&tmp);

    // 1. QEMU
    progress("QEMU");
    let t0 = Instant::now();
    let qemu_ok = loc.system(arch).is_ok() && loc.img().is_ok();
    items.push(item("qemu", "QEMU", t0, match (loc.system(arch), loc.img()) {
        (Ok(sys), Ok(_)) => {
            let v = crate::qemu::background_cmd(&sys).arg("--version").output().map(|o| first_line(&o)).unwrap_or_default();
            let where_ = if loc.bundled.is_some() { "bundled" } else { "from the system" };
            (Status::Ok, format!("{v} ({where_})\n{}", sys.display()))
        }
        _ => (Status::Fail, "QEMU not found: VMs cannot start.".into()),
    }));

    // 2. Versnellers in deze build
    progress("Versnellers");
    let t0 = Instant::now();
    let native = host.native_accel;
    let accels = crate::devices::qemu_help(loc, arch, &["-accel", "help"]);
    let names: Vec<&str> = accels.lines().skip(1).map(str::trim).filter(|l| !l.is_empty()).collect();
    items.push(item("accel-build", "Accelerators in this QEMU build", t0, match native {
        _ if !qemu_ok => (Status::Skip, "no QEMU".into()),
        Some(a) if names.contains(&a.qemu_name()) => (Status::Ok, format!("{} (gevraagd: {})", names.join(", "), a.qemu_name())),
        Some(a) => (Status::Warn, format!("{} ; {} missing: VMs then run through emulation", names.join(", "), a.qemu_name())),
        None => (Status::Warn, format!("{} ; no hardware acceleration for this system", names.join(", "))),
    }));

    // 3. Real VM start with UEFI + TPM (YorVM's own start code)
    progress("Starting VM (acceleration, firmware, TPM)");
    let t0 = Instant::now();
    let (boot, tpm) = if qemu_ok { boot_test(loc, host, arch, &tmp) } else {
        ((Status::Skip, "no QEMU".into()), (Status::Skip, "no QEMU".into()))
    };
    items.push(item("boot", "Start a virtual machine", t0, boot));
    items.push(item("tpm", "Virtuele TPM 2.0 (Windows 11)", t0, tpm));

    // 4. YorNet
    progress("YorNet");
    let t0 = Instant::now();
    items.push(item("yornet", "YorNet (own networks)", t0, if qemu_ok { yornet_test(loc, host, &tmp) } else { (Status::Skip, "no QEMU".into()) }));

    // 4b. Golf 3 en 4: meerdere schermen, seamless-kanaal, SSH-doorgang
    progress("Schermen, seamless en SSH");
    let t0 = Instant::now();
    if qemu_ok {
        let (screens, seamless, ssh) = phase34_test(loc, host, arch, &tmp);
        items.push(item("screens", "Multiple screens (Linux VM)", t0, screens));
        items.push(item("seamless", "Seamless channel to the VM", t0, seamless));
        items.push(item("ssh-port", "Terminal (SSH): passage to the VM", t0, ssh));
    } else {
        for (k, t) in [("screens", "Multiple screens (Linux VM)"), ("seamless", "Seamless channel to the VM"), ("ssh-port", "Terminal (SSH): passage to the VM")] {
            items.push(item(k, t, t0, (Status::Skip, "no QEMU".into())));
        }
    }
    let t0 = Instant::now();
    items.push(item("ssh-client", "Terminal (SSH): ssh on this computer", t0, ssh_client_status()));

    // 5. Gedeelde mappen
    progress("Gedeelde mappen");
    let t0 = Instant::now();
    items.push(item("shares", "Gedeelde mappen (WebDAV)", t0, share_test(&tmp)));

    // 6. Versleuteling
    progress("Encrypted disk");
    let t0 = Instant::now();
    items.push(item("crypt", "Encrypted VMs (LUKS)", t0, if qemu_ok { crypt_test(loc, &tmp) } else { (Status::Skip, "no QEMU".into()) }));

    // 7. Apparaten in de build
    progress("Geluid, USB, mappen");
    let t0 = Instant::now();
    items.push(item("sound", "Geluid", t0, match crate::devices::audio_backend(loc, host, arch) {
        Some(b) => (Status::Ok, format!("backend {b}")),
        None if qemu_ok => (Status::Warn, "no sound backend in this QEMU build".into()),
        None => (Status::Skip, "no QEMU".into()),
    }));
    let t0 = Instant::now();
    items.push(item("usb", "USB-doorgifte", t0, usb_status(loc, host, arch)));
    let t0 = Instant::now();
    items.push(item("virtfs", "Fast shared folders for Linux (9p)", t0, if crate::devices::supports_virtfs(loc, host, arch) {
        (Status::Ok, "beschikbaar".into())
    } else {
        (Status::Ok, "not in this build: Linux VMs then use WebDAV (also works)".into())
    }));
    let t0 = Instant::now();
    let b = crate::devices::bridges(host);
    items.push(item("bridges", "Bridged netwerk: netwerkkaarten", t0, if b.options.is_empty() {
        (Status::Warn, format!("no suitable network card found. {}", b.help))
    } else {
        (Status::Ok, b.options.iter().map(|o| format!("{} ({})", o.label, if o.ready { "ready" } else { "will be set up on first use" })).collect::<Vec<_>>().join("\n"))
    }));

    // 8. Checks of "Set up computer"
    progress("Computer klaarzetten");
    for c in crate::hostsetup::checks(host, loc) {
        let t0 = Instant::now();
        let st = if c.ok { Status::Ok } else { Status::Warn };
        let extra = if !c.ok && c.auto { " (YorVM can arrange this itself: Settings > Set up computer)" } else { "" };
        items.push(item(&format!("setup-{}", c.key), &format!("Klaarzetten: {}", c.title), t0, (st, format!("{}{extra}", c.detail))));
    }

    let _ = std::fs::remove_dir_all(&tmp);
    Report {
        app_version: app_version.to_string(),
        os: format!("{:?} {}", host.os, os_version()),
        arch: format!("{arch:?}"),
        items,
    }
}

/// Report as a text file on the desktop (otherwise in the home folder).
pub fn save_to_desktop(report: &Report) -> crate::Result<std::path::PathBuf> {
    let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = dir.join(format!("YorVM-zelftest-{}.txt", stamp(secs)));
    std::fs::write(&path, report.text())?;
    Ok(path)
}

/// `2026-11-07_1612` (UTC) from Unix seconds, without a date library.
pub fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let (h, m) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
    // Civil date from days since 1970 (algorithm of Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02}_{h:02}{m:02}")
}

fn os_version() -> String {
    let out = if cfg!(windows) {
        crate::qemu::background_cmd("cmd").args(["/c", "ver"]).output()
    } else if cfg!(target_os = "macos") {
        crate::qemu::background_cmd("sw_vers").arg("-productVersion").output()
    } else {
        crate::qemu::background_cmd("uname").arg("-sr").output()
    };
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// Start a small VM without an operating system (UEFI stays in its menu)
/// via exactly the same code as the app.
fn boot_test(loc: &QemuLocator, host: &HostInfo, arch: Arch, tmp: &std::path::Path) -> ((Status, String), (Status, String)) {
    use crate::launch::{self, DisplayMode, TpmMode};
    let Ok(store) = crate::store::Store::at(tmp.join("vms")) else {
        return ((Status::Fail, "temporary folder cannot be created".into()), (Status::Skip, String::new()));
    };
    let key = if arch == Arch::Aarch64 { "linux-arm" } else { "linux-x86" };
    let Some(t) = crate::templates::find(key) else {
        return ((Status::Fail, format!("template {key} is missing")), (Status::Skip, String::new()));
    };
    let mut vm = t.instantiate("Zelftest");
    vm.memory_mb = 512;
    vm.cpus = 1;
    vm.disk_gb = 1;
    vm.uefi = true;
    vm.tpm = true;
    vm.sound = false;
    vm.network = crate::vm::NetMode::None;
    let vm = match store.create(vm, loc) {
        Ok(v) => v,
        Err(e) => return ((Status::Fail, format!("creating the VM failed: {e}")), (Status::Skip, String::new())),
    };
    let mut r = match launch::start(&store, loc, host, &vm, false, DisplayMode::Headless) {
        Ok(r) => r,
        Err(e) => return ((Status::Fail, format!("starting failed: {e}")), (Status::Skip, String::new())),
    };
    // Let it run for a moment: if an accelerator or the TPM drops out, we notice it.
    std::thread::sleep(Duration::from_secs(6));
    let alive = r.alive();
    let status = crate::qmp::Qmp::connect(r.info.qmp_port)
        .ok()
        .and_then(|mut q| q.execute("query-status", None).ok())
        .and_then(|v| v["status"].as_str().map(str::to_string))
        .unwrap_or_else(|| "onbekend".into());
    let accel = r.info.accelerator.clone().unwrap_or_else(|| "?".into());
    let native = host.native_accel.map(|a| a.qemu_name().to_string());
    let boot = if !alive || status != "running" {
        (Status::Fail, format!("VM stopped (status {status}).\n{}", crate::qemu::log_tail(&r.log, 8)))
    } else if Some(&accel) == native.as_ref() {
        (Status::Ok, format!("running with {accel} (hardware acceleration)"))
    } else if native.is_some() {
        (Status::Warn, match &r.info.accel_fallback_reason {
            Some(why) => format!("running, but with {accel} instead of {}: slower.\nReason: {why}", native.unwrap_or_default()),
            None => format!("running, but with {accel} instead of {}: slower. {}", native.unwrap_or_default(), launch::accel_help(host)),
        })
    } else {
        (Status::Ok, format!("running with {accel}"))
    };
    let tpm_dir = store.vm_dir(&vm.id).join("tpm");
    let state_files = std::fs::read_dir(&tpm_dir)
        .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().contains("permall")).count())
        .unwrap_or(0);
    let tpm = match r.info.tpm {
        TpmMode::Emulated if state_files > 0 => (Status::Ok, "software TPM runs along and keeps its state".into()),
        TpmMode::Emulated if alive => (Status::Warn, "TPM started, but no state kept yet".into()),
        TpmMode::Emulated => (Status::Fail, "TPM started, but the VM stopped".into()),
        _ => (Status::Warn, "no software TPM available: Windows 11 installs via a workaround (without TPM)".into()),
    };
    if let Ok(mut q) = crate::qmp::Qmp::connect(r.info.qmp_port) {
        let _ = q.quit();
    }
    let _ = r.qemu.wait();
    r.alive();
    (boot, tpm)
}

fn listening(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_ok()
}

/// Start a small Linux VM with an image in the app and two screens, like the
/// app does: does screen 2 have its own websocket, is the seamless channel
/// in the VM and does the SSH passage listen?
fn phase34_test(loc: &QemuLocator, host: &HostInfo, arch: Arch, tmp: &std::path::Path) -> ((Status, String), (Status, String), (Status, String)) {
    use crate::launch::{self, DisplayMode};
    let fail = |m: String| ((Status::Fail, m.clone()), (Status::Skip, String::new()), (Status::Skip, String::new()));
    let Ok(store) = crate::store::Store::at(tmp.join("vms34")) else { return fail("temporary folder cannot be created".into()) };
    let key = if arch == Arch::Aarch64 { "linux-arm" } else { "linux-x86" };
    let Some(t) = crate::templates::find(key) else { return fail(format!("template {key} is missing")) };
    let mut vm = t.instantiate("Zelftest-schermen");
    vm.memory_mb = 256;
    vm.cpus = 1;
    vm.disk_gb = 1;
    vm.sound = false;
    vm.screens = 2;
    let vm = match store.create(vm, loc) {
        Ok(v) => v,
        Err(e) => return fail(format!("creating the VM failed: {e}")),
    };
    let mut r = match launch::start(&store, loc, host, &vm, false, DisplayMode::InApp) {
        Ok(r) => r,
        Err(e) => return fail(format!("starting failed: {e}")),
    };
    std::thread::sleep(Duration::from_secs(2));
    let mut q = crate::qmp::Qmp::connect(r.info.qmp_port).ok();
    let screens = match r.info.vnc.as_ref() {
        Some(v) if v.extra_ws_ports.len() == 1 && listening(v.ws_port) && listening(v.extra_ws_ports[0]) => {
            (Status::Ok, format!("screen 1 and 2 each have their own connection (ports {} and {})", v.ws_port, v.extra_ws_ports[0]))
        }
        Some(v) => (Status::Fail, format!("verwacht 1 extra scherm, kreeg {:?}\n{}", v.extra_ws_ports, crate::qemu::log_tail(&r.log, 6))),
        None => (Status::Fail, "no image in the app".into()),
    };
    let tree = q.as_mut().and_then(|q| q.hmp("info qtree").ok()).unwrap_or_default();
    let seamless = match r.info.seamless_port {
        Some(p) if tree.contains("org.yorvm.seamless.0") && listening(p) => (Status::Ok, "virtio port is in the VM; YorVM can read the windows as soon as the agent runs in the VM".into()),
        Some(_) => (Status::Fail, "seamless port is missing in the VM".into()),
        None => (Status::Fail, "no seamless channel with the image in the app".into()),
    };
    let ssh = match r.info.ssh_port {
        Some(p) if listening(p) => (Status::Ok, format!("ready when starting on 127.0.0.1:{p}")),
        Some(p) => (Status::Fail, format!("port {p} is not listening")),
        None => (Status::Fail, "no SSH passage for a Linux VM on NAT".into()),
    };
    if let Some(mut q) = q {
        let _ = q.quit();
    }
    let _ = r.qemu.wait();
    r.alive();
    (screens, seamless, ssh)
}

/// The Terminal (SSH) button needs an ssh program on this computer.
fn ssh_client_status() -> (Status, String) {
    match crate::qemu::background_cmd("ssh").arg("-V").output() {
        Ok(o) => (Status::Ok, first_line(&o)),
        Err(_) if cfg!(windows) => (Status::Warn, "ssh not found. Turn on \"OpenSSH client\" in Windows settings, System, Optional features.".into()),
        Err(_) => (Status::Warn, "ssh not found: install the OpenSSH client".into()),
    }
}

fn yornet_test(loc: &QemuLocator, host: &HostInfo, tmp: &std::path::Path) -> (Status, String) {
    let store = crate::yornet::YorNetStore::at(&tmp.join("nets"));
    let Ok(net) = store.get("yornet8") else { return (Status::Fail, "default network is missing".into()) };
    let mgr = crate::yornet::YorNetManager::default();
    let res = match mgr.ensure(&net, loc, host) {
        Ok(port) => {
            std::thread::sleep(Duration::from_millis(800));
            let st = mgr.status(&net.id);
            if st.running && st.router {
                (Status::Ok, format!("switch on port {port}, router (DHCP/NAT/DNS) running"))
            } else {
                (Status::Fail, format!("switch {} / router {}", st.running, st.router))
            }
        }
        Err(e) => (Status::Fail, format!("{e}")),
    };
    mgr.stop_all();
    res
}

fn share_test(tmp: &std::path::Path) -> (Status, String) {
    let dir = tmp.join("deel");
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("hallo.txt"), "YorVM")).is_err() {
        return (Status::Fail, "test folder cannot be created".into());
    }
    let token = crate::share::new_token();
    let shares = [crate::vm::SharedFolder { name: "test".into(), path: dir, read_only: true }];
    let srv = match crate::share::ShareServer::start(&shares, 0, token) {
        Ok(s) => s,
        Err(e) => return (Status::Fail, format!("server does not start: {e}")),
    };
    let url = format!("{}/hallo.txt", srv.url("127.0.0.1", "test"));
    match ureq::get(&url).call() {
        Ok(mut r) => match r.body_mut().read_to_string() {
            Ok(b) if b == "YorVM" => (Status::Ok, format!("WebDAV server answers (port {})", srv.port())),
            Ok(b) => (Status::Fail, format!("onverwacht antwoord {b:?}")),
            Err(e) => (Status::Fail, format!("{e}")),
        },
        Err(e) => (Status::Fail, format!("no answer: {e} (is a firewall blocking 127.0.0.1?)")),
    }
}

fn crypt_test(loc: &QemuLocator, tmp: &std::path::Path) -> (Status, String) {
    let disk = tmp.join("geheim.qcow2");
    let Ok(key) = crate::disk::KeyFile::new(tmp, "juist-wachtwoord") else {
        return (Status::Fail, "key file cannot be created".into());
    };
    if let Err(e) = crate::disk::create_encrypted(loc, &disk, 1, &key) {
        return (Status::Fail, format!("creating failed: {e}"));
    }
    if let Err(e) = crate::disk::verify_key(loc, &disk, &key) {
        return (Status::Fail, format!("juist wachtwoord geweigerd: {e}"));
    }
    let Ok(wrong) = crate::disk::KeyFile::new(tmp, "fout") else { return (Status::Fail, "sleutel".into()) };
    match crate::disk::verify_key(loc, &disk, &wrong) {
        Err(_) => (Status::Ok, "creating, opening and refusing a wrong password work".into()),
        Ok(()) => (Status::Fail, "fout wachtwoord werd aanvaard".into()),
    }
}

fn usb_status(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> (Status, String) {
    let n = crate::devices::usb_devices().len();
    match host.os {
        HostOs::Windows => match crate::usbredir::backend(loc, host, arch) {
            Some(crate::usbredir::Backend::UsbDk) => (Status::Ok, format!("UsbDk ({n} apparaten zichtbaar)")),
            Some(crate::usbredir::Backend::UsbIp) => {
                let running = crate::usbip::usbipd_running();
                let state = crate::usbip::usbipd_state();
                if running {
                    (Status::Ok, format!("usbipd-win is running ({} devices according to usbipd)", state.len()))
                } else {
                    (Status::Warn, "usbipd-win is installed but not running: restart the computer".into())
                }
            }
            None => (Status::Warn, "no USB route (UsbDk or usbipd-win missing)".into()),
        },
        _ => {
            if crate::devices::supports_device(loc, arch, "usb-host") {
                (Status::Ok, format!("usb-host ({n} apparaten zichtbaar)"))
            } else {
                (Status::Warn, "this QEMU build has no usb-host".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stamp_dates() {
        assert_eq!(super::stamp(0), "1970-01-01_0000");
        assert_eq!(super::stamp(1_794_070_320), "2026-11-07_1652");
        assert_eq!(super::stamp(951_782_400), "2000-02-29_0000");
    }
}
