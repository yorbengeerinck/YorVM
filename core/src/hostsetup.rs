//! Set up the host automatically: everything a user would otherwise have to install,
//! switch on or set up themselves.
//!
//! The same steps run at two moments:
//! 1. **During the installation** of YorVM (Windows installer, Linux .deb),
//!    with the administrator rights the installer already has.
//! 2. **From the app** ("Set up now"), if something is still missing (AppImage,
//!    .dmg, or a step that failed). Then the OS asks permission once
//!    (UAC on Windows, password on macOS/Linux).
//!
//! | OS      | What happens automatically |
//! |---------|-------------------------|
//! | Windows | Turn on WHPX (Windows Hypervisor Platform); install the TAP driver; per bridged VM create a TAP adapter and put it in a network bridge |
//! | Linux   | KVM and USB access for the logged-in user; allow qemu-bridge-helper; swtpm; create a network bridge for bridged |
//! | macOS   | socket_vmnet as a system service per network card (bridged) |

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Serialize;

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::Arch;
use crate::{Error, Result};

/// One check in the system check of the app.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub key: &'static str,
    pub title: String,
    pub ok: bool,
    pub detail: String,
    /// YorVM can solve this itself (with one permission window).
    pub auto: bool,
    /// After solving it a restart of the computer is needed.
    pub needs_reboot: bool,
}

// ---------------------------------------------------------------------------
// Scripts (also used by the installers)
// ---------------------------------------------------------------------------

/// Linux: run as root. Also the postinst script of the .deb package.
/// Argument `--postinst`: no apt-get (dpkg then holds the lock).
pub const LINUX_SETUP: &str = include_str!("../scripts/linux-setup.sh");

/// Linux: create a network bridge with a wired network card (NetworkManager).
/// Arguments: <network card> <bridge name>. The IP address moves along to the bridge.
pub const LINUX_BRIDGE: &str = include_str!("../scripts/linux-bridge.sh");

/// Windows: as administrator (installer or UAC). Argument 1: path to the
/// TAP installer that ships with YorVM.
pub const WINDOWS_SETUP: &str = include_str!("../scripts/windows-setup.ps1");

/// Windows: create a TAP adapter for one VM network card (if it does not
/// exist yet) and put it in a network bridge with the real network card.
/// `netsh bridge create/add` exists since Windows 11 22H2 (update Sept. 2023).
pub const WINDOWS_BRIDGE: &str = include_str!("../scripts/windows-bridge.ps1");

/// Windows: takes the TAP adapters and the real network card out of the
/// network bridge again. Otherwise the wifi or network card of the computer stays
/// bridged and the NAT internet of other VMs can be disturbed.
pub const WINDOWS_UNBRIDGE: &str = include_str!("../scripts/windows-unbridge.ps1");

/// Quick check without administrator rights: is the bridged adapter ready?
const WINDOWS_BRIDGE_CHECK: &str = r#"param([string]$Tap)
$b = Get-NetAdapterBinding -Name $Tap -ComponentID ms_bridge -ErrorAction SilentlyContinue
if ($b -and $b.Enabled) { exit 0 } else { exit 1 }
"#;

/// macOS: socket_vmnet as a system service for one network card (bridged).
/// Arguments: <socket_vmnet> <network card>. Runs as root (via osascript).
pub const MACOS_VMNET: &str = include_str!("../scripts/macos-vmnet.sh");

// ---------------------------------------------------------------------------
// Namen
// ---------------------------------------------------------------------------

/// Name of the TAP adapter for a VM network card on Windows.
pub fn windows_tap_name(vm_id: &str, nic: usize) -> String {
    format!("YorVM {vm_id} {}", nic + 1)
}

/// Linux: bridge that YorVM makes for a wired network card (at most 15 characters).
pub fn linux_bridge_name(dev: &str) -> String {
    format!("yb-{}", &dev[..dev.len().min(12)])
}

/// macOS: socket of the socket_vmnet service for a network card.
pub fn macos_vmnet_socket(ifname: &str) -> String {
    format!("/var/run/yorvm/vmnet.{ifname}.sock")
}

