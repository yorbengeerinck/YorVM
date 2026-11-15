//! Herkent YorVM een lege (nog niet geïnstalleerde) schijf?
use std::process::Command;
use yorvm_core::disk::is_blank;

fn qemu_img(args: &[&str]) -> bool {
    let img = yorvm_core::qemu::QemuLocator::default().find("qemu-img").unwrap_or_else(|| "qemu-img".into());
    Command::new(img).args(args).status().is_ok_and(|s| s.success())
}

#[test]
fn blank_disk_detection() {
    if !qemu_img(&["--version"]) {
        eprintln!("qemu-img ontbreekt: test overgeslagen");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();

    // Net aangemaakt: leeg.
    assert!(qemu_img(&["create", "-q", "-f", "qcow2", &p("leeg.qcow2"), "8G"]));
    assert!(is_blank(d.path().join("leeg.qcow2").as_path()));

    // Versleuteld en net aangemaakt: ook leeg, zonder wachtwoord te kennen.
    assert!(qemu_img(&[
        "create", "-q", "--object", "secret,id=s,data=geheim", "-f", "qcow2",
        "-o", "encrypt.format=luks,encrypt.key-secret=s", &p("versleuteld.qcow2"), "1G",
    ]));
    assert!(is_blank(d.path().join("versleuteld.qcow2").as_path()));

    // Met data (zoals na een installatie): niet leeg.
    std::fs::write(d.path().join("data.raw"), vec![0x55u8; 4 << 20]).unwrap();
    assert!(qemu_img(&["convert", "-q", "-f", "raw", "-O", "qcow2", &p("data.raw"), &p("vol.qcow2")]));
    assert!(!is_blank(d.path().join("vol.qcow2").as_path()));

    // Gekoppelde kloon (backing-bestand): niet leeg.
    assert!(qemu_img(&["create", "-q", "-f", "qcow2", "-b", "vol.qcow2", "-F", "qcow2", &p("kloon.qcow2")]));
    assert!(!is_blank(d.path().join("kloon.qcow2").as_path()));

    // Geen qcow2 of niet te lezen: niet leeg (dus nooit per ongeluk van de ISO).
    assert!(!is_blank(d.path().join("data.raw").as_path()));
    assert!(!is_blank(d.path().join("bestaat-niet.qcow2").as_path()));
}
