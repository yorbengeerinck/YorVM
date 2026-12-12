//! yorvm-tpm via the real start code of YorVM (launch::start): read the banner,
//! QEMU arguments, TPM state in the VM folder. Same path as on Windows, but
//! here via the Unix socket (the TCP path is in qemu.rs).

use yorvm_core::host::HostInfo;
use yorvm_core::launch::{self, DisplayMode, TpmMode};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::store::Store;
use yorvm_core::vm::Arch;

#[test]
fn vm_starts_with_yorvm_tpm() {
    let bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_yorvm-tpm"));
    // Make yorvm-tpm findable and force it (otherwise Linux picks swtpm).
    unsafe {
        std::env::set_var("YORVM_QEMU_DIR", bin.parent().unwrap());
        std::env::set_var("YORVM_TPM", "yorvm");
    }
    let loc = QemuLocator::default();
    if loc.system(Arch::X86_64).is_err() || loc.img().is_err() || loc.uefi(Arch::X86_64, false).is_none() {
        eprintln!("QEMU or UEFI is missing, skipped");
        return;
    }
    assert!(matches!(loc.tpm(Arch::X86_64), Some(yorvm_core::qemu::TpmBin::Yorvm(_))));
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("vms")).unwrap();
    let mut vm = yorvm_core::templates::find("windows11").unwrap().instantiate("Win11 TPM");
    vm.memory_mb = 512;
    vm.disk_gb = 1;
    vm.secure_boot = false;
    vm.network = yorvm_core::vm::NetMode::None;
    let vm = store.create(vm, &loc).unwrap();
    let host = HostInfo::detect();
    let mut r = launch::start(&store, &loc, &host, &vm, false, DisplayMode::Headless).unwrap();
    assert_eq!(r.info.tpm, TpmMode::Emulated);
    let state = store.vm_dir(&vm.id).join("tpm").join("tpm2-permall.bin");
    let t0 = std::time::Instant::now();
    while !state.exists() && t0.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(state.exists(), "TPM state in the VM folder");
    assert!(r.alive());
    if let Ok(mut q) = yorvm_core::qmp::Qmp::connect(r.info.qmp_port) {
        let _ = q.quit();
    }
    let _ = r.qemu.wait();
    // yorvm-tpm stopt vanzelf met QEMU.
    let t1 = std::time::Instant::now();
    while r.swtpm.as_mut().unwrap().try_wait().unwrap().is_none() && t1.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(r.swtpm.as_mut().unwrap().try_wait().unwrap().is_some());
}
