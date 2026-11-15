//! Echte tests met qemu-system-aarch64 (in emulatie op x86-testmachines;
//! op een ARM-host met KVM/HVF/WHPX draait precies dezelfde configuratie native).

use std::path::Path;

use yorvm_core::host::HostInfo;
use yorvm_core::launch::{self, DisplayMode, TpmMode};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::qmp::Qmp;
use yorvm_core::store::Store;
use yorvm_core::templates;
use yorvm_core::vm::Arch;

fn ready(loc: &QemuLocator) -> bool {
    let ok = loc.system(Arch::Aarch64).is_ok() && loc.img().is_ok() && loc.uefi(Arch::Aarch64, false).is_some();
    if !ok {
        eprintln!("qemu-system-aarch64 of ARM-firmware ontbreekt, test overgeslagen");
    }
    ok
}

fn devices(q: &mut Qmp) -> String {
    q.hmp("info qtree").unwrap()
}

#[test]
fn windows11_arm_boots_with_tpm_nvme_ramfb_and_bypass() {
    let loc = QemuLocator::default();
    if !ready(&loc) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let iso = dir.path().join("Win11_ARM64.iso");
    std::fs::write(&iso, vec![0u8; 2 << 20]).unwrap();
    let mut vm = templates::find("windows11-arm").unwrap().instantiate("Windows ARM");
    vm.memory_mb = 1024;
    vm.cpus = 2;
    vm.iso = Some(iso);
    let vm = store.create(vm, &loc).unwrap();

    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, true, DisplayMode::InApp).unwrap();
    eprintln!("runtime: {:?}", r.info);
    // Zelfde keuze als de app: swtpm (Linux/macOS) of yorvm-tpm (Windows, met onze QEMU).
    let expected_tpm = if loc.tpm(Arch::Aarch64).is_some() { TpmMode::Emulated } else { TpmMode::Bypass };
    assert_eq!(r.info.tpm, expected_tpm);
    assert!(r.info.vnc.is_some());

    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    assert_eq!(q.status().unwrap(), "running");
    let tree = devices(&mut q);
    for dev in ["nvme", "ramfb", "qemu-xhci", "usb-tablet", "usb-kbd"] {
        assert!(tree.contains(dev), "{dev} ontbreekt in de VM");
    }
    assert!(!tree.contains("virtio-gpu"), "Windows ARM mag geen virtio-gpu krijgen");
    if expected_tpm == TpmMode::Emulated {
        assert_eq!(q.execute("query-tpm", None).unwrap()[0]["model"], "tpm-tis");
    }
    // Het antwoordbestand bevat ook de ARM64-sectie
    if let Ok(xml) = std::fs::read_to_string(store.vm_dir(&vm.id).join("unattend/autounattend.xml")) {
        assert!(xml.contains("processorArchitecture=\"arm64\""));
    }
    q.quit().unwrap();
    r.qemu.wait().unwrap();
}

#[test]
fn linux_arm_boots_with_virtio_gpu() {
    let loc = QemuLocator::default();
    if !ready(&loc) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let mut vm = templates::find("linux-arm").unwrap().instantiate("Linux ARM");
    vm.memory_mb = 512;
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    assert_eq!(q.status().unwrap(), "running");
    let tree = devices(&mut q);
    assert!(tree.contains("virtio-gpu-pci"));
    assert!(tree.contains("virtio-blk"));
    // Reboot werkt ook op ARM via een vers proces
    q.reset().unwrap();
    r.qemu.wait().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(r.wants_restart());
    assert!(Path::new(&r.log).exists());
}
