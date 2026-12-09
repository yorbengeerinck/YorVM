//! End-to-end tests van de functies uit golf 1, met echte qemu-img/QEMU.
//! Worden overgeslagen als QEMU niet geïnstalleerd is.

use std::fs;
use std::path::Path;
use std::process::Command;

use yorvm_core::disk::{self, ExportFormat};
use yorvm_core::host::HostInfo;
use yorvm_core::import::{self, GuestFamily, SourceKind};
use yorvm_core::launch::{self, DisplayMode};
use yorvm_core::qemu::QemuLocator;
use yorvm_core::qmp::Qmp;
use yorvm_core::store::Store;
use yorvm_core::templates;
use yorvm_core::vm::{Arch, PortForward, Protocol};

/// qemu-img/qemu-io via de locator (de meegeleverde QEMU of een andere op de
/// pc), niet via PATH: op Windows staan ze meestal niet in PATH.
fn tool(name: &str) -> std::path::PathBuf {
    QemuLocator::default().find(name).unwrap_or_else(|| name.into())
}

fn setup() -> Option<(QemuLocator, tempfile::TempDir, Store)> {
    let loc = QemuLocator::default();
    if loc.system(Arch::X86_64).is_err() || loc.img().is_err() || loc.find("qemu-io").is_none() {
        eprintln!("QEMU niet compleet, test overgeslagen");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path().join("vms")).unwrap();
    Some((loc, dir, store))
}

fn img(args: &[&str]) {
    let st = Command::new(tool("qemu-img")).args(args).output().unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
}

