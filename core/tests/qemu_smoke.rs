//! Echte end-to-end tests met QEMU. Worden overgeslagen als QEMU (of OVMF/swtpm)
//! niet geïnstalleerd is. Draaien: cargo test --test qemu_smoke -- --nocapture

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

use yorvm_core::host::HostInfo;
use yorvm_core::launch::{self, DisplayMode, TpmMode};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::qmp::Qmp;
use yorvm_core::store::Store;
use yorvm_core::templates;
use yorvm_core::vm::Arch;

fn have_qemu(loc: &QemuLocator) -> bool {
    loc.system(Arch::X86_64).is_ok() && loc.img().is_ok()
}

#[test]
fn create_start_snapshot_stop() {
    let loc = QemuLocator::default();
    if !have_qemu(&loc) {
        eprintln!("QEMU niet gevonden, test overgeslagen");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let host = HostInfo::detect();

    let mut vm = templates::find("linux-x86").unwrap().instantiate("Smoke Test");
    vm.memory_mb = 256;
    vm.cpus = 1;
    let vm = store.create(vm, &loc).unwrap();
    store.offline_snapshot(&vm.id, "create", "leeg", &loc).unwrap();

    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    // Accelerator wordt echt uitgelezen bij QEMU.
    let accel = r.info.accelerator.clone().unwrap();
    eprintln!("accelerator: {accel}");
    assert!(["kvm", "tcg", "hvf", "whpx", "nvmm"].contains(&accel.as_str()));

    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    assert_eq!(q.status().unwrap(), "running");
    // Met WHPX: snapshot van alleen de schijf (QEMU kan daar geen geheugen bewaren).
    // Onder TCG (CI-runner) sluit QEMU de QMP-verbinding bij een live snapshot: dan overslaan.
    // shortcut: live snapshot alleen testen met KVM/WHPX/HVF, upgraden als de CI een werkende QEMU krijgt.
    let live = accel != "tcg";
    if live {
        let with_memory = q.save_snapshot_live("live-1").unwrap();
        eprintln!("live snapshot met geheugen: {with_memory}");
    }
    q.pause().unwrap();
    assert_eq!(q.status().unwrap(), "paused");
    q.resume().unwrap();
    q.quit().unwrap();
    r.qemu.wait().unwrap();

    let snaps = store.list_snapshots(&vm.id, &loc).unwrap();
    let expected: Vec<&str> = if live { vec!["leeg", "live-1"] } else { vec!["leeg"] };
    assert_eq!(snaps, expected);
}

#[test]
fn windows11_with_swtpm_secure_boot_and_in_app_display() {
    let loc = QemuLocator::default();
    if !have_qemu(&loc) || loc.swtpm().is_none() || loc.uefi(Arch::X86_64, true).is_none() {
        eprintln!("QEMU/swtpm/OVMF niet compleet, test overgeslagen");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let host = HostInfo::detect();

    let mut vm = templates::find("windows11").unwrap().instantiate("Win11 Test");
    vm.memory_mb = 1024;
    vm.cpus = 1;
    let vm = store.create(vm, &loc).unwrap();

    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::InApp).unwrap();
    eprintln!("runtime: {:?}", r.info);
    assert_eq!(r.info.tpm, TpmMode::Emulated);
    assert!(r.info.secure_boot);
    assert!(r.swtpm.is_some());

    // QEMU ziet de TPM 2.0
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let tpm = q.execute("query-tpm", None).unwrap();
    assert_eq!(tpm[0]["model"], "tpm-tis");
    assert_eq!(tpm[0]["options"]["type"], "emulator");

    // VNC-websocket luistert en spreekt het RFB-protocol (na HTTP-upgrade)
    let vnc = r.info.vnc.clone().unwrap();
    assert_eq!(vnc.password.len(), 8);
    let mut s = TcpStream::connect(("127.0.0.1", vnc.ws_port)).unwrap();
    write!(s, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: binary\r\n\r\n").unwrap();
    let mut buf = [0u8; 512];
    let n = s.read(&mut buf).unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(resp.starts_with("HTTP/1.1 101"), "{resp}");

    // NVRAM- en TPM-staat bewaard per VM
    let files = launch::vm_files(&store, &vm.id);
    assert!(files.iter().any(|f| f.ends_with("efivars-secure.fd")));
    assert!(store.vm_dir(&vm.id).join("tpm").is_dir());

    q.quit().unwrap();
    r.qemu.wait().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!r.alive());
    assert!(matches!(r.swtpm.as_mut().unwrap().try_wait(), Ok(Some(_))), "swtpm moet mee stoppen");
}

/// Alleen op Linux/macOS: gebruikt symlinks en /usr/share/qemu.
#[cfg(unix)]
#[test]
fn windows11_without_swtpm_uses_setup_bypass() {
    let full = QemuLocator::default();
    if !have_qemu(&full) || full.uefi(Arch::X86_64, true).is_none() {
        return;
    }
    // Locator met alleen QEMU, zonder swtpm (zoals op Windows-hosts).
    let bin = tempfile::tempdir().unwrap();
    for p in ["qemu-system-x86_64", "qemu-img"] {
        std::os::unix::fs::symlink(full.find(p).unwrap(), bin.path().join(p)).unwrap();
    }
    let mut dirs = vec![bin.path().to_path_buf()];
    dirs.extend(["/usr/share/qemu"].iter().map(Into::into));
    let loc = QemuLocator { search_dirs: dirs, bundled: None };
    assert!(loc.swtpm().is_none());

    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let mut vm = templates::find("windows11").unwrap().instantiate("Win11 Bypass");
    vm.memory_mb = 1024;
    vm.iso = Some(Path::new("/dev/null").into()); // lege "ISO" volstaat om te starten
    let vm = store.create(vm, &loc).unwrap();

    // Gewoon "Starten" (niet "vanaf ISO"): met een lege schijf start de
    // firmware toch van de ISO, dus ook dan moet het antwoordbestand er zijn.
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    assert_eq!(r.info.tpm, TpmMode::Bypass);
    let xml = std::fs::read_to_string(store.vm_dir(&vm.id).join("unattend-bypass/autounattend.xml")).unwrap();
    assert!(xml.contains("BypassTPMCheck"));

    // De antwoord-"USB-stick" is echt aan de VM gekoppeld.
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let blocks = q.execute("query-block", None).unwrap();
    let names: Vec<_> = blocks.as_array().unwrap().iter().map(|b| b["device"].as_str().unwrap_or("").to_string()).collect();
    assert!(names.contains(&"unattend".to_string()), "{names:?}");
    q.quit().unwrap();
    r.qemu.wait().unwrap();
}

/// Simuleert een host die KVM verwacht maar niet krijgt (zoals WHPX dat uit
/// staat op Windows): YorVM moet terugvallen op TCG en dat melden.
#[test]
fn falls_back_to_tcg_when_native_accel_is_refused() {
    let loc = QemuLocator::default();
    if !have_qemu(&loc) || Path::new("/dev/kvm").exists() {
        return;
    }
    use yorvm_core::host::{Accelerator, HostOs};
    let host = HostInfo { os: HostOs::Linux, arch: Some(Arch::X86_64), native_accel: Some(Accelerator::Kvm) };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Fallback");
    vm.memory_mb = 256;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    assert_eq!(r.info.accelerator.as_deref(), Some("tcg"));
    assert!(r.info.accel_fallback);
    Qmp::connect(r.info.qmp_port).unwrap().quit().unwrap();
    r.qemu.wait().unwrap();
}

/// "Starten vanaf ISO" = één keer: na een reboot moet de geïnstalleerde schijf
/// voor de ISO komen, anders start de installer telkens opnieuw.
#[test]
fn iso_boots_only_once_then_disk_after_reboot() {
    let loc = QemuLocator::default();
    if !have_qemu(&loc) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let iso = dir.path().join("install.iso");
    std::fs::write(&iso, vec![0u8; 2 << 20]).unwrap();
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Herstart");
    vm.memory_mb = 256;
    vm.iso = Some(iso);
    let vm = store.create(vm, &loc).unwrap();

    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, true, DisplayMode::Headless).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let get = |q: &mut Qmp, dev: &str| {
        q.execute("qom-get", Some(serde_json::json!({ "path": format!("/machine/peripheral/{dev}"), "property": "bootindex" })))
            .unwrap()
            .as_i64()
            .unwrap()
    };
    // Na de start staat de schijf (1) vóór de ISO (2) voor elke volgende boot
    assert_eq!(get(&mut q, "yorvm-disk"), 1);
    assert_eq!(get(&mut q, "yorvm-cd"), 2);
    // Een reboot sluit QEMU af en markeert de VM om opnieuw te starten
    q.reset().unwrap();
    r.qemu.wait().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(r.wants_restart(), "reboot moet een herstart aanvragen");
    assert!(std::fs::read_to_string(&r.log).unwrap().contains("qemu-system-x86_64"));

    // Herstart zoals de app dat doet: nu zonder ISO -> eerst de schijf
    let mut r2 = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let mut q2 = Qmp::connect(r2.info.qmp_port).unwrap();
    assert_eq!(q2.status().unwrap(), "running");
    assert_eq!(get(&mut q2, "yorvm-disk"), 1);
    assert_eq!(get(&mut q2, "yorvm-cd"), 2);
    // Gewoon afsluiten (quit) vraagt geen herstart
    q2.quit().unwrap();
    r2.qemu.wait().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!r2.wants_restart());
}