/// What QEMU really has to attach to for `NetMode::Bridged(value)`.
pub fn bridge_target(os: HostOs, vm_id: &str, nic: usize, value: &str) -> String {
    match os {
        HostOs::Windows => windows_tap_name(vm_id, nic),
        HostOs::Linux => {
            if Path::new("/sys/class/net").join(value).join("bridge").is_dir() || !Path::new("/sys/class/net").join(value).exists() {
                value.to_string()
            } else {
                linux_bridge_name(value)
            }
        }
        _ if value.starts_with('/') => value.to_string(),
        _ => macos_vmnet_socket(value),
    }
}

// ---------------------------------------------------------------------------
// Rechten vragen en scripts uitvoeren
// ---------------------------------------------------------------------------

fn temp_script(name: &str, body: &str) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("yorvm-{}", crate::share::new_token()));
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(name);
    std::fs::write(&p, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(p)
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Run a script with administrator rights (one permission window).
fn run_elevated(os: HostOs, script: &Path, args: &[String]) -> Result<()> {
    let status = match os {
        HostOs::Windows => {
            let mut list = vec![
                ps_quote("-NoProfile"), ps_quote("-ExecutionPolicy"), ps_quote("Bypass"),
                ps_quote("-File"), ps_quote(&format!("\"{}\"", script.display())),
            ];
            list.extend(args.iter().map(|a| ps_quote(&format!("\"{a}\""))));
            let cmd = format!(
                "$p = Start-Process -FilePath powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList {}; exit $p.ExitCode",
                list.join(",")
            );
            background_cmd("powershell.exe").args(["-NoProfile", "-Command", &cmd]).status()?
        }
        HostOs::MacOs => {
            let line = std::iter::once(sh_quote(&script.display().to_string()))
                .chain(args.iter().map(|a| sh_quote(a)))
                .collect::<Vec<_>>()
                .join(" ");
            let apple = format!(
                "do shell script \"{}\" with prompt \"YorVM wants to set up the network for your virtual machines.\" with administrator privileges",
                line.replace('\\', "\\\\").replace('"', "\\\"")
            );
            background_cmd("osascript").args(["-e", &apple]).status()?
        }
        _ => {
            let mut c = background_cmd("pkexec");
            c.arg("/bin/sh").arg(script).args(args);
            c.status()?
        }
    };
    let _ = std::fs::remove_dir_all(script.parent().unwrap_or(script));
    if status.success() {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "the setting was not applied ({status}). Did you give permission in your system's window?"
        )))
    }
}

/// Run a (bundled) script with administrator rights.
pub fn run_script_elevated(os: HostOs, name: &str, body: &str, args: &[String]) -> Result<()> {
    let script = temp_script(name, body)?;
    run_elevated(os, &script, args)
}

/// Own bundled parts next to the app (Windows: next to YorVM.exe,
/// macOS: Contents/Resources).
fn bundled(rel: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(rel), dir.join("../Resources").join(rel)].into_iter().find(|p| p.exists())
}

// ---------------------------------------------------------------------------
// Bridged via wifi (Linux)
// ---------------------------------------------------------------------------

/// Installed helper (with only CAP_NET_RAW).
pub fn wifibridge_path() -> PathBuf {
    PathBuf::from("/usr/local/libexec/yorvm/yorvm-wifibridge")
}

/// Bundled helper next to YorVM (or next to the CLI during development).
fn wifibridge_source() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("yorvm-wifibridge");
    p.is_file().then_some(p)
}

/// Is a network card wifi? (`YORVM_WIFI_IFACES=a,b` forces that, for
/// tests and for wifi cards whose driver does not report itself as wifi.)
pub fn is_wifi(iface: &str) -> bool {
    if std::env::var("YORVM_WIFI_IFACES").is_ok_and(|v| v.split(',').any(|x| x.trim() == iface)) {
        return true;
    }
    let p = Path::new("/sys/class/net").join(iface);
    p.join("wireless").exists() || p.join("phy80211").exists()
}

