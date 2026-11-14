//! De host automatisch klaarzetten: alles waarvoor een gebruiker anders zelf
//! iets moet installeren, aanzetten of instellen.
//!
//! Dezelfde stappen draaien op twee momenten:
//! 1. **Tijdens de installatie** van YorVM (Windows-installer, Linux .deb),
//!    met de beheerdersrechten die de installer toch al heeft.
//! 2. **Vanuit de app** ("Nu regelen"), als iets toch ontbreekt (AppImage,
//!    .dmg, of een stap die mislukte). Dan vraagt het OS één keer toestemming
//!    (UAC op Windows, wachtwoord op macOS/Linux).
//!
//! | OS      | Wat automatisch gebeurt |
//! |---------|-------------------------|
//! | Windows | WHPX (Windows Hypervisor Platform) aanzetten; TAP-driver installeren; per bridged VM een TAP-adapter maken en in een netwerkbrug zetten |
//! | Linux   | KVM- en USB-toegang voor de ingelogde gebruiker; qemu-bridge-helper toestaan; swtpm; netwerkbrug maken voor bridged |
//! | macOS   | socket_vmnet als systeemdienst per netwerkkaart (bridged) |

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Serialize;

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::Arch;
use crate::{Error, Result};

/// Eén controle in de systeemcontrole van de app.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub key: &'static str,
    pub title: String,
    pub ok: bool,
    pub detail: String,
    /// YorVM kan dit zelf oplossen (met één toestemmingsvenster).
    pub auto: bool,
    /// Na het oplossen is een herstart van de computer nodig.
    pub needs_reboot: bool,
}

// ---------------------------------------------------------------------------
// Scripts (ook gebruikt door de installers)
// ---------------------------------------------------------------------------

/// Linux: als root uitvoeren. Ook het postinst-script van het .deb-pakket.
/// Argument `--postinst`: geen apt-get (dpkg houdt dan de lock vast).
pub const LINUX_SETUP: &str = include_str!("../scripts/linux-setup.sh");

/// Linux: netwerkbrug maken met een bekabelde netwerkkaart (NetworkManager).
/// Argumenten: <netwerkkaart> <brugnaam>. Het IP-adres verhuist mee naar de brug.
pub const LINUX_BRIDGE: &str = include_str!("../scripts/linux-bridge.sh");

/// Windows: als beheerder (installer of UAC). Argument 1: pad naar het
/// TAP-installatieprogramma dat met YorVM meegeleverd wordt.
pub const WINDOWS_SETUP: &str = include_str!("../scripts/windows-setup.ps1");

/// Windows: TAP-adapter voor één VM-netwerkkaart maken (als die nog niet
/// bestaat) en in een netwerkbrug zetten met de echte netwerkkaart.
/// `netsh bridge create/add` bestaat sinds Windows 11 22H2 (update sept. 2023).
pub const WINDOWS_BRIDGE: &str = include_str!("../scripts/windows-bridge.ps1");

/// Windows: haalt de TAP-adapters en de echte netwerkkaart weer uit de
/// netwerkbrug. Anders blijft de wifi- of netwerkkaart van de computer
/// overbrugd en kan het NAT-internet van andere VM's verstoord raken.
pub const WINDOWS_UNBRIDGE: &str = include_str!("../scripts/windows-unbridge.ps1");

/// Snelle controle zonder beheerdersrechten: is de bridged-adapter klaar?
const WINDOWS_BRIDGE_CHECK: &str = r#"param([string]$Tap)
$b = Get-NetAdapterBinding -Name $Tap -ComponentID ms_bridge -ErrorAction SilentlyContinue
if ($b -and $b.Enabled) { exit 0 } else { exit 1 }
"#;

/// macOS: socket_vmnet als systeemdienst voor één netwerkkaart (bridged).
/// Argumenten: <socket_vmnet> <netwerkkaart>. Draait als root (via osascript).
pub const MACOS_VMNET: &str = include_str!("../scripts/macos-vmnet.sh");

