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
        HostOs::Windows => "Windows: het apparaat wordt tijdelijk aan de VM uitgeleend en komt daarna vanzelf terug, zonder andere driver. Op Windows met ARM-processor vraagt Windows één keer per soort apparaat toestemming. Toetsenbord en muis van de host zelf kun je beter niet doorgeven.",
        HostOs::MacOs => "macOS: apparaten die macOS zelf gebruikt (USB-sticks, toetsenborden) kunnen niet zomaar doorgegeven worden. Werp een USB-stick eerst uit in Finder.",
        HostOs::Linux => "Linux: je gebruiker heeft schrijfrechten op /dev/bus/usb nodig. Meestal: een udev-regel, of je gebruiker in de groep 'plugdev'.",
        _ => "USB-doorgifte is op dit systeem mogelijk niet beschikbaar.",
    }
}

/// Uitvoer van `qemu -X help`, onthouden per binary + vraag: QEMU starten kost
/// op Windows al snel een halve seconde (virusscanner), en dat telde vroeger
/// bij elke VM-start meerdere keren op.
pub(crate) fn qemu_help(loc: &QemuLocator, arch: Arch, args: &[&str]) -> String {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(std::path::PathBuf, String), String>>> = OnceLock::new();
    let Ok(bin) = loc.system(arch) else { return String::new() };
    let key = (bin.clone(), args.join(" "));
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().unwrap().get(&key) {
        return v.clone();
    }
    let out = background_cmd(&bin)
        .args(args)
        .output()
        .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
        .unwrap_or_default();
    if !out.is_empty() {
        cache.lock().unwrap().insert(key, out.clone());
    }
    out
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

/// Netwerkkaarten waar een VM bridged aan kan hangen. YorVM regelt de rest
/// zelf (TAP-adapter + brug op Windows, brug op Linux, socket_vmnet op macOS);
/// het OS vraagt daarvoor hooguit één keer toestemming.
pub fn bridges(host: &HostInfo) -> BridgeInfo {
    match host.os {
        HostOs::Linux => linux_bridges(),
        HostOs::Windows => windows_adapters(),
        HostOs::MacOs => macos_interfaces(),
        _ => BridgeInfo { options: vec![], help: "Bridged netwerken zijn op dit systeem niet beschikbaar.".into() },
    }
}

fn linux_bridges() -> BridgeInfo {
    let net = Path::new("/sys/class/net");
    let mut options = Vec::new();
    let mut names: Vec<String> = std::fs::read_dir(net)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    for n in &names {
        let p = net.join(n);
        if p.join("bridge").is_dir() {
            options.push(BridgeOption { value: n.clone(), label: format!("Brug {n}"), ready: true });
        } else if p.join("device").exists() && !p.join("brport").exists() {
            let wifi = crate::hostsetup::is_wifi(n);
            options.push(BridgeOption {
                value: n.clone(),
                label: if wifi { format!("Wifi {n} (via MAC-vertaling, alleen IPv4)") } else { format!("Kabel {n}") },
                ready: true,
            });
        }
    }
    BridgeInfo {
        options,
        help: "Kies je netwerkkaart: YorVM regelt de rest zelf (één keer je wachtwoord). Kabel: via een netwerkbrug. Wifi: via MAC-vertaling, zoals VMware (alleen IPv4; je computer zelf bereikt de VM dan niet rechtstreeks, andere toestellen wel).".into(),
    }
}

/// `allow`-regels uit bridge.conf (inclusief `include`-bestanden).
#[cfg_attr(not(test), allow(dead_code))]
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

fn windows_adapters() -> BridgeInfo {
    // getmac geeft per adapter: verbindingsnaam, adapter, MAC, transport.
    let out = background_cmd("getmac").args(["/v", "/fo", "csv", "/nh"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    const VIRTUAL: [&str; 12] = ["tap", "virtual", "vethernet", "loopback", "bluetooth", "vpn", "wan miniport", "hyper-v", "yorvm", "bridge", "brug", "multiplexor"];
    let options = text
        .lines()
        .filter_map(|l| {
            let cols: Vec<&str> = l.split("\",\"").map(|c| c.trim_matches('"')).collect();
            let (conn, adapter) = (*cols.first()?, *cols.get(1)?);
            let low = format!("{conn} {adapter}").to_lowercase();
            (!VIRTUAL.iter().any(|v| low.contains(v)) && !conn.starts_with("YorVM ")).then(|| BridgeOption {
                value: conn.to_string(),
                label: if is_wifi_adapter_name(&low) {
                    format!("{conn} ({adapter}), wifi: overbruggen lukt niet met elke driver")
                } else {
                    format!("{conn} ({adapter})")
                },
                ready: true,
            })
        })
        .collect();
    BridgeInfo {
        options,
        help: "Kies je netwerkkaart: YorVM maakt zelf een TAP-adapter en zet die met je netwerkkaart in een netwerkbrug (één keer toestemming). Vereist Windows 11 22H2 of nieuwer. Je netwerk valt daarbij enkele seconden weg. Een wifi-kaart overbruggen ondersteunt Windows alleen als de driver dat toelaat; lukt het niet, kies dan NAT of een YorNet, of sluit een netwerkkabel aan (ook een USB-netwerkadapter werkt).".into(),
    }
}

/// Herkent een wifi-kaart aan de naam van de verbinding of de adapter (kleine letters).
fn is_wifi_adapter_name(low: &str) -> bool {
    ["wi-fi", "wifi", "wireless", "wlan", "802.11"].iter().any(|k| low.contains(k))
}

fn macos_interfaces() -> BridgeInfo {
    // "Hardware Port: Wi-Fi" / "Device: en0"
    let text = background_cmd("networksetup").arg("-listallhardwareports").output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut options = Vec::new();
    let mut port = String::new();
    for l in text.lines() {
        if let Some(p) = l.strip_prefix("Hardware Port: ") {
            port = p.trim().to_string();
        } else if let Some(d) = l.strip_prefix("Device: ") {
            let d = d.trim();
            if d.starts_with("en") && !port.to_lowercase().contains("thunderbolt bridge") {
                options.push(BridgeOption { value: d.to_string(), label: format!("{port} ({d})"), ready: true });
            }
        }
    }
    BridgeInfo {
        options,
        help: "Kies je netwerkkaart: YorVM zet zelf de bridged-dienst op (één keer je wachtwoord).".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_adapter_names() {
        assert!(is_wifi_adapter_name("wi-fi rz616 wi-fi 6e 160mhz"));
        assert!(is_wifi_adapter_name("wlan intel(r) wireless-ac 9560"));
        assert!(!is_wifi_adapter_name("ethernet realtek pcie gbe family controller"));
    }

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