/// Does the installed helper have the right version and the CAP_NET_RAW right?
pub fn wifibridge_ready() -> bool {
    let p = wifibridge_path();
    let version_ok = background_cmd(&p)
        .arg("--version")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == env!("CARGO_PKG_VERSION"))
        .unwrap_or(false);
    version_ok && has_file_capability(&p)
}

#[cfg(target_os = "linux")]
fn has_file_capability(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    let name = c"security.capability";
    let n = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
    n > 0
}

#[cfg(not(target_os = "linux"))]
fn has_file_capability(_p: &Path) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Controles
// ---------------------------------------------------------------------------

fn tapinstall() -> PathBuf {
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    pf.join(r"TAP-Windows\bin\tapinstall.exe")
}

/// Does WHPX really work (feature on and computer restarted)? Briefly start an empty QEMU.
fn whpx_works(loc: &QemuLocator, host: &HostInfo) -> bool {
    let arch = host.arch.unwrap_or(Arch::X86_64);
    let Ok(bin) = loc.system(arch) else { return false };
    // Not "-machine none": WHPX on x86 requires an x86 machine and QEMU
    // then crashes (0xC0000409). A paused machine (-S) executes nothing.
    let mut cmd = background_cmd(bin);
    if let Some(d) = loc.data_dir() {
        cmd.arg("-L").arg(d);
    }
    let Ok(mut child) = cmd
        .args(["-accel", "whpx", "-machine", arch.machine(), "-S", "-nodefaults", "-display", "none"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let running = matches!(child.try_wait(), Ok(None));
    let _ = child.kill();
    let _ = child.wait();
    running
}

fn writable(p: &Path) -> bool {
    std::fs::OpenOptions::new().read(true).write(true).open(p).is_ok()
}

fn linux_usb_ok() -> bool {
    Path::new("/etc/udev/rules.d/70-yorvm.rules").exists()
        || walk_first_file(Path::new("/dev/bus/usb")).is_none_or(|f| writable(&f))
}

fn walk_first_file(dir: &Path) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = walk_first_file(&p) {
                return Some(f);
            }
        } else {
            return Some(p);
        }
    }
    None
}

