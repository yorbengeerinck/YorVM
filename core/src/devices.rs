//! Wat de host aanbiedt aan VM's: USB-apparaten, geluid, bridged netwerken en
//! wat de QEMU-build ondersteunt. Per besturingssysteem verschillend; de app
//! toont daarom altijd wat er nog nodig is als iets (nog) niet kan.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::Arch;

/// Een USB-apparaat dat nu op de host aangesloten is.
#[derive(Debug, Clone, Serialize)]
pub struct HostUsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
}

/// Aangesloten USB-apparaten (zonder hubs).
pub fn usb_devices() -> Vec<HostUsbDevice> {
    use nusb::MaybeFuture;
    let Ok(list) = nusb::list_devices().wait() else { return vec![] };
    let mut out: Vec<HostUsbDevice> = list
        .filter(|d| d.class() != 0x09) // hubs
        .map(|d| {
            let name = match (d.manufacturer_string(), d.product_string()) {
                (Some(m), Some(p)) if !p.starts_with(m) => format!("{m} {p}"),
                (_, Some(p)) => p.to_string(),
                (Some(m), None) => m.to_string(),
                (None, None) => "Onbekend apparaat".to_string(),
            };
            HostUsbDevice { vendor_id: d.vendor_id(), product_id: d.product_id(), name: name.trim().to_string() }
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.vendor_id == b.vendor_id && a.product_id == b.product_id);
    out
}

/// Uitleg bij USB-doorgifte op dit platform.
pub fn usb_help(os: HostOs) -> &'static str {
    match os {
        HostOs::Windows => "Windows: het apparaat moet de WinUSB-driver gebruiken om het aan een VM te geven. Installeer die eenmalig met Zadig (zadig.akeo.ie) voor dat apparaat. Toetsenbord en muis van de host zelf kun je beter niet doorgeven.",
        HostOs::MacOs => "macOS: apparaten die macOS zelf gebruikt (USB-sticks, toetsenborden) kunnen niet zomaar doorgegeven worden. Werp een USB-stick eerst uit in Finder.",
        HostOs::Linux => "Linux: je gebruiker heeft schrijfrechten op /dev/bus/usb nodig. Meestal: een udev-regel, of je gebruiker in de groep 'plugdev'.",
        _ => "USB-doorgifte is op dit systeem mogelijk niet beschikbaar.",
    }
}

fn qemu_help(loc: &QemuLocator, arch: Arch, args: &[&str]) -> String {
    let Ok(bin) = loc.system(arch) else { return String::new() };
    background_cmd(bin)
        .args(args)
        .output()
        .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
        .unwrap_or_default()
}

/// Ondersteunt deze QEMU een apparaat (b.v. "usb-host")?
pub fn supports_device(loc: &QemuLocator, arch: Arch, name: &str) -> bool {
    qemu_help(loc, arch, &["-device", "help"]).contains(&format!("name \"{name}\""))
}

/// Gedeelde mappen via virtio-9p: QEMU op Linux en macOS, niet op Windows.
pub fn supports_virtfs(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> bool {
    host.os != HostOs::Windows && supports_device(loc, arch, "virtio-9p-pci")
}

/// Kies de audio-backend van QEMU die past bij de host (of `None`).
pub fn audio_backend(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> Option<String> {
    let help = qemu_help(loc, arch, &["-audiodev", "help"]);
    let has = |n: &str| help.lines().any(|l| l.trim() == n);
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let candidates: Vec<&str> = match host.os {
        HostOs::Windows => vec!["dsound", "sdl"],
        HostOs::MacOs => vec!["coreaudio"],
        _ => {
            let mut c = Vec::new();
            if let Some(r) = &runtime {
                if r.join("pipewire-0").exists() {
                    c.push("pipewire");
                }
                if r.join("pulse/native").exists() {
                    c.push("pa");
                }
            }
            if Path::new("/dev/snd").is_dir() {
                c.push("alsa");
            }
            c
        }
    };
    candidates.into_iter().find(|c| has(c)).map(String::from)
}

/// Een netwerk van de host waar een VM bridged aan kan hangen.
#[derive(Debug, Clone, Serialize)]
pub struct BridgeOption {
    /// Waarde voor `NetMode::Bridged` (brug, TAP-naam of socket-pad).
    pub value: String,
    pub label: String,
    /// Klaar voor gebruik (anders: zie `help`).
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeInfo {
    pub options: Vec<BridgeOption>,
    /// Wat er (eenmalig) nodig is, met kant-en-klare stappen.
    pub help: String,
}

/// Mogelijkheden voor bridged netwerken op deze host.
///
/// Bridged netwerken hebben op elk OS eenmalig beheerdersrechten nodig (daar
/// kan geen enkele hypervisor omheen; VMware en VirtualBox installeren er een
/// kernel-driver voor). YorVM toont precies wat er nodig is.
pub fn bridges(host: &HostInfo) -> BridgeInfo {
    match host.os {
        HostOs::Linux => linux_bridges(),
        HostOs::Windows => windows_taps(),
        HostOs::MacOs => macos_vmnet(),
        _ => BridgeInfo { options: vec![], help: "Bridged netwerken zijn op dit systeem niet beschikbaar.".into() },
    }
}

fn linux_bridges() -> BridgeInfo {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().join("bridge").is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let helper = ["/usr/lib/qemu/qemu-bridge-helper", "/usr/libexec/qemu-bridge-helper", "/usr/lib/qemu-bridge-helper", "/usr/local/libexec/qemu-bridge-helper"]
        .iter()
        .map(Path::new)
        .find(|p| p.is_file());
    let helper_ok = helper.is_some_and(|p| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).map(|m| m.permissions().mode() & 0o4000 != 0).unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            let _ = p;
            false
        }
    });
    let allowed = bridge_conf_allows(Path::new("/etc/qemu/bridge.conf"), 0);
    let options = names
        .iter()
        .map(|n| BridgeOption {
            value: n.clone(),
            label: n.clone(),
            ready: helper_ok && (allowed.iter().any(|a| a == "all" || a == n)),
        })
        .collect();
    let example = names.first().cloned().unwrap_or_else(|| "br0".into());
    let mut help = String::new();
    if names.is_empty() {
        help.push_str("Er is nog geen netwerkbrug. Maak er eenmalig een (vervang eth0 door je netwerkkaart):\n  sudo nmcli con add type bridge ifname br0 con-name br0\n  sudo nmcli con add type bridge-slave ifname eth0 master br0\n  sudo nmcli con up br0\n(Wifi-kaarten kunnen meestal niet in een brug; gebruik dan een kabel of NAT.)\n");
    }
    if !helper_ok || !allowed.iter().any(|a| a == "all" || *a == example) {
        help.push_str(&format!(
            "Geef QEMU eenmalig toestemming voor de brug:\n  sudo mkdir -p /etc/qemu && echo 'allow {example}' | sudo tee -a /etc/qemu/bridge.conf\n  sudo chmod u+s {}\n",
            helper.map(|p| p.display().to_string()).unwrap_or_else(|| "/usr/lib/qemu/qemu-bridge-helper".into())
        ));
    }
    BridgeInfo { options, help }
}

