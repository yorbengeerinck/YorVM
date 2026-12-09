//! What the host offers to VMs: USB devices, sound, bridged networks and
//! what the QEMU build supports. Different per operating system; the app
//! therefore always shows what is still needed when something (still) cannot work.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::Arch;

/// A USB device that is connected to the host now.
#[derive(Debug, Clone, Serialize)]
pub struct HostUsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
}

/// Connected USB devices (without hubs).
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
                (None, None) => "Unknown device".to_string(),
            };
            HostUsbDevice { vendor_id: d.vendor_id(), product_id: d.product_id(), name: name.trim().to_string() }
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.vendor_id == b.vendor_id && a.product_id == b.product_id);
    out
}

/// Explanation of USB passthrough on this platform.
pub fn usb_help(os: HostOs) -> &'static str {
    match os {
        HostOs::Windows => "Windows: the device is lent to the VM temporarily and comes back by itself afterwards, without another driver. On Windows with an ARM processor, Windows asks permission once per kind of device. It is better not to pass on the host's own keyboard and mouse.",
        HostOs::MacOs => "macOS: devices that macOS uses itself (USB sticks, keyboards) cannot simply be passed on. Eject a USB stick in Finder first.",
        HostOs::Linux => "Linux: your user needs write rights on /dev/bus/usb. Usually: a udev rule, or your user in the 'plugdev' group.",
        _ => "USB passthrough may not be available on this system.",
    }
}

/// Output of `qemu -X help`, remembered per binary + question: starting QEMU
/// already takes half a second on Windows (virus scanner), and that used to
/// add up several times per VM start.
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

/// Does this QEMU support a device (e.g. "usb-host")?
pub fn supports_device(loc: &QemuLocator, arch: Arch, name: &str) -> bool {
    qemu_help(loc, arch, &["-device", "help"]).contains(&format!("name \"{name}\""))
}

/// Shared folders via virtio-9p: QEMU on Linux and macOS, not on Windows.
pub fn supports_virtfs(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> bool {
    host.os != HostOs::Windows && supports_device(loc, arch, "virtio-9p-pci")
}

/// Choose the QEMU audio backend that fits the host (or `None`).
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

/// A network of the host that a VM can attach to bridged.
#[derive(Debug, Clone, Serialize)]
pub struct BridgeOption {
    /// Value for `NetMode::Bridged` (bridge, TAP name or socket path).
    pub value: String,
    pub label: String,
    /// Ready to use (otherwise: see `help`).
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeInfo {
    pub options: Vec<BridgeOption>,
    /// What is needed (once), with ready-made steps.
    pub help: String,
}

/// Network cards a VM can attach to bridged. YorVM handles the rest
/// itself (TAP adapter + bridge on Windows, bridge on Linux, socket_vmnet on macOS);
/// the OS asks for permission at most once for that.
pub fn bridges(host: &HostInfo) -> BridgeInfo {
    match host.os {
        HostOs::Linux => linux_bridges(),
        HostOs::Windows => windows_adapters(),
        HostOs::MacOs => macos_interfaces(),
        _ => BridgeInfo { options: vec![], help: "Bridged networks are not available on this system.".into() },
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
                label: if wifi { format!("Wifi {n} (via MAC translation, IPv4 only)") } else { format!("Cable {n}") },
                ready: true,
            });
        }
    }
    BridgeInfo {
        options,
        help: "Choose your network card: YorVM handles the rest itself (your password once). Cable: via a network bridge. Wifi: via MAC translation, like VMware (IPv4 only; your computer itself cannot reach the VM directly, other devices can).".into(),
    }
}

/// `allow` rules from bridge.conf (including `include` files).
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
    // getmac gives per adapter: connection name, adapter, MAC, transport.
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
                    format!("{conn} ({adapter}), wifi: bridging does not work with every driver")
                } else {
                    format!("{conn} ({adapter})")
                },
                ready: true,
            })
        })
        .collect();
    BridgeInfo {
        options,
        help: "Choose your network card: YorVM creates a TAP adapter itself and puts it in a network bridge with your network card (permission once). Requires Windows 11 22H2 or newer. Your network drops for a few seconds in the process. Windows only bridges a wifi card if the driver allows it; if that fails, choose NAT or a YorNet, or connect a network cable (a USB network adapter also works).".into(),
    }
}

/// Recognises a wifi card by the name of the connection or the adapter (lowercase).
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
        help: "Choose your network card: YorVM sets up the bridged service itself (your password once).".into(),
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
        assert!(!supports_device(&loc, Arch::X86_64, "does-not-exist"));
    }
}