/// All checks for this computer.
pub fn checks(host: &HostInfo, loc: &QemuLocator) -> Vec<Check> {
    let mut out = Vec::new();
    match host.os {
        HostOs::Windows => {
            let installed = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
                .join(r"System32\WinHvPlatform.dll")
                .exists();
            let works = installed && whpx_works(loc, host);
            out.push(Check {
                key: "whpx",
                title: "Hardwareversnelling (Windows Hypervisor Platform)".into(),
                ok: works,
                detail: match (installed, works) {
                    (_, true) => "Active: VMs run at full speed.".into(),
                    (true, false) => "Turned on, but not active yet: restart your computer.".into(),
                    (false, _) => "Off: VMs then run through slow emulation.".into(),
                },
                auto: !installed,
                needs_reboot: true,
            });
            // USB: UsbDk (x64) or usbipd-win (ARM64, or x64 without UsbDk).
            let dk = crate::usbredir::usbdk_installed();
            let ip = crate::usbip::usbipd_installed();
            let runs = ip && crate::usbip::usbipd_running();
            out.push(Check {
                key: "usb",
                title: "USB passthrough".into(),
                ok: dk || runs,
                detail: match (dk, ip, runs) {
                    (true, _, _) => "Ready (UsbDk): devices are lent and come back by themselves.".into(),
                    (false, true, true) => "Ready (usbipd-win): devices are lent and come back by themselves.".into(),
                    (false, true, false) => "usbipd-win is installed, but the service is not running: restart your computer.".into(),
                    _ => "Not installed yet.".into(),
                },
                auto: !dk && !ip && (bundled(r"drivers\UsbDk_x64.msi").is_some() || bundled(r"drivers\usbipd-win.msi").is_some()),
                needs_reboot: ip && !runs,
            });
            let tap = tapinstall().exists();
            out.push(Check {
                key: "tap",
                title: "Bridged network (TAP driver)".into(),
                ok: tap,
                detail: if tap { "Installed.".into() } else { "Not installed yet.".into() },
                auto: !tap && bundled(r"drivers\tap-windows.exe").is_some(),
                needs_reboot: false,
            });
        }
        HostOs::Linux => {
            let q = loc.img().is_ok() && loc.system(host.arch.unwrap_or(Arch::X86_64)).is_ok();
            out.push(Check { key: "qemu", title: "QEMU".into(), ok: q, detail: if q { "Installed.".into() } else { "Missing: without QEMU YorVM cannot start VMs.".into() }, auto: !q, needs_reboot: false });
            let kvm = Path::new("/dev/kvm");
            // Without /dev/kvm YorVM cannot solve it itself, but the user
            // must know it (BIOS): so do not show it as OK.
            let kvm_ok = kvm.exists() && writable(kvm);
            out.push(Check {
                key: "kvm",
                title: "Hardwareversnelling (KVM)".into(),
                ok: kvm_ok,
                detail: if !kvm.exists() {
                    "No /dev/kvm: turn on virtualisation (VT-x/AMD-V) in the BIOS.".into()
                } else if kvm_ok {
                    "Active.".into()
                } else {
                    "No access to /dev/kvm.".into()
                },
                auto: kvm.exists() && !kvm_ok,
                needs_reboot: false,
            });
            let usb = linux_usb_ok();
            out.push(Check { key: "usb", title: "USB passthrough".into(), ok: usb, detail: if usb { "Allowed.".into() } else { "No access to USB devices yet.".into() }, auto: !usb, needs_reboot: false });
            let conf = std::fs::read_to_string("/etc/qemu/bridge.conf").unwrap_or_default();
            let br = conf.lines().any(|l| l.trim() == "allow all");
            out.push(Check { key: "bridge", title: "Bridged network".into(), ok: br, detail: if br { "Allowed.".into() } else { "QEMU may not attach VMs to a bridge yet.".into() }, auto: !br, needs_reboot: false });
            let has_wifi = std::fs::read_dir("/sys/class/net")
                .map(|rd| rd.flatten().any(|e| is_wifi(&e.file_name().to_string_lossy())))
                .unwrap_or(false);
            if has_wifi {
                let wb = wifibridge_ready();
                out.push(Check {
                    key: "wifibridge",
                    title: "Bridged network via Wi-Fi".into(),
                    ok: wb,
                    detail: if wb { "Ready.".into() } else { "Helper not set up yet.".into() },
                    auto: !wb && (wifibridge_source().is_some() || Path::new("/usr/bin/yorvm-wifibridge").exists()),
                    needs_reboot: false,
                });
            }
            let sw = loc.swtpm().is_some();
            let tpm = sw || loc.tpm(host.arch.unwrap_or(crate::vm::Arch::X86_64)).is_some();
            out.push(Check {
                key: "swtpm",
                title: "Virtuele TPM (Windows 11)".into(),
                ok: tpm,
                detail: if sw { "Installed (swtpm).".into() } else if tpm { "Ready (built-in TPM of YorVM).".into() } else { "swtpm is missing (Windows 11 then installs via a workaround).".into() },
                auto: !tpm,
                needs_reboot: false,
            });
        }
        HostOs::MacOs => {
            let vmnet = vmnet_binary(loc).is_some();
            out.push(Check {
                key: "vmnet",
                title: "Bridged network (socket_vmnet)".into(),
                ok: vmnet,
                detail: if vmnet { "Ready: YorVM starts the service per network card as soon as you choose bridged.".into() } else { "socket_vmnet is missing in this build.".into() },
                auto: false,
                needs_reboot: false,
            });
        }
        _ => {}
    }
    out
}

fn vmnet_binary(loc: &QemuLocator) -> Option<PathBuf> {
    loc.find("socket_vmnet")
        .or_else(|| bundled("qemu/bin/socket_vmnet"))
        .or_else(|| ["/opt/homebrew/opt/socket_vmnet/bin/socket_vmnet", "/usr/local/opt/socket_vmnet/bin/socket_vmnet"].iter().map(PathBuf::from).find(|p| p.is_file()))
}

