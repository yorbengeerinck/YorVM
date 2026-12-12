//! End-to-end tests of phase 2 with real QEMU processes: YorNet (switch +
//! router + DHCP), encrypted VMs, shared folders, USB passthrough,
//! sound, several network cards and automatic installation.
//! Skipped when QEMU is not installed.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use yorvm_core::host::HostInfo;
use yorvm_core::launch::{self, DisplayMode, StartContext};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::qmp::Qmp;
use yorvm_core::store::Store;
use yorvm_core::templates;
use yorvm_core::vm::{Arch, NetMode, SharedFolder, UsbDevice};
use yorvm_core::yornet::{YorNetManager, YorNetStore};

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

fn stop(r: &mut launch::RunningVm) {
    if let Ok(mut q) = Qmp::connect(r.info.qmp_port) {
        let _ = q.quit();
    }
    let _ = r.qemu.wait();
    r.alive();
}

/// Two empty VMs on YorNet8 (NAT). Without an operating system the BIOS tries
/// to start via the network (iPXE): that asks for an address via DHCP. If that arrives,
/// then switch, router and DHCP work together, exactly like for a real guest.
#[test]
fn yornet_two_vms_get_dhcp_addresses_through_switch_and_router() {
    let Some((loc, _dir, store)) = setup() else { return };
    let host = HostInfo::detect();
    let nets = YorNetManager::default();
    let ctx = StartContext { password: None, nets: Some(&nets) };
    let mut running = Vec::new();
    let mut macs = Vec::new();
    for name in ["Net A", "Net B"] {
        let mut vm = small(name);
        vm.network = NetMode::Yornet("yornet8".into());
        let vm = store.create(vm, &loc).unwrap();
        macs.push(vm.mac(0));
        running.push(launch::start_with(&store, &loc, &host, &vm, false, DisplayMode::Headless, ctx).unwrap());
    }
    let net = YorNetStore::at(store.root()).get("yornet8").unwrap();
    let start = Instant::now();
    let mut st = nets.status("yornet8");
    while start.elapsed() < Duration::from_secs(120) {
        st = nets.status("yornet8");
        if macs.iter().all(|m| st.addresses.contains_key(m)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("YorNet8: {st:?}");
    assert!(st.running && st.router);
    assert_eq!(st.connections, 3, "2 VMs + router on the switch");
    let ips: Vec<_> = macs.iter().map(|m| *st.addresses.get(m).expect("VM got no address via DHCP")).collect();
    assert_ne!(ips[0], ips[1], "every VM its own address");
    for ip in &ips {
        assert!(net.contains(*ip) && *ip >= net.dhcp_start(), "{ip} from the DHCP range of {}", net.subnet);
    }
    for r in &mut running {
        stop(r);
    }
    nets.stop_all();
}

#[test]
fn encrypted_vm_starts_only_with_the_right_password() {
    let Some((loc, _dir, store)) = setup() else { return };
    let host = HostInfo::detect();
    let vm = store.create_with_password(small("Vault"), &loc, Some("correct")).unwrap();
    let err = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).err().unwrap();
    assert!(err.to_string().contains("password needed"), "{err}");
    let bad = StartContext { password: Some("wrong"), nets: None };
    let err = launch::start_with(&store, &loc, &host, &vm, false, DisplayMode::Headless, bad).err().unwrap();
    assert!(err.to_string().contains("wrong password"), "{err}");
    let good = StartContext { password: Some("correct"), nets: None };
    let mut r = launch::start_with(&store, &loc, &host, &vm, false, DisplayMode::Headless, good).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let blocks = q.execute("query-block", None).unwrap().to_string();
    assert!(blocks.contains("\"encrypted\":true"), "{blocks}");
    // The password file is gone as soon as the VM runs.
    let keys = std::fs::read_dir(store.vm_dir(&vm.id)).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".key-")).count();
    assert_eq!(keys, 0);
    drop(q); // QEMU accepts one QMP connection at a time
    stop(&mut r);
}

#[test]
fn shares_usb_sound_and_extra_nics_are_attached() {
    let Some((loc, dir, store)) = setup() else { return };
    let host = HostInfo::detect();
    let shared = dir.path().join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("lees-mij.txt"), "from the host").unwrap();
    let mut vm = small("Everything");
    vm.shares = vec![SharedFolder { name: "docs".into(), path: shared.clone(), read_only: false }];
    vm.usb_devices = vec![UsbDevice { vendor_id: 0x1234, product_id: 0x5678, name: "test".into() }];
    vm.extra_nics = vec![NetMode::None, NetMode::Nat];
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let periph = q.execute("qom-list", Some(serde_json::json!({ "path": "/machine/peripheral" }))).unwrap().to_string();
    assert!(periph.contains("yorvm-nic0") && periph.contains("yorvm-nic2") && !periph.contains("yorvm-nic1"), "{periph}");
    if r.info.usb_host {
        assert!(periph.contains("usb-1234-5678"), "{periph}");
    }

    // Shared folder: 9p mount (Linux/macOS host) and WebDAV address for every guest.
    let sv = &r.info.shares[0];
    assert!(sv.mount_9p.as_deref().unwrap_or("").contains("mount -t 9p") || cfg!(windows));
    let url = sv.webdav_url.clone().expect("NAT card => WebDAV address");
    assert!(url.starts_with("http://10.0.2.2:"), "{url}");
    // Reachable from the host on 127.0.0.1 (the guest sees that as 10.0.2.2).
    let path_and_port = url.trim_start_matches("http://10.0.2.2:");
    let (port, path) = path_and_port.split_once('/').unwrap();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
    write!(s, "GET /{path}/lees-mij.txt HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    assert!(resp.ends_with("from the host"), "{resp}");
    drop(q);
    stop(&mut r);
    // After stopping the share is gone.
    drop(r);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).is_err());
}

