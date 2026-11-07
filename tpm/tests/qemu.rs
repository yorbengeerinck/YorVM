//! yorvm-tpm met een echte QEMU en UEFI-firmware (OVMF): de firmware start de
//! TPM (TPM2_Startup), meet de opstart (PCR_Extend) en de TPM-staat wordt
//! bewaard. Twee wegen:
//!
//! - Unix-socket + CMD_SET_DATAFD: werkt met elke QEMU (Linux/macOS).
//! - TCP + `data-addr`: de Windows-weg, met de QEMU-build van YorVM
//!   (`patches/qemu`). Zet `YORVM_QEMU_TPM` op het pad van zo'n
//!   qemu-system-x86_64 om die test te draaien.
//!
//! Overgeslagen als QEMU of OVMF ontbreekt.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn ovmf() -> Option<(PathBuf, PathBuf)> {
    for (c, v) in [
        ("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
        ("/usr/share/edk2/ovmf/OVMF_CODE.fd", "/usr/share/edk2/ovmf/OVMF_VARS.fd"),
    ] {
        if Path::new(c).exists() && Path::new(v).exists() {
            return Some((c.into(), v.into()));
        }
    }
    None
}

fn which(bin: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(bin)).find(|p| p.exists())
}

/// Start yorvm-tpm; geeft het proces, de eerste regel en het logbestand.
fn start_tpm(dir: &Path, unix: bool) -> (std::process::Child, String, PathBuf) {
    let log = dir.join("tpm.log");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_yorvm-tpm"));
    cmd.arg("--state").arg(dir.join("state")).arg("--debug");
    if unix {
        cmd.arg("--ctrl").arg(format!("unix:{}", dir.join("ctrl.sock").display()));
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    (child, line, log)
}

fn boot_and_check(qemu: &Path, tpm_args: Vec<String>, dir: &Path, log: &Path) {
    let (code, vars) = ovmf().unwrap();
    let my_vars = dir.join("vars.fd");
    std::fs::copy(vars, &my_vars).unwrap();
    let mut q = Command::new(qemu)
        .args(["-machine", "q35", "-accel", "tcg", "-m", "256", "-display", "none", "-nodefaults", "-net", "none"])
        .arg("-drive")
        .arg(format!("if=pflash,format=raw,readonly=on,file={}", code.display()))
        .arg("-drive")
        .arg(format!("if=pflash,format=raw,file={}", my_vars.display()))
        .args(tpm_args)
        .args(["-device", "tpm-crb,tpmdev=tpm0"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let t0 = Instant::now();
    let mut seen = String::new();
    while t0.elapsed() < Duration::from_secs(90) {
        seen = std::fs::read_to_string(log).unwrap_or_default();
        // 0x182 = TPM2_PCR_Extend, geslaagd
        if seen.contains("commando 0x00000182 -> rc 0x00000000") && seen.contains("commando 0x00000144 -> rc 0x00000000") {
            break;
        }
        if let Ok(Some(st)) = q.try_wait() {
            let mut e = String::new();
            use std::io::Read;
            q.stderr.take().unwrap().read_to_string(&mut e).unwrap();
            panic!("QEMU stopte ({st}): {e}");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = q.kill();
    let _ = q.wait();
    assert!(seen.contains("commando 0x00000144 -> rc 0x00000000"), "TPM2_Startup door de firmware:\n{seen}");
    assert!(seen.contains("commando 0x00000182 -> rc 0x00000000"), "PCR_Extend (metingen):\n{seen}");
    assert!(dir.join("state/tpm2-permall.bin").exists(), "TPM-staat bewaard");
}

#[test]
fn firmware_uses_tpm_over_unix_socket() {
    let (Some(qemu), Some(_)) = (which("qemu-system-x86_64"), ovmf()) else {
        eprintln!("QEMU of OVMF ontbreekt, overgeslagen");
        return;
    };
    if !cfg!(unix) {
        return;
    }
    let dir = tempfile_dir();
    let (mut tpm, line, log) = start_tpm(&dir, true);
    assert!(line.starts_with("YORVM-TPM ctrl=/"), "{line}");
    let args = vec![
        "-chardev".into(),
        format!("socket,id=chrtpm,path={}", dir.join("ctrl.sock").display()),
        "-tpmdev".into(),
        "emulator,id=tpm0,chardev=chrtpm".into(),
    ];
    boot_and_check(&qemu, args, &dir, &log);
    // Stopt vanzelf zodra QEMU weg is.
    let t0 = Instant::now();
    while tpm.try_wait().unwrap().is_none() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(tpm.try_wait().unwrap().is_some(), "yorvm-tpm stopt met QEMU");
}

#[test]
fn firmware_uses_tpm_over_tcp_like_on_windows() {
    let Some(qemu) = std::env::var_os("YORVM_QEMU_TPM").map(PathBuf::from) else {
        eprintln!("YORVM_QEMU_TPM niet gezet (QEMU met data-addr-patch), overgeslagen");
        return;
    };
    if ovmf().is_none() {
        return;
    }
    let dir = tempfile_dir();
    let (mut tpm, line, log) = start_tpm(&dir, false);
    let ports: Vec<u16> = line
        .split_whitespace()
        .filter_map(|p| p.split_once('=').and_then(|(_, v)| v.parse().ok()))
        .collect();
    assert_eq!(ports.len(), 2, "{line}");
    let args = vec![
        "-chardev".into(),
        format!("socket,id=chrtpm,host=127.0.0.1,port={}", ports[0]),
        "-tpmdev".into(),
        format!("emulator,id=tpm0,chardev=chrtpm,data-addr=127.0.0.1:{}", ports[1]),
    ];
    boot_and_check(&qemu, args, &dir, &log);
    let _ = tpm.kill();
}

#[test]
fn only_local_addresses() {
    let dir = tempfile_dir();
    let out = Command::new(env!("CARGO_BIN_EXE_yorvm-tpm"))
        .arg("--state")
        .arg(dir.join("s"))
        .args(["--ctrl", "tcp:0.0.0.0:0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("alleen lokale adressen"));
}

fn tempfile_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("yorvm-tpm-test-{}-{}", std::process::id(), rand_suffix()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rand_suffix() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(Instant::now().elapsed().as_nanos());
    h.finish()
}