/// Solve everything that can be done automatically (one permission window).
pub fn fix(host: &HostInfo) -> Result<()> {
    match host.os {
        HostOs::Windows => {
            let script = temp_script("yorvm-setup.ps1", WINDOWS_SETUP)?;
            let tap = bundled(r"drivers\tap-windows.exe").map(|p| p.display().to_string()).unwrap_or_default();
            let usbdk = bundled(r"drivers\UsbDk_x64.msi").map(|p| p.display().to_string()).unwrap_or_default();
            let usbipd = bundled(r"drivers\usbipd-win.msi").map(|p| p.display().to_string()).unwrap_or_default();
            let args = ["-TapInstaller".into(), tap, "-UsbDkMsi".into(), usbdk, "-UsbipdMsi".into(), usbipd];
            match run_elevated(host.os, &script, &args) {
                // 3010: succeeded, restart needed (WHPX); the app reports that itself.
                Err(e) if e.to_string().contains("3010") => Ok(()),
                other => other,
            }
        }
        HostOs::Linux => {
            let script = temp_script("yorvm-setup.sh", LINUX_SETUP)?;
            let args: Vec<String> = wifibridge_source().map(|p| format!("--wifibridge={}", p.display())).into_iter().collect();
            run_elevated(host.os, &script, &args)
        }
        _ => Ok(()),
    }
}

/// Windows: clean up the network bridge after the last bridged VM stopped.
/// `taps` are the names of the TAP adapters of this VM, `phys` the real
/// network cards that were bridged. Asks for a permission window.
pub fn release_windows_bridge(taps: &[String], phys: &[String]) -> Result<()> {
    if taps.is_empty() || phys.is_empty() {
        return Ok(());
    }
    let script = temp_script("yorvm-unbridge.ps1", WINDOWS_UNBRIDGE)?;
    let mut res = Ok(());
    for p in phys {
        let r = run_elevated(HostOs::Windows, &script, &["-Phys".into(), p.clone(), "-Taps".into(), taps.join(";")]);
        if r.is_err() {
            res = r;
        }
    }
    let _ = std::fs::remove_dir_all(script.parent().unwrap_or(&script));
    res
}