#[test]
fn qemu_accepts_sound_arguments() {
    // The real backend depends on the host; "none" proves that QEMU accepts the card itself.
    let Some((loc, _dir, store)) = setup() else { return };
    let host = HostInfo::detect();
    for tpl in ["linux-x86", "linux-arm"] {
        let mut vm = templates::find(tpl).unwrap().instantiate(&format!("Sound {tpl}"));
        vm.memory_mb = 256;
        vm.disk_gb = 1;
        if loc.system(vm.arch).is_err() {
            continue;
        }
        let vm = store.create(vm, &loc).unwrap();
        let mut o = yorvm_core::qemu::LaunchOptions::simple(yorvm_core::qemu::free_port().unwrap(), yorvm_core::qemu::Display::Headless);
        o.audio = Some("none".into());
        // TCG: works on every host (KVM would need /dev/kvm rights, which CI does not have).
        // The guest stays paused (-S below), so TCG never runs it.
        o.accel = Some(yorvm_core::host::Accelerator::Tcg);
        o.data_dir = loc.data_dir();
        if vm.uses_uefi() {
            let fw = loc.uefi(vm.arch, false).expect("firmware");
            let vars = store.vm_dir(&vm.id).join("vars.fd");
            std::fs::copy(&fw.vars_template, &vars).unwrap();
            o.firmware = Some((fw.code, vars));
        }
        let mut args = yorvm_core::qemu::build_args(&vm, &store.disk_path(&vm.id), &host, &o);
        // Paused (-S): the test only checks that QEMU accepts the card. Running an ARM guest
        // under TCG on a stock Windows QEMU crashes at once (BUGS.md F16).
        args.push("-S".into());
        let log = store.vm_dir(&vm.id).join("q.log");
        let mut child = yorvm_core::qemu::spawn(&loc, vm.arch, &args, &log).unwrap();
        let start = Instant::now();
        let mut q = loop {
            assert!(child.try_wait().unwrap().is_none(), "QEMU stopte: {}", yorvm_core::qemu::log_tail(&log, 5));
            if let Ok(q) = Qmp::connect(o.qmp_port) {
                break q;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(100));
        };
        let periph = q.execute("qom-list", Some(serde_json::json!({ "path": "/machine/peripheral-anon" }))).unwrap().to_string();
        let audio = q.hmp("info qtree").unwrap();
        assert!(audio.contains("hda-duplex") || audio.contains("usb-audio"), "{tpl}: {periph}");
        let _ = q.quit();
        let _ = child.wait();
    }
}

