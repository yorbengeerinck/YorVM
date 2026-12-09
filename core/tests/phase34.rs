//! End-to-end tests of phase 3 and 4 with real QEMU processes: multiple
//! screens, the seamless channel, the SSH passage for "Terminal (SSH)",
//! the forced stop when closing the app and the behaviour without an OS.
//! Skipped when QEMU is not installed.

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
        eprintln!("QEMU not found, test skipped");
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

/// "Terminal (SSH)": for a Linux VM on NAT the passage to port 22 is already
/// ready at start (no QMP needed, so never stuck during an
/// installation). QEMU listens on that port, only on 127.0.0.1.
#[test]
fn ssh_port_is_ready_at_start_for_linux_nat() {
    let Some((loc, _dir, store)) = setup() else { return };
    let vm = store.create(small("Ssh"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let p = r.info.ssh_port.expect("ssh_port must be set for Linux on NAT");
    assert!(listening(p), "QEMU is not listening on the SSH passage {p}");
    let args = std::fs::read_to_string(&r.log).unwrap();
    assert!(args.contains(&format!("hostfwd=tcp:127.0.0.1:{p}-:22")), "hostfwd is missing or not only local");
    quit(&mut r);
}

/// If the user already forwarded port 22 themselves, no second passage
/// (QEMU would otherwise get the same guest port twice; the button then uses his).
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

/// Windows VMs get no SSH passage (no sshd); the button is hidden there.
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

/// Multiple screens (Linux VM) and the seamless channel with an image in the app:
/// every extra screen has its own websocket, the seamless channel is a
/// virtio port with the right name, and the Watcher connects to it without error.
#[test]
fn in_app_two_screens_and_seamless_channel() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = small("Schermen");
    vm.screens = 2;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::InApp).unwrap();
    let vnc = r.info.vnc.clone().expect("beeld in de app heeft VNC");
    assert_eq!(vnc.extra_ws_ports.len(), 1, "screen 2 must have its own websocket");
    assert!(listening(vnc.ws_port));
    assert!(listening(vnc.extra_ws_ports[0]));

    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let vncs = q.execute("query-vnc-servers", None).unwrap().to_string();
    assert!(vncs.contains("\"scherm2\""), "second VNC server is missing: {vncs}");
    let tree = q.hmp("info qtree").unwrap();
    assert!(tree.contains("max_outputs = 2"), "GPU has no 2 outputs");
    assert!(tree.contains("org.yorvm.seamless.0"), "seamless port is missing in the VM");

    let sp = r.info.seamless_port.expect("seamless_port with an image in the app");
    let w = yorvm_core::seamless::Watcher::start(sp);
    std::thread::sleep(Duration::from_millis(1500));
    // Without an agent in the VM: connected, but nothing active.
    let st = w.state();
    assert!(!st.active && st.windows.is_empty());
    drop(w);
    drop(q);
    quit(&mut r);
}

/// Windows VMs always get one screen (the Windows driver can only do one).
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

/// Closing the app: "Force stop" ends QEMU right away, also when QMP
/// is busy (QEMU does not accept a second QMP connection, which
/// was the cause of hanging on close, F40). Without an OS the
/// VM ignores the power button: then the app must be able to fall back to a forced stop.
#[test]
fn hard_stop_works_while_qmp_is_held_and_powerdown_without_os_is_ignored() {
    let Some((loc, _dir, store)) = setup() else { return };
    let vm = store.create(small("Stop"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let mut held = Qmp::connect(r.info.qmp_port).unwrap();
    held.powerdown().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert!(matches!(r.qemu.try_wait(), Ok(None)), "without an OS the power button should do nothing");

    let t = Instant::now();
    r.qemu.kill().unwrap();
    r.qemu.wait().unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!r.alive());
    assert!(!listening(r.info.qmp_port), "QMP port must be closed after a forced stop");
}

/// The self-test in the app also checks phase 3 and 4 (screens, seamless, SSH).
#[test]
fn selftest_covers_screens_seamless_and_ssh() {
    let Some((loc, _dir, _store)) = setup() else { return };
    let rep = yorvm_core::selftest::run(&loc, &HostInfo::detect(), "test", &|_| {});
    for key in ["screens", "seamless", "ssh-port"] {
        let it = rep.items.iter().find(|i| i.key == key).unwrap_or_else(|| panic!("{key} is missing in the self-test"));
        assert_eq!(it.status, yorvm_core::selftest::Status::Ok, "{key}: {}", it.detail);
    }
    assert!(rep.items.iter().any(|i| i.key == "ssh-client"));
}
