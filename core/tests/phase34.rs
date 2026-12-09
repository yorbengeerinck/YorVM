//! End-to-end tests van golf 3 en 4 met echte QEMU-processen: meerdere
//! schermen, het seamless-kanaal, de SSH-doorgang voor "Terminal (SSH)",
//! het hard stoppen bij het sluiten van de app en het gedrag zonder OS.
//! Worden overgeslagen als QEMU niet geïnstalleerd is.

use std::net::TcpStream;
use std::time::{Duration, Instant};

use yorvm_core::host::HostInfo;
use yorvm_core::launch::{self, DisplayMode};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::qmp::Qmp;
use yorvm_core::store::Store;
use yorvm_core::templates;
use yorvm_core::vm::{Arch, PortForward, Protocol};

fn setup() -> Option<(QemuLocator, tempfile::TempDir, Store)> {
    let loc = QemuLocator::default();
    if loc.system(Arch::X86_64).is_err() || loc.img().is_err() {
        eprintln!("QEMU niet gevonden, test overgeslagen");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("vms")).unwrap();
    Some((loc, dir, store))
}

fn small(name: &str) -> yorvm_core::vm::VmConfig {
    let mut vm = templates::find("linux-x86").unwrap().instantiate(name);
    vm.memory_mb = 256;
    vm.cpus = 1;
    vm.disk_gb = 1;
    vm
}

fn quit(r: &mut launch::RunningVm) {
    if let Ok(mut q) = Qmp::connect(r.info.qmp_port) {
        let _ = q.quit();
    }
    let _ = r.qemu.wait();
    r.alive();
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_ok()
}

/// "Terminal (SSH)": bij een Linux-VM op NAT ligt de doorgang naar poort 22 al
/// klaar bij het starten (geen QMP nodig, dus ook nooit vast tijdens een
/// installatie). QEMU luistert op die poort, alleen op 127.0.0.1.
#[test]
fn ssh_port_is_ready_at_start_for_linux_nat() {
    let Some((loc, _dir, store)) = setup() else { return };
    let vm = store.create(small("Ssh"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let p = r.info.ssh_port.expect("ssh_port moet gezet zijn voor Linux op NAT");
    assert!(listening(p), "QEMU luistert niet op de SSH-doorgang {p}");
    let args = std::fs::read_to_string(&r.log).unwrap();
    assert!(args.contains(&format!("hostfwd=tcp:127.0.0.1:{p}-:22")), "hostfwd ontbreekt of niet alleen lokaal");
    quit(&mut r);
}

/// Heeft de gebruiker zelf al poort 22 doorgestuurd, dan geen tweede doorgang
/// (QEMU zou anders twee keer dezelfde gastpoort krijgen; de knop gebruikt dan die van hem).
#[test]
fn own_port_22_forward_means_no_extra_ssh_port() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = small("EigenSsh");
    let host_port = yorvm_core::qemu::free_port().unwrap();
    vm.port_forwards = vec![PortForward { protocol: Protocol::Tcp, host_port, guest_port: 22, expose_to_lan: false }];
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    assert_eq!(r.info.ssh_port, None);
    assert!(listening(host_port));
    quit(&mut r);
}

/// Windows-VM's krijgen geen SSH-doorgang (geen sshd); de knop is daar verborgen.
#[test]
fn windows_guest_gets_no_ssh_port() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = small("Win");
    vm.windows_guest = true;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    assert_eq!(r.info.ssh_port, None);
    quit(&mut r);
}

/// Meerdere schermen (Linux-VM) en het seamless-kanaal bij beeld in de app:
/// elk extra scherm heeft een eigen websocket, het seamless-kanaal is een
/// virtio-poort met de juiste naam, en de Watcher verbindt ermee zonder fout.
#[test]
fn in_app_two_screens_and_seamless_channel() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = small("Schermen");
    vm.screens = 2;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::InApp).unwrap();
    let vnc = r.info.vnc.clone().expect("beeld in de app heeft VNC");
    assert_eq!(vnc.extra_ws_ports.len(), 1, "scherm 2 moet een eigen websocket hebben");
    assert!(listening(vnc.ws_port));
    assert!(listening(vnc.extra_ws_ports[0]));

    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let vncs = q.execute("query-vnc-servers", None).unwrap().to_string();
    assert!(vncs.contains("\"scherm2\""), "tweede VNC-server ontbreekt: {vncs}");
    let tree = q.hmp("info qtree").unwrap();
    assert!(tree.contains("max_outputs = 2"), "GPU heeft geen 2 uitgangen");
    assert!(tree.contains("org.yorvm.seamless.0"), "seamless-poort ontbreekt in de VM");

    let sp = r.info.seamless_port.expect("seamless_port bij beeld in de app");
    let w = yorvm_core::seamless::Watcher::start(sp);
    std::thread::sleep(Duration::from_millis(1500));
    // Zonder agent in de VM: verbonden, maar niets actief.
    let st = w.state();
    assert!(!st.active && st.windows.is_empty());
    drop(w);
    drop(q);
    quit(&mut r);
}

/// Windows-VM's krijgen altijd één scherm (de Windows-driver kan er maar één).
#[test]
fn windows_guest_stays_on_one_screen() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = small("WinSchermen");
    vm.windows_guest = true;
    vm.screens = 3;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::InApp).unwrap();
    assert!(r.info.vnc.as_ref().unwrap().extra_ws_ports.is_empty());
    quit(&mut r);
}

/// Sluiten van de app: "Hard stoppen" beeindigt QEMU meteen, ook als QMP
/// bezet is (een tweede QMP-verbinding wordt door QEMU niet aangenomen, dat
/// was de oorzaak van het vastlopen bij het sluiten, F40). Zonder OS negeert
/// de VM de aan-uitknop: dan moet de app op hard stoppen kunnen terugvallen.
#[test]
fn hard_stop_works_while_qmp_is_held_and_powerdown_without_os_is_ignored() {
    let Some((loc, _dir, store)) = setup() else { return };
    let vm = store.create(small("Stop"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let mut held = Qmp::connect(r.info.qmp_port).unwrap();
    held.powerdown().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert!(matches!(r.qemu.try_wait(), Ok(None)), "zonder OS hoort de aan-uitknop niets te doen");

    let t = Instant::now();
    r.qemu.kill().unwrap();
    r.qemu.wait().unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!r.alive());
    assert!(!listening(r.info.qmp_port), "QMP-poort moet dicht zijn na hard stoppen");
}

/// De zelftest in de app controleert golf 3 en 4 ook (schermen, seamless, SSH).
#[test]
fn selftest_covers_screens_seamless_and_ssh() {
    let Some((loc, _dir, _store)) = setup() else { return };
    let rep = yorvm_core::selftest::run(&loc, &HostInfo::detect(), "test", &|_| {});
    for key in ["screens", "seamless", "ssh-port"] {
        let it = rep.items.iter().find(|i| i.key == key).unwrap_or_else(|| panic!("{key} ontbreekt in de zelftest"));
        assert_eq!(it.status, yorvm_core::selftest::Status::Ok, "{key}: {}", it.detail);
    }
    assert!(rep.items.iter().any(|i| i.key == "ssh-client"));
}
