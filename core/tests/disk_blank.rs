//! Does YorVM recognise an empty (not yet installed) disk?
use std::process::Command;
use yorvm_core::disk::is_blank;

fn qemu_img(args: &[&str]) -> bool {
    let img = yorvm_core::qemu::QemuLocator::default().find("qemu-img").unwrap_or_else(|| "qemu-img".into());
    Command::new(img).args(args).status().is_ok_and(|s| s.success())
}

#[test]
fn blank_disk_detection() {
    if !qemu_img(&["--version"]) {
        eprintln!("qemu-img is missing: test skipped");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();

    // Net aangemaakt: leeg.
    assert!(qemu_img(&["create", "-q", "-f", "qcow2", &p("leeg.qcow2"), "8G"]));
    assert!(is_blank(d.path().join("leeg.qcow2").as_path()));

    // Encrypted and just created: also empty, without knowing the password.
    assert!(qemu_img(&[
        "create", "-q", "--object", "secret,id=s,data=geheim", "-f", "qcow2",
        "-o", "encrypt.format=luks,encrypt.key-secret=s", &p("versleuteld.qcow2"), "1G",
    ]));
    assert!(is_blank(d.path().join("versleuteld.qcow2").as_path()));

    // With data (as after an installation): not empty.
    std::fs::write(d.path().join("data.raw"), vec![0x55u8; 4 << 20]).unwrap();
    assert!(qemu_img(&["convert", "-q", "-f", "raw", "-O", "qcow2", &p("data.raw"), &p("vol.qcow2")]));
    assert!(!is_blank(d.path().join("vol.qcow2").as_path()));

    // Linked clone (backing file): not empty.
    assert!(qemu_img(&["create", "-q", "-f", "qcow2", "-b", "vol.qcow2", "-F", "qcow2", &p("kloon.qcow2")]));
    assert!(!is_blank(d.path().join("kloon.qcow2").as_path()));

    // No qcow2 or not readable: not empty (so never mistakenly from the ISO).
    assert!(!is_blank(d.path().join("data.raw").as_path()));
    assert!(!is_blank(d.path().join("does-not-exist.qcow2").as_path()));
}