// ---------------------------------------------------------------------------
// Namen
// ---------------------------------------------------------------------------

/// Naam van de TAP-adapter voor een VM-netwerkkaart op Windows.
pub fn windows_tap_name(vm_id: &str, nic: usize) -> String {
    format!("YorVM {vm_id} {}", nic + 1)
}

/// Linux: brug die YorVM maakt voor een bekabelde netwerkkaart (max. 15 tekens).
pub fn linux_bridge_name(dev: &str) -> String {
    format!("yb-{}", &dev[..dev.len().min(12)])
}

/// macOS: socket van de socket_vmnet-dienst voor een netwerkkaart.
pub fn macos_vmnet_socket(ifname: &str) -> String {
    format!("/var/run/yorvm/vmnet.{ifname}.sock")
}

/// Waar QEMU echt aan moet hangen voor `NetMode::Bridged(value)`.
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

/// Voer een script uit met beheerdersrechten (één toestemmingsvenster).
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
                "do shell script \"{}\" with prompt \"YorVM wil het netwerk voor je virtuele machines instellen.\" with administrator privileges",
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
            "de instelling werd niet uitgevoerd ({status}). Gaf je toestemming in het venster van je systeem?"
        )))
    }
}

/// Voer een (meegeleverd) script uit met beheerdersrechten.
pub fn run_script_elevated(os: HostOs, name: &str, body: &str, args: &[String]) -> Result<()> {
    let script = temp_script(name, body)?;
    run_elevated(os, &script, args)
}

/// Zelf meegeleverde onderdelen naast de app (Windows: naast YorVM.exe,
/// macOS: Contents/Resources).
fn bundled(rel: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join(rel), dir.join("../Resources").join(rel)].into_iter().find(|p| p.exists())
}

// ---------------------------------------------------------------------------
// Bridged via wifi (Linux)
// ---------------------------------------------------------------------------

/// Geïnstalleerd hulpprogramma (met alleen CAP_NET_RAW).
pub fn wifibridge_path() -> PathBuf {
    PathBuf::from("/usr/local/libexec/yorvm/yorvm-wifibridge")
}

/// Meegeleverd hulpprogramma naast YorVM (of naast de CLI tijdens ontwikkeling).
fn wifibridge_source() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("yorvm-wifibridge");
    p.is_file().then_some(p)
}

/// Is een netwerkkaart wifi? (`YORVM_WIFI_IFACES=a,b` dwingt dat af, voor
/// tests en voor wifi-kaarten waarvan de driver zich niet als wifi meldt.)
pub fn is_wifi(iface: &str) -> bool {
    if std::env::var("YORVM_WIFI_IFACES").is_ok_and(|v| v.split(',').any(|x| x.trim() == iface)) {
        return true;
    }
    let p = Path::new("/sys/class/net").join(iface);
    p.join("wireless").exists() || p.join("phy80211").exists()
}

/// Heeft het geïnstalleerde hulpprogramma de juiste versie en het recht CAP_NET_RAW?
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