/// Make sure bridged networking is ready for this VM card; asks only
/// permission if something really has to be set up.
pub fn ensure_bridge(host: &HostInfo, loc: &QemuLocator, vm_id: &str, nic: usize, value: &str) -> Result<()> {
    match host.os {
        HostOs::Windows => {
            let tap = windows_tap_name(vm_id, nic);
            let check = temp_script("check.ps1", WINDOWS_BRIDGE_CHECK)?;
            let ready = background_cmd("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&check)
                .arg(&tap)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = std::fs::remove_dir_all(check.parent().unwrap_or(&check));
            if ready {
                return Ok(());
            }
            if !tapinstall().exists() {
                fix(host)?;
            }
            let script = temp_script("yorvm-bridge.ps1", WINDOWS_BRIDGE)?;
            run_elevated(host.os, &script, &["-Phys".into(), value.into(), "-Tap".into(), tap])
        }
        HostOs::Linux => {
            let conf = std::fs::read_to_string("/etc/qemu/bridge.conf").unwrap_or_default();
            if !conf.lines().any(|l| l.trim() == "allow all") {
                fix(host)?;
            }
            let target = bridge_target(host.os, vm_id, nic, value);
            if Path::new("/sys/class/net").join(&target).exists() {
                return Ok(());
            }
            if is_wifi(value) {
                // Wifi: no bridge, but the wifi bridge with MAC translation.
                if !wifibridge_ready() {
                    fix(host)?;
                }
                return if wifibridge_ready() {
                    Ok(())
                } else {
                    Err(Error::Invalid("the helper for bridged over wifi could not be set up".into()))
                };
            }
            let script = temp_script("yorvm-bridge.sh", LINUX_BRIDGE)?;
            run_elevated(host.os, &script, &[value.into(), target])
        }
        HostOs::MacOs => {
            if value.starts_with('/') || Path::new(&macos_vmnet_socket(value)).exists() {
                return Ok(());
            }
            let bin = vmnet_binary(loc).ok_or_else(|| Error::Invalid("socket_vmnet is missing in this build of YorVM".into()))?;
            let script = temp_script("yorvm-vmnet.sh", MACOS_VMNET)?;
            run_elevated(host.os, &script, &[bin.display().to_string(), value.into()])?;
            // The service creates the socket a little later.
            for _ in 0..30 {
                if Path::new(&macos_vmnet_socket(value)).exists() {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(Error::Invalid("the bridged service did not start; see Console.app (socket_vmnet)".into()))
        }
        _ => Err(Error::Invalid("bridged networking is not supported on this system".into())),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unbridge_script_destroys_the_bridge_with_a_binding_fallback() {
        assert!(WINDOWS_UNBRIDGE.contains("param([string]$Phys, [string]$Taps)"));
        assert!(WINDOWS_UNBRIDGE.contains("netsh bridge destroy $guid"));
        assert!(WINDOWS_UNBRIDGE.contains("Disable-NetAdapterBinding"));
        // no tasks without a bridge: empty = do nothing
        assert!(release_windows_bridge(&[], &["Wi-Fi".to_string()]).is_ok());
        assert!(release_windows_bridge(&["YorVM x 1".to_string()], &[]).is_ok());
    }

    use super::*;

    #[test]
    fn names_and_targets() {
        assert_eq!(windows_tap_name("ubuntu", 0), "YorVM ubuntu 1");
        assert_eq!(linux_bridge_name("enx001122334455"), "yb-enx001122334");
        assert!(linux_bridge_name("enx001122334455").len() <= 15);
        assert_eq!(bridge_target(HostOs::MacOs, "x", 0, "en0"), "/var/run/yorvm/vmnet.en0.sock");
        assert_eq!(bridge_target(HostOs::MacOs, "x", 0, "/tmp/s.sock"), "/tmp/s.sock");
        assert_eq!(bridge_target(HostOs::Windows, "w", 1, "Wi-Fi"), "YorVM w 2");
    }

    #[test]
    fn quoting() {
        assert_eq!(ps_quote("it's"), "'it''s'");
        assert_eq!(sh_quote("a'b"), r"'a'\''b'");
    }

    /// Really run the Linux script, in a fake root (only paths redirected).
    #[cfg(unix)]
    #[test]
    fn linux_setup_script_is_valid_shell() {
        let st = std::process::Command::new("sh").args(["-n", "-c", LINUX_SETUP]).status().unwrap();
        assert!(st.success());
        let st = std::process::Command::new("sh").args(["-n", "-c", LINUX_BRIDGE]).status().unwrap();
        assert!(st.success());
        let st = std::process::Command::new("sh").args(["-n", "-c", MACOS_VMNET]).status().unwrap();
        assert!(st.success());
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let script = LINUX_SETUP.replace("/etc/", &format!("{}/etc/", root.display()))
            .replace("/usr/lib/qemu/qemu-bridge-helper", &format!("{}/helper", root.display()));
        std::fs::create_dir_all(root.join("etc/udev/rules.d")).unwrap();
        std::fs::write(root.join("helper"), "").unwrap();
        for _ in 0..2 {
            let st = std::process::Command::new("sh").args(["-c", &script, "sh", "configure"]).status().unwrap();
            assert!(st.success());
        }
        let rules = std::fs::read_to_string(root.join("etc/udev/rules.d/70-yorvm.rules")).unwrap();
        assert!(rules.contains(r#"KERNEL=="kvm", TAG+="uaccess""#));
        let conf = std::fs::read_to_string(root.join("etc/qemu/bridge.conf")).unwrap();
        assert_eq!(conf.matches("allow all").count(), 1, "not doubled when run again");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(std::fs::metadata(root.join("helper")).unwrap().permissions().mode() & 0o4000 != 0);
        }
    }

    #[test]
    fn checks_do_not_panic() {
        let host = HostInfo::detect();
        let c = checks(&host, &QemuLocator::default());
        if host.os == HostOs::Linux {
            assert!(c.iter().any(|x| x.key == "kvm"));
        }
    }
}