/// `allow`-regels uit bridge.conf (inclusief `include`-bestanden).
fn bridge_conf_allows(path: &Path, depth: u8) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some("allow"), Some(n)) => out.push(n.to_string()),
            (Some("include"), Some(f)) if depth < 4 => out.extend(bridge_conf_allows(Path::new(f), depth + 1)),
            _ => {}
        }
    }
    out
}

fn windows_taps() -> BridgeInfo {
    // getmac geeft per adapter: verbindingsnaam, adapter, MAC, transport.
    let out = background_cmd("getmac").args(["/v", "/fo", "csv", "/nh"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let options: Vec<BridgeOption> = text
        .lines()
        .filter_map(|l| {
            let cols: Vec<&str> = l.split("\",\"").map(|c| c.trim_matches('"')).collect();
            let (conn, adapter) = (cols.first()?, cols.get(1)?);
            adapter.to_lowercase().contains("tap").then(|| BridgeOption {
                value: conn.to_string(),
                label: format!("{conn} ({adapter})"),
                ready: true,
            })
        })
        .collect();
    let help = if options.is_empty() {
        "Windows heeft een TAP-adapter nodig (eenmalig, met beheerdersrechten):\n1. Installeer de TAP-driver van OpenVPN (tap-windows6, gratis).\n2. Open 'Netwerkverbindingen' (ncpa.cpl), selecteer de TAP-adapter én je wifi/ethernet, rechtsklik → 'Verbindingen overbruggen'.\n3. Kies de TAP-adapter hier. Elke VM met bridged netwerk heeft een eigen TAP-adapter nodig.".into()
    } else {
        "Zorg dat de TAP-adapter overbrugd is met je wifi/ethernet ('Netwerkverbindingen' → beide selecteren → 'Verbindingen overbruggen'). Elke VM heeft een eigen TAP-adapter nodig.".into()
    };
    BridgeInfo { options, help }
}

fn macos_vmnet() -> BridgeInfo {
    let mut options = Vec::new();
    for dir in ["/opt/homebrew/var/run", "/usr/local/var/run", "/var/run"] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("socket_vmnet") && !name.ends_with(".pid") {
                let kind = if name.contains("bridged") { "bridged" } else { "gedeeld (NAT via macOS)" };
                options.push(BridgeOption {
                    value: e.path().display().to_string(),
                    label: format!("{name} ({kind})"),
                    ready: true,
                });
            }
        }
    }
    let help = "macOS staat bridged netwerken alleen toe via een dienst met beheerdersrechten. Eenmalig:\n  brew install socket_vmnet\n  sudo brew services start socket_vmnet\nVoor bridged naar wifi/ethernet (en0):\n  sudo /opt/homebrew/opt/socket_vmnet/bin/socket_vmnet --vmnet-mode=bridged --vmnet-interface=en0 /opt/homebrew/var/run/socket_vmnet.bridged.en0\nDaarna verschijnt de socket hier.".into();
    BridgeInfo { options, help }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_conf_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let inc = dir.path().join("extra.conf");
        std::fs::write(&inc, "allow br1\n").unwrap();
        let main = dir.path().join("bridge.conf");
        std::fs::write(&main, format!("# test\nallow br0\ninclude {}\n", inc.display())).unwrap();
        assert_eq!(bridge_conf_allows(&main, 0), vec!["br0", "br1"]);
    }

    #[test]
    fn listing_does_not_panic() {
        let _ = usb_devices();
        let _ = bridges(&HostInfo::detect());
    }

    #[test]
    fn qemu_capabilities() {
        let loc = QemuLocator::default();
        if loc.system(Arch::X86_64).is_err() {
            return;
        }
        assert!(supports_device(&loc, Arch::X86_64, "qemu-xhci"));
        assert!(!supports_device(&loc, Arch::X86_64, "bestaat-niet"));
    }
}