/// Schrijf een herkenbaar patroon op een offset (via qemu-io).
fn write_pattern(disk: &Path, fmt: &str, byte: u8, offset: &str) {
    let o = Command::new(tool("qemu-io"))
        .args(["-f", fmt, "-c", &format!("write -P 0x{byte:02x} {offset} 64k")])
        .arg(disk)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn has_pattern(disk: &Path, byte: u8, offset: &str) -> bool {
    let o = Command::new(tool("qemu-io"))
        .args(["-r", "-f", "qcow2", "-c", &format!("read -P 0x{byte:02x} {offset} 64k")])
        .arg(disk)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    o.status.success() && !out.contains("Pattern verification failed")
}

#[test]
fn import_virtualbox_vmware_ova_and_raw_disk() {
    let Some((loc, dir, store)) = setup() else { return };
    let src = dir.path().join("bron");
    fs::create_dir_all(&src).unwrap();

    // --- VirtualBox: .vbox + .vdi met data ---
    let vdi = src.join("Ubuntu Dev.vdi");
    img(&["create", "-f", "vdi", vdi.to_str().unwrap(), "3G"]);
    write_pattern(&vdi, "vdi", 0xab, "1M");
    let vbox = src.join("Ubuntu Dev.vbox");
    fs::write(&vbox, r#"<?xml version="1.0"?><VirtualBox xmlns="http://www.virtualbox.org/"><Machine uuid="{m}" name="Ubuntu Dev" OSType="Ubuntu_64"><MediaRegistry><HardDisks><HardDisk uuid="{d}" location="Ubuntu Dev.vdi" format="VDI"/></HardDisks></MediaRegistry><Hardware><CPU count="2"/><Memory RAMSize="2048"/></Hardware><StorageControllers><StorageController name="SATA"><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{d}"/></AttachedDevice></StorageController></StorageControllers></Machine></VirtualBox>"#).unwrap();
    let plan = import::inspect(&vbox, &dir.path().join("tmp1")).unwrap();
    assert_eq!(plan.kind, SourceKind::VirtualBox);
    let vm = import::import(&plan, &plan.name, &store, &loc).unwrap();
    assert_eq!((vm.cpus, vm.memory_mb, vm.disk_gb), (2, 2048, 3));
    assert!(has_pattern(&store.disk_path(&vm.id), 0xab, "1M"), "data moet mee-geconverteerd zijn");
    assert_eq!(disk::info(&loc, &store.disk_path(&vm.id)).unwrap().format, "qcow2");

    // --- VMware: .vmx + .vmdk ---
    let vmdk = src.join("Win.vmdk");
    img(&["create", "-f", "vmdk", vmdk.to_str().unwrap(), "2G"]);
    write_pattern(&vmdk, "vmdk", 0x5c, "0");
    let vmx = src.join("Win.vmx");
    fs::write(&vmx, "displayName = \"Win10 Werk\"\nmemsize = \"4096\"\nnumvcpus = \"2\"\nguestOS = \"windows9-64\"\nsata0:0.fileName = \"Win.vmdk\"\nsata0:0.present = \"TRUE\"\n").unwrap();
    let plan = import::inspect(&vmx, &dir.path().join("tmp2")).unwrap();
    assert_eq!(plan.family, GuestFamily::Windows);
    let vm = import::import(&plan, &plan.name, &store, &loc).unwrap();
    assert_eq!(vm.template.as_deref(), Some("windows10"));
    assert!(has_pattern(&store.disk_path(&vm.id), 0x5c, "0"));

    // --- OVA (tar met .ovf + .vmdk), zoals VirtualBox/VMware exporteren ---
    let ovadir = src.join("ova");
    fs::create_dir_all(&ovadir).unwrap();
    img(&["convert", "-O", "vmdk", "-o", "subformat=streamOptimized", vmdk.to_str().unwrap(), ovadir.join("disk1.vmdk").to_str().unwrap()]);
    fs::write(ovadir.join("appliance.ovf"), r#"<?xml version="1.0"?><Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1" xmlns:ovf="http://schemas.dmtf.org/ovf/envelope/1" xmlns:rasd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_ResourceAllocationSettingData"><References><File ovf:id="f1" ovf:href="disk1.vmdk"/></References><DiskSection><Disk ovf:diskId="d1" ovf:fileRef="f1"/></DiskSection><VirtualSystem ovf:id="appl"><Name>Appliance</Name><VirtualHardwareSection><Item><rasd:ResourceType>3</rasd:ResourceType><rasd:VirtualQuantity>1</rasd:VirtualQuantity></Item><Item><rasd:AllocationUnits>byte * 2^20</rasd:AllocationUnits><rasd:ResourceType>4</rasd:ResourceType><rasd:VirtualQuantity>512</rasd:VirtualQuantity></Item></VirtualHardwareSection></VirtualSystem></Envelope>"#).unwrap();
    let ova = src.join("appliance.ova");
    let st = Command::new("tar").args(["-cf", ova.to_str().unwrap(), "-C", ovadir.to_str().unwrap(), "appliance.ovf", "disk1.vmdk"]).status().unwrap();
    assert!(st.success());
    let plan = import::inspect(&ova, &dir.path().join("tmp3")).unwrap();
    assert_eq!((plan.kind, plan.name.as_str(), plan.memory_mb), (SourceKind::Ova, "Appliance", Some(512)));
    let vm = import::import(&plan, "Appliance", &store, &loc).unwrap();
    assert!(has_pattern(&store.disk_path(&vm.id), 0x5c, "0"), "data uit de OVA moet aankomen");

    // --- Losse VHDX (Hyper-V) ---
    let vhdx = src.join("server.vhdx");
    img(&["create", "-f", "vhdx", vhdx.to_str().unwrap(), "1G"]);
    let plan = import::inspect(&vhdx, &dir.path().join("tmp4")).unwrap();
    import::import(&plan, "server", &store, &loc).unwrap();

    assert_eq!(store.list().unwrap().len(), 4);
}

#[test]
fn linked_clone_isolation_and_base_cleanup() {
    let Some((loc, _dir, store)) = setup() else { return };
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Basis");
    vm.disk_gb = 1;
    let parent = store.create(vm, &loc).unwrap();
    write_pattern(&store.disk_path(&parent.id), "qcow2", 0x11, "0");

    let child = store.clone_vm(&parent.id, "Kloon", true, &loc).unwrap();
    assert_eq!(child.cloned_from.as_deref(), Some("basis"));
    // Beide schijven hebben dezelfde (alleen-lezen) basis
    let pc = disk::backing_chain(&loc, &store.disk_path(&parent.id)).unwrap();
    let cc = disk::backing_chain(&loc, &store.disk_path(&child.id)).unwrap();
    assert_eq!(pc.len(), 2);
    assert_eq!(pc[1], cc[1]);
    assert!(fs::metadata(&pc[1]).unwrap().permissions().readonly());
    // Kloon is klein (overlay), ziet de data van het origineel
    assert!(has_pattern(&store.disk_path(&child.id), 0x11, "0"));
    // Schrijven in de kloon raakt het origineel niet
    write_pattern(&store.disk_path(&child.id), "qcow2", 0x22, "0");
    assert!(has_pattern(&store.disk_path(&child.id), 0x22, "0"));
    assert!(has_pattern(&store.disk_path(&parent.id), 0x11, "0"));

    // Origineel verwijderen: kloon blijft werken, basis blijft bestaan
    store.delete_and_gc(&parent.id, &loc).unwrap();
    assert!(pc[1].exists());
    assert!(disk::check(&loc, &store.disk_path(&child.id), false).unwrap().ok);
    // Laatste gebruiker weg: basis wordt opgeruimd
    store.delete_and_gc(&child.id, &loc).unwrap();
    assert!(!pc[1].exists());

    // Volledige kloon is zelfstandig (geen backing file)
    let vm = store.create(templates::find("linux-x86").unwrap().instantiate("Los"), &loc).unwrap();
    let full = store.clone_vm(&vm.id, "Los kopie", false, &loc).unwrap();
    assert!(disk::info(&loc, &store.disk_path(&full.id)).unwrap().backing_file.is_none());
}

#[test]
fn export_roundtrip_settings_resize_check_and_safe_restore() {
    let Some((loc, dir, store)) = setup() else { return };
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Export");
    vm.disk_gb = 1;
    let vm = store.create(vm, &loc).unwrap();
    write_pattern(&store.disk_path(&vm.id), "qcow2", 0x7e, "512k");

    for (fmt, name) in [(ExportFormat::Vmdk, "vmdk"), (ExportFormat::Vdi, "vdi"), (ExportFormat::Vhdx, "vhdx"), (ExportFormat::Vhd, "vpc")] {
        let dest = dir.path().join(format!("export.{}", fmt.extension()));
        store.export_disk(&vm.id, &dest, fmt, &loc).unwrap();
        assert_eq!(disk::info(&loc, &dest).unwrap().format, name);
        // Terug importeren: data moet identiek zijn
        let plan = import::inspect(&dest, &dir.path().join("t")).unwrap();
        let back = import::import(&plan, &format!("terug {name}"), &store, &loc).unwrap();
        assert!(has_pattern(&store.disk_path(&back.id), 0x7e, "512k"), "roundtrip via {name}");
    }

    // Instellingen: schijf vergroten mag, verkleinen niet
    let mut cfg = store.get(&vm.id).unwrap();
    cfg.disk_gb = 3;
    cfg.memory_mb = 1024;
    store.update(&cfg, &loc).unwrap();
    assert_eq!(disk::info(&loc, &store.disk_path(&vm.id)).unwrap().virtual_gb(), 3);
    cfg.disk_gb = 2;
    assert!(store.update(&cfg, &loc).is_err());

    // Schijfcontrole
    let r = disk::check(&loc, &store.disk_path(&vm.id), false).unwrap();
    assert!(r.ok, "{}", r.message);

    // Snapshot terugzetten maakt eerst een vangnet
    store.offline_snapshot(&vm.id, "create", "schoon", &loc).unwrap();
    write_pattern(&store.disk_path(&vm.id), "qcow2", 0x33, "512k");
    let safety = store.apply_snapshot_safely(&vm.id, "schoon", &loc).unwrap();
    assert!(has_pattern(&store.disk_path(&vm.id), 0x7e, "512k"));
    assert!(store.list_snapshots(&vm.id, &loc).unwrap().contains(&safety));
    // ...en het vangnet bevat de toestand van vlak ervoor
    store.offline_snapshot(&vm.id, "apply", &safety, &loc).unwrap();
    assert!(has_pattern(&store.disk_path(&vm.id), 0x33, "512k"));
}

#[test]
fn port_forward_is_reachable_and_clipboard_channel_present() {
    let Some((loc, _dir, store)) = setup() else { return };
    let host_port = yorvm_core::qemu::free_port().unwrap();
    let mut vm = templates::find("linux-x86").unwrap().instantiate("Netwerk");
    vm.memory_mb = 256;
    vm.port_forwards = vec![PortForward { protocol: Protocol::Tcp, host_port, guest_port: 22, expose_to_lan: false }];
    let vm = store.create(vm, &loc).unwrap();
    let mut r = launch::start(&store, &loc, &HostInfo::detect(), &vm, false, DisplayMode::Headless).unwrap();

    // QEMU luistert op de hostpoort (alleen 127.0.0.1)
    assert!(std::net::TcpStream::connect(("127.0.0.1", host_port)).is_ok());
    let mut q = Qmp::connect(r.info.qmp_port).unwrap();
    let chardevs = q.execute("query-chardev", None).unwrap().to_string();
    assert!(chardevs.contains("vdagent"), "klembordkanaal ontbreekt: {chardevs}");
    // Live snapshot + terugzetten werkt ondanks het klembordkanaal, dat daarna terug is
    // Met WHPX (Windows) kan QEMU geen werkgeheugen bewaren: dan alleen de schijf.
    // Zonder KVM (CI-runner op Linux, TCG) sluit QEMU de QMP-verbinding bij een live snapshot:
    // dan overslaan. shortcut: live snapshot alleen testen waar KVM of WHPX draait, upgraden als CI KVM krijgt.
    let live_ok = cfg!(windows) || std::path::Path::new("/dev/kvm").exists();
    if live_ok && q.save_snapshot_live("met-klembord").unwrap() {
        q.load_snapshot("met-klembord").unwrap();
    }
    let chardevs = q.execute("query-chardev", None).unwrap().to_string();
    assert!(chardevs.contains("vdagent"), "klembord moet terug aangesloten zijn");
    assert_eq!(q.status().unwrap(), "running");
    q.quit().unwrap();
    r.qemu.wait().unwrap();
}
