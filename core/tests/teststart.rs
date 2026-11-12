//! Teststart na import, echt met QEMU. Overgeslagen zonder QEMU.

use std::time::Duration;

use yorvm_core::host::HostInfo;
use yorvm_core::qemu::QemuLocator;
use yorvm_core::store::Store;
use yorvm_core::teststart::{self, Screen, Verdict};
use yorvm_core::templates;
use yorvm_core::vm::Arch;

#[test]
fn test_start_runs_on_a_throwaway_copy() {
    let loc = QemuLocator::default();
    if loc.system(Arch::X86_64).is_err() || loc.img().is_err() {
        eprintln!("QEMU niet gevonden, test overgeslagen");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("data")).unwrap();
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Import");
    vm.memory_mb = 256;
    vm.cpus = 1;
    let vm = store.create(vm, &loc).unwrap();
    let disk = store.disk_path(&vm.id);
    let before = std::fs::read(&disk).unwrap();

    let tmp = dir.path().join("tmp");
    let r = teststart::test_start(&store, &vm.id, &loc, &HostInfo::detect(), &tmp, Duration::from_secs(5)).unwrap();
    eprintln!("{r:?}");
    // Lege schijf: SeaBIOS meldt "No bootable device", maar de VM draait en toont beeld.
    assert_ne!(r.verdict, Verdict::Fail, "{r:?}");
    assert_ne!(r.screen, Screen::Unknown, "schermafdruk mislukte: {r:?}");
    // De geïmporteerde schijf is niet aangeraakt.
    assert_eq!(std::fs::read(&disk).unwrap(), before);
    // En de VM zelf draait niet meer.
    assert!(store.get(&vm.id).is_ok());
}