/// Werkt WHPX echt (feature aan én computer herstart)? Kort een lege QEMU starten.
fn whpx_works(loc: &QemuLocator, host: &HostInfo) -> bool {
    let arch = host.arch.unwrap_or(Arch::X86_64);
    let Ok(bin) = loc.system(arch) else { return false };
    // Niet "-machine none": WHPX op x86 vereist een x86-machine en QEMU
    // crasht dan (0xC0000409). Een gepauzeerde machine (-S) voert niets uit.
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

/// Alle controles voor deze computer.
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
                    (_, true) => "Actief: VM's draaien op volle snelheid.".into(),
                    (true, false) => "Aangezet, maar nog niet actief: herstart je computer.".into(),
                    (false, _) => "Staat uit: VM's draaien dan via trage emulatie.".into(),
                },
                auto: !installed,
                needs_reboot: true,
            });
            // USB: UsbDk (x64) of usbipd-win (ARM64, of x64 zonder UsbDk).
            let dk = crate::usbredir::usbdk_installed();
            let ip = crate::usbip::usbipd_installed();
            let runs = ip && crate::usbip::usbipd_running();
            out.push(Check {
                key: "usb",
                title: "USB-doorgifte".into(),
                ok: dk || runs,
                detail: match (dk, ip, runs) {
                    (true, _, _) => "Klaar (UsbDk): apparaten worden uitgeleend en komen vanzelf terug.".into(),
                    (false, true, true) => "Klaar (usbipd-win): apparaten worden uitgeleend en komen vanzelf terug.".into(),
                    (false, true, false) => "usbipd-win is geïnstalleerd, maar de dienst draait niet: herstart je computer.".into(),
                    _ => "Nog niet geïnstalleerd.".into(),
                },
                auto: !dk && !ip && (bundled(r"drivers\UsbDk_x64.msi").is_some() || bundled(r"drivers\usbipd-win.msi").is_some()),
                needs_reboot: ip && !runs,
            });
            let tap = tapinstall().exists();
            out.push(Check {
                key: "tap",
                title: "Bridged netwerk (TAP-driver)".into(),
                ok: tap,
                detail: if tap { "Geïnstalleerd.".into() } else { "Nog niet geïnstalleerd.".into() },
                auto: !tap && bundled(r"drivers\tap-windows.exe").is_some(),
                needs_reboot: false,
            });
        }
        HostOs::Linux => {
            let q = loc.img().is_ok() && loc.system(host.arch.unwrap_or(Arch::X86_64)).is_ok();
            out.push(Check { key: "qemu", title: "QEMU".into(), ok: q, detail: if q { "Geïnstalleerd.".into() } else { "Ontbreekt: zonder QEMU kan YorVM geen VM's starten.".into() }, auto: !q, needs_reboot: false });
            let kvm = Path::new("/dev/kvm");
            // Zonder /dev/kvm kan YorVM het niet zelf oplossen, maar de gebruiker
            // moet het wel weten (BIOS): dus niet als in orde tonen.
            let kvm_ok = kvm.exists() && writable(kvm);
            out.push(Check {
                key: "kvm",
                title: "Hardwareversnelling (KVM)".into(),
                ok: kvm_ok,
                detail: if !kvm.exists() {
                    "Geen /dev/kvm: zet virtualisatie (VT-x/AMD-V) aan in het BIOS.".into()
                } else if kvm_ok {
                    "Actief.".into()
                } else {
                    "Geen toegang tot /dev/kvm.".into()
                },
                auto: kvm.exists() && !kvm_ok,
                needs_reboot: false,
            });
            let usb = linux_usb_ok();
            out.push(Check { key: "usb", title: "USB-doorgifte".into(), ok: usb, detail: if usb { "Toegestaan.".into() } else { "Nog geen toegang tot USB-apparaten.".into() }, auto: !usb, needs_reboot: false });
            let conf = std::fs::read_to_string("/etc/qemu/bridge.conf").unwrap_or_default();
            let br = conf.lines().any(|l| l.trim() == "allow all");
            out.push(Check { key: "bridge", title: "Bridged netwerk".into(), ok: br, detail: if br { "Toegestaan.".into() } else { "QEMU mag nog geen VM's aan een brug hangen.".into() }, auto: !br, needs_reboot: false });
            let has_wifi = std::fs::read_dir("/sys/class/net")
                .map(|rd| rd.flatten().any(|e| is_wifi(&e.file_name().to_string_lossy())))
                .unwrap_or(false);
            if has_wifi {
                let wb = wifibridge_ready();
                out.push(Check {
                    key: "wifibridge",
                    title: "Bridged netwerk via wifi".into(),
                    ok: wb,
                    detail: if wb { "Klaar.".into() } else { "Hulpprogramma nog niet ingesteld.".into() },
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
                detail: if sw { "Geïnstalleerd (swtpm).".into() } else if tpm { "Klaar (ingebouwde TPM van YorVM).".into() } else { "swtpm ontbreekt (Windows 11 installeert dan via een omweg).".into() },
                auto: !tpm,
                needs_reboot: false,
            });
        }
        HostOs::MacOs => {
            let vmnet = vmnet_binary(loc).is_some();
            out.push(Check {
                key: "vmnet",
                title: "Bridged netwerk (socket_vmnet)".into(),
                ok: vmnet,
                detail: if vmnet { "Klaar: YorVM zet de dienst per netwerkkaart op zodra je bridged kiest.".into() } else { "socket_vmnet ontbreekt in deze build.".into() },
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

/// Los alles op wat automatisch kan (één toestemmingsvenster).
pub fn fix(host: &HostInfo) -> Result<()> {
    match host.os {
        HostOs::Windows => {
            let script = temp_script("yorvm-setup.ps1", WINDOWS_SETUP)?;
            let tap = bundled(r"drivers\tap-windows.exe").map(|p| p.display().to_string()).unwrap_or_default();
            let usbdk = bundled(r"drivers\UsbDk_x64.msi").map(|p| p.display().to_string()).unwrap_or_default();
            let usbipd = bundled(r"drivers\usbipd-win.msi").map(|p| p.display().to_string()).unwrap_or_default();
            let args = ["-TapInstaller".into(), tap, "-UsbDkMsi".into(), usbdk, "-UsbipdMsi".into(), usbipd];
            match run_elevated(host.os, &script, &args) {
                // 3010: gelukt, herstart nodig (WHPX); de app meldt dat zelf.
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

/// Windows: ruim de netwerkbrug op nadat de laatste overbrugde VM stopte.
/// `taps` zijn de namen van de TAP-adapters van deze VM, `phys` de echte
/// netwerkkaarten die overbrugd werden. Vraagt een toestemmingsvenster.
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

/// Zorg dat bridged netwerk voor deze VM-kaart klaar is; vraagt alleen
/// toestemming als er echt iets ingesteld moet worden.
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
                // Wifi: geen brug, maar de wifi-bridge met MAC-vertaling.
                if !wifibridge_ready() {
                    fix(host)?;
                }
                return if wifibridge_ready() {
                    Ok(())
                } else {
                    Err(Error::Invalid("het hulpprogramma voor bridged via wifi kon niet ingesteld worden".into()))
                };
            }
            let script = temp_script("yorvm-bridge.sh", LINUX_BRIDGE)?;
            run_elevated(host.os, &script, &[value.into(), target])
        }
        HostOs::MacOs => {
            if value.starts_with('/') || Path::new(&macos_vmnet_socket(value)).exists() {
                return Ok(());
            }
            let bin = vmnet_binary(loc).ok_or_else(|| Error::Invalid("socket_vmnet ontbreekt in deze build van YorVM".into()))?;
            let script = temp_script("yorvm-vmnet.sh", MACOS_VMNET)?;
            run_elevated(host.os, &script, &[bin.display().to_string(), value.into()])?;
            // De dienst maakt de socket even later aan.
            for _ in 0..30 {
                if Path::new(&macos_vmnet_socket(value)).exists() {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(Error::Invalid("de bridged-dienst startte niet; zie Console.app (socket_vmnet)".into()))
        }
        _ => Err(Error::Invalid("bridged netwerk wordt op dit systeem niet ondersteund".into())),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unbridge_script_destroys_the_bridge_with_a_binding_fallback() {
        assert!(WINDOWS_UNBRIDGE.contains("param([string]$Phys, [string]$Taps)"));
        assert!(WINDOWS_UNBRIDGE.contains("netsh bridge destroy $guid"));
        assert!(WINDOWS_UNBRIDGE.contains("Disable-NetAdapterBinding"));
        // geen taken zonder dat er een brug is: leeg = niets doen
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

    /// Het Linux-script echt uitvoeren, in een nep-root (alleen paden omgebogen).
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
        assert_eq!(conf.matches("allow all").count(), 1, "niet dubbel bij opnieuw uitvoeren");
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