#[test]
fn unattended_media_only_on_first_install_boot() {
    let Some((loc, dir, store)) = setup() else { return };
    let Some(tool) = ["xorriso", "genisoimage"].into_iter().find(|t| std::process::Command::new(t).arg("-version").output().is_ok()) else {
        eprintln!("no ISO maker, test skipped");
        return;
    };
    // Fake Windows ISO: enough to be recognised.
    let src = dir.path().join("iso");
    std::fs::create_dir_all(src.join("sources")).unwrap();
    std::fs::write(src.join("sources/boot.wim"), b"wim").unwrap();
    std::fs::write(src.join("sources/lang.ini"), "[Available UI Languages]\nnl-NL = 3\n").unwrap();
    let iso = dir.path().join("win.iso");
    let mut c = std::process::Command::new(tool);
    if tool == "xorriso" {
        c.args(["-as", "mkisofs"]);
    }
    assert!(c.args(["-J", "-r", "-quiet", "-o"]).arg(&iso).arg(&src).status().unwrap().success());

    let host = HostInfo::detect();
    let mut vm = templates::find("windows10").unwrap().instantiate("Auto Win");
    vm.memory_mb = 512;
    vm.disk_gb = 1;
    vm.iso = Some(iso);
    let mut vm = store.create(vm, &loc).unwrap();
    let setup = yorvm_core::unattend::UnattendedSetup {
        username: "jan".into(), password: "test1234".into(), full_name: "Jan".into(), hostname: "pc-jan".into(),
        region: "nl-BE".into(), product_key: String::new(), desktop: false,
    };
    let kind = yorvm_core::unattend::prepare(&vm, &store.vm_dir(&vm.id), &setup).unwrap();
    assert_eq!(kind, yorvm_core::unattend::Installer::Windows);
    let xml = std::fs::read_to_string(store.vm_dir(&vm.id).join("unattend/autounattend.xml")).unwrap();
    assert!(xml.contains("<UILanguage>nl-NL</UILanguage>") && xml.contains("<Name>jan</Name>"));
    vm.unattended_pending = true;
    store.save(&vm).unwrap();

    let mut r = launch::start(&store, &loc, &host, &vm, true, DisplayMode::Headless).unwrap();
    assert!(r.info.unattended);
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let blocks = q.execute("query-block", None).unwrap().to_string();
    assert!(blocks.contains("\"unattend\""), "antwoordbestand als USB-stick: {blocks}");
    assert!(blocks.contains("\"yorvmtools\""), "YorVM station for drivers and folders");
    let tools = store.vm_dir(&vm.id).join("guest-tools");
    assert!(tools.join("yorvm-guest.ps1").is_file() && tools.join("shares.json").is_file());
    drop(q);
    stop(&mut r);
    assert!(!store.get(&vm.id).unwrap().unattended_pending, "only once");

    // Windows has meanwhile written to the disk (an empty disk would again
    // als installatiestart tellen).
    let disk = store.disk_path(&vm.id);
    assert!(std::process::Command::new(QemuLocator::default().find("qemu-io").unwrap_or_else(|| "qemu-io".into()))
        .args(["-c", "write 0 64k"])
        .arg(&disk)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!yorvm_core::disk::is_blank(&disk));

    // Next start (from disk): no stick any more, files with password gone.
    let vm = store.get(&vm.id).unwrap();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    assert!(!r.info.unattended);
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let blocks = q.execute("query-block", None).unwrap().to_string();
    assert!(!blocks.contains("\"unattend\"") && blocks.contains("\"yorvmtools\""));
    assert!(!store.vm_dir(&vm.id).join("unattend").exists());
    drop(q);
    stop(&mut r);
}

/// Windows USB path (usbredir) live add and remove via QMP, like the app does.
#[test]
fn usb_redir_live_attach_and_detach() {
    let Some((loc, _dir, store)) = setup() else { return };
    if !yorvm_core::devices::supports_device(&loc, Arch::X86_64, "usb-redir") {
        eprintln!("QEMU without usb-redir, test skipped");
        return;
    }
    let host = HostInfo::detect();
    let vm = store.create(small("Redir"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let dev = UsbDevice { vendor_id: 0x0781, product_id: 0x5581, name: String::new() };
    let port = yorvm_core::qemu::free_port().unwrap();
    q.execute("chardev-add", Some(yorvm_core::usbredir::qmp_chardev_add(&dev, port))).unwrap();
    q.execute("device_add", Some(yorvm_core::usbredir::qmp_device_add(&dev))).unwrap();
    // QEMU now listens on the port for usbredirect.
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    let periph = q.execute("qom-list", Some(serde_json::json!({ "path": "/machine/peripheral" }))).unwrap().to_string();
    assert!(periph.contains("usb-0781-5581"), "{periph}");
    q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() }))).unwrap();
    drop(q);
    stop(&mut r);
}

/// macOS path for USB sticks: a real disk (here a loop device, on
/// macOS /dev/rdiskN) attached live as a USB stick to the VM and removed again.
#[test]
fn usb_stick_as_disk_live_attach_and_detach() {
    let Some((loc, dir, store)) = setup() else { return };
    let img = dir.path().join("stick.img");
    std::fs::write(&img, vec![0u8; 16 << 20]).unwrap();
    let out = std::process::Command::new("losetup").args(["-f", "--show"]).arg(&img).output();
    let Ok(out) = out else { eprintln!("no losetup, skipped"); return };
    if !out.status.success() {
        eprintln!("losetup not allowed, skipped");
        return;
    }
    let loopdev = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let host = HostInfo::detect();
    let vm = store.create(small("Stick"), &loc).unwrap();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let dev = UsbDevice { vendor_id: 0x0781, product_id: 0x5581, name: String::new() };
    let raw = std::path::PathBuf::from(&loopdev);
    q.execute("blockdev-add", Some(yorvm_core::macusb::qmp_blockdev_add(&dev, &raw))).unwrap();
    q.execute("device_add", Some(yorvm_core::macusb::qmp_device_add(&dev))).unwrap();
    let usb = q.hmp("info usb").unwrap();
    assert!(usb.contains("QEMU USB MSD"), "stick is attached to the VM: {usb}");
    q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() }))).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    q.execute("blockdev-del", Some(serde_json::json!({ "node-name": format!("disk-{}", dev.qemu_id()) }))).unwrap();
    drop(q);
    stop(&mut r);
    let _ = std::process::Command::new("losetup").args(["-d", &loopdev]).status();
}
