//! VM configuration: what the user sets and what is stored on disk.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X86_64,
    Aarch64,
    Riscv64,
}

impl Arch {
    pub fn from_rust_arch(s: &str) -> Option<Self> {
        match s {
            "x86_64" => Some(Arch::X86_64),
            "aarch64" => Some(Arch::Aarch64),
            "riscv64" => Some(Arch::Riscv64),
            _ => None,
        }
    }

    /// Name of the QEMU system program, e.g. `qemu-system-x86_64`.
    pub fn qemu_binary(self) -> &'static str {
        match self {
            Arch::X86_64 => "qemu-system-x86_64",
            Arch::Aarch64 => "qemu-system-aarch64",
            Arch::Riscv64 => "qemu-system-riscv64",
        }
    }

    pub fn machine(self) -> &'static str {
        match self {
            Arch::X86_64 => "q35",
            Arch::Aarch64 | Arch::Riscv64 => "virt",
        }
    }

    /// ARM and RISC-V need UEFI firmware to boot from an ISO.
    pub fn needs_uefi(self) -> bool {
        !matches!(self, Arch::X86_64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiskBus {
    /// Fastest; Linux/BSD have the drivers by default.
    Virtio,
    /// Works without extra drivers (e.g. Windows installation).
    Sata,
    /// NVMe SSD: fast and without extra drivers in Windows (also on ARM).
    Nvme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NicModel {
    Virtio,
    E1000,
}

impl NicModel {
    pub fn qemu_name(self) -> &'static str {
        match self {
            NicModel::Virtio => "virtio-net-pci",
            NicModel::E1000 => "e1000",
        }
    }
}

/// What a network card of the VM is connected to.
///
/// In JSON: `"nat"`, `"none"`, `{"yornet": "yornet8"}` or `{"bridged": "br0"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NetMode {
    /// NAT via the QEMU user network: works everywhere, without admin rights.
    #[default]
    Nat,
    /// No network (fully isolated).
    None,
    /// An own virtual network of YorVM (like vmnet in VMware), by id.
    Yornet(String),
    /// Bridged: the VM attaches directly to the network of the host and gets
    /// its own IP from your router. Value = bridge (Linux), TAP adapter (Windows)
    /// or socket_vmnet socket (macOS).
    Bridged(String),
}

/// A USB device of the host that is given to the VM (by vendor/product id,
/// so it goes to the VM again after plugging in again).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    #[serde(default)]
    pub name: String,
}

impl UsbDevice {
    /// QEMU id of the device, e.g. "usb-046d-c52b".
    pub fn qemu_id(&self) -> String {
        format!("usb-{:04x}-{:04x}", self.vendor_id, self.product_id)
    }
}

/// A folder of the host that is visible in the VM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFolder {
    /// Short name (also the name in the VM), e.g. "documents".
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Udp,
}

/// Port on the host that is forwarded to a port in the VM,
/// e.g. host 2222 -> guest 22 for SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForward {
    pub protocol: Protocol,
    pub host_port: u16,
    pub guest_port: u16,
    /// Only reachable from this computer (127.0.0.1) or also from the network.
    #[serde(default)]
    pub expose_to_lan: bool,
}

fn yes() -> bool {
    true
}

fn one_screen() -> u8 {
    1
}

/// Highest number of screens per VM.
pub const MAX_SCREENS: u8 = 4;

/// What an extra screen (2, 3, 4) shows, like on a real PC with several
/// monitors. The agent in the VM sets this (X11: xrandr, GNOME: gdctl).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenMode {
    /// Own desktop, to the right of the previous screen.
    #[default]
    Extend,
    /// The same as screen 1.
    Mirror,
    /// Screen off.
    Off,
}

impl ScreenMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ScreenMode::Extend => "extend",
            ScreenMode::Mirror => "mirror",
            ScreenMode::Off => "off",
        }
    }
}

impl VmConfig {
    /// Number of screens this VM really gets.
    pub fn effective_screens(&self) -> u8 {
        if self.windows_guest { 1 } else { self.screens.clamp(1, MAX_SCREENS) }
    }

    /// Mode of each extra screen (missing = extend).
    pub fn screen_layout(&self) -> Vec<ScreenMode> {
        (0..self.effective_screens().saturating_sub(1) as usize)
            .map(|i| self.screen_modes.get(i).copied().unwrap_or_default())
            .collect()
    }

    /// Line for the agent in the VM: `{"layout":["extend","mirror"]}`.
    pub fn layout_message(&self) -> String {
        let l: Vec<&str> = self.screen_layout().iter().map(|m| m.as_str()).collect();
        serde_json::json!({ "layout": l }).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmConfig {
    pub id: String,
    pub name: String,
    pub arch: Arch,
    pub cpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub disk_bus: DiskBus,
    pub nic: NicModel,
    /// Installation ISO (optional; can go after installation).
    pub iso: Option<PathBuf>,
    /// Path to UEFI firmware; empty = search automatically.
    pub firmware: Option<PathBuf>,
    /// Template the VM was made with (informative only).
    pub template: Option<String>,
    /// Extra QEMU arguments for advanced users.
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// Boot via UEFI (required for ARM/RISC-V, optional for x86).
    #[serde(default)]
    pub uefi: bool,
    /// Secure Boot (only x86 + UEFI). Needed for Windows 11.
    #[serde(default)]
    pub secure_boot: bool,
    /// Virtual TPM 2.0 (via swtpm). Needed for Windows 11.
    #[serde(default)]
    pub tpm: bool,
    #[serde(default)]
    pub network: NetMode,
    #[serde(default)]
    pub port_forwards: Vec<PortForward>,
    /// Shared clipboard (requires spice-vdagent in the guest).
    #[serde(default = "yes")]
    pub clipboard: bool,
    /// Number of screens (1 to 4). Only Linux guests: the Windows driver in the
    /// guest (viogpudo) knows only one screen, so there it stays 1.
    #[serde(default = "one_screen")]
    pub screens: u8,
    /// Per extra screen (index 0 = screen 2): extend, duplicate or off.
    #[serde(default)]
    pub screen_modes: Vec<ScreenMode>,
    /// Linked clone: id of the VM this clone was made from (informative).
    #[serde(default)]
    pub cloned_from: Option<String>,
    /// Free notes of the user.
    #[serde(default)]
    pub notes: String,
    /// Windows as guest. On ARM Windows needs a simple framebuffer
    /// (ramfb) to show an image during startup.
    #[serde(default)]
    pub windows_guest: bool,
    /// Extra network cards (card 2, 3, ...). Card 1 is `network`.
    #[serde(default)]
    pub extra_nics: Vec<NetMode>,
    /// USB devices that are given to the VM at start.
    #[serde(default)]
    pub usb_devices: Vec<UsbDevice>,
    /// PCI devices (VFIO) that are given to the VM at start. Only Linux host.
    #[serde(default)]
    pub pci_devices: Vec<crate::pci::PciDevice>,
    /// Gedeelde mappen.
    #[serde(default)]
    pub shares: Vec<SharedFolder>,
    /// Geluidskaart (uitvoer en microfoon).
    #[serde(default)]
    pub sound: bool,
    /// Let the screen resolution of the VM scale with the window.
    #[serde(default = "yes")]
    pub auto_resize: bool,
    /// Disk encrypted (qcow2 + LUKS, AES-256). The password is never stored.
    #[serde(default)]
    pub encrypted: bool,
    /// An automatic installation is ready for the next start from the ISO.
    #[serde(default)]
    pub unattended_pending: bool,
    /// Compatible processor (x86: Nehalem instead of "max"/"host"). For guests that
    /// crash with the full set of processor functions, e.g. pfSense/FreeBSD (ZFS, GP fault).
    #[serde(default)]
    pub cpu_compat: bool,
    /// Attach the YorVM station (USB disk with helper files) to the VM. To turn off
    /// for guests that are bothered by it (e.g. pfSense/FreeBSD hangs on the USB disk).
    #[serde(default = "yes")]
    pub guest_station: bool,
    /// Exchange folder: files you drag onto the VM window end up there,
    /// and the VM sees the folder as the shared folder "Exchange".
    #[serde(default)]
    pub exchange: bool,
}

impl VmConfig {
    pub fn uses_uefi(&self) -> bool {
        self.uefi || self.arch.needs_uefi()
    }

    /// All network cards, card 1 first.
    pub fn nics(&self) -> Vec<&NetMode> {
        std::iter::once(&self.network).chain(self.extra_nics.iter()).collect()
    }

    /// Fixed, unique MAC address per VM and card. Needed as soon as VMs share a network
    /// (otherwise QEMU gives every VM the same address). Derived from the id, so
    /// stable across restarts (same IP via DHCP); a clone gets a new one.
    pub fn mac(&self, index: usize) -> String {
        // FNV-1a: stabiel over Rust-versies heen (in tegenstelling tot DefaultHasher).
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.id.bytes().chain([0xff, index as u8]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let b = h.to_be_bytes();
        format!("52:54:00:{:02x}:{:02x}:{:02x}", b[5], b[6], b[7])
    }
}

impl VmConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("name must not be empty".into());
        }
        if self.cpus == 0 || self.cpus > 256 {
            return Err("number of CPUs must be between 1 and 256".into());
        }
        if self.memory_mb < 128 {
            return Err("minstens 128 MB geheugen nodig".into());
        }
        if self.disk_gb == 0 {
            return Err("disk must be at least 1 GB".into());
        }
        if self.secure_boot && (self.arch != Arch::X86_64 || !self.uses_uefi()) {
            return Err("Secure Boot requires x86_64 with UEFI".into());
        }
        let mut seen = std::collections::HashSet::new();
        for pf in &self.port_forwards {
            if pf.host_port == 0 || pf.guest_port == 0 {
                return Err("poortnummers moeten tussen 1 en 65535 liggen".into());
            }
            if !seen.insert((pf.protocol, pf.host_port)) {
                return Err(format!("host port {} is used twice", pf.host_port));
            }
        }
        if self.network != NetMode::Nat && !self.port_forwards.is_empty() {
            return Err("port forwarding works on card 1 with NAT; with a YorNet you set it up on the network itself".into());
        }
        if self.extra_nics.len() > 7 {
            return Err("maximaal 8 netwerkkaarten".into());
        }
        for n in self.nics() {
            match n {
                NetMode::Yornet(id) | NetMode::Bridged(id) if id.trim().is_empty() => {
                    return Err("choose a network for every network card".into());
                }
                _ => {}
            }
        }
        let mut names = std::collections::HashSet::new();
        for sf in &self.shares {
            let ok = !sf.name.is_empty()
                && sf.name.len() <= 31
                && sf.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if !ok {
                return Err(format!("invalid name for shared folder '{}': use letters, digits, - and _ (max. 31)", sf.name));
            }
            if !names.insert(sf.name.to_lowercase()) {
                return Err(format!("shared folder '{}' already exists", sf.name));
            }
            if sf.path.as_os_str().is_empty() {
                return Err(format!("choose a folder for '{}'", sf.name));
            }
        }
        if self.extra_args.iter().any(|a| a == "-qmp" || a == "-vnc") {
            return Err("-qmp en -vnc worden door YorVM zelf beheerd".into());
        }
        if self.arch != Arch::X86_64 && self.disk_bus == DiskBus::Sata {
            return Err("SATA is only available for x86_64; use virtio".into());
        }
        Ok(())
    }
}

/// Makes a safe folder id from a name: "My Ubuntu!" -> "my-ubuntu".
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-').to_string();
    if trimmed.is_empty() { "vm".into() } else { trimmed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_layout_defaults_to_extend() {
        let mut vm = crate::templates::find("linux-x86").unwrap().instantiate("x");
        vm.screens = 3;
        vm.screen_modes = vec![ScreenMode::Mirror];
        assert_eq!(vm.screen_layout(), vec![ScreenMode::Mirror, ScreenMode::Extend]);
        assert_eq!(vm.layout_message(), r#"{"layout":["mirror","extend"]}"#);
        vm.windows_guest = true;
        assert!(vm.screen_layout().is_empty());
        let old: VmConfig = serde_json::from_str(&serde_json::to_string(&vm).unwrap().replace(r#""screen_modes":["mirror"],"#, "")).unwrap();
        assert!(old.screen_modes.is_empty(), "old vm.json without the field keeps working");
    }

    #[test]
    fn macs_are_stable_and_unique() {
        let a = crate::templates::find("linux-x86").unwrap().instantiate("A");
        let mut b = a.clone();
        b.id = "b".into();
        assert_eq!(a.mac(0), a.mac(0));
        assert_ne!(a.mac(0), a.mac(1));
        assert_ne!(a.mac(0), b.mac(0));
        assert!(a.mac(0).starts_with("52:54:00:"));
    }

    #[test]
    fn netmode_json_is_backwards_compatible() {
        assert_eq!(serde_json::from_str::<NetMode>("\"nat\"").unwrap(), NetMode::Nat);
        assert_eq!(serde_json::to_string(&NetMode::Yornet("yornet8".into())).unwrap(), r#"{"yornet":"yornet8"}"#);
        // Old vm.json without new fields keeps loading.
        let mut v = serde_json::to_value(crate::templates::find("linux-x86").unwrap().instantiate("x")).unwrap();
        for k in ["extra_nics", "usb_devices", "shares", "sound", "auto_resize", "encrypted", "unattended_pending", "exchange", "guest_station", "cpu_compat"] {
            v.as_object_mut().unwrap().remove(k);
        }
        let vm: VmConfig = serde_json::from_value(v).unwrap();
        assert!(vm.auto_resize && !vm.sound && vm.shares.is_empty() && vm.guest_station && !vm.cpu_compat);
    }

    #[test]
    fn slug() {
        assert_eq!(slugify("Mijn Ubuntu 24.04!"), "mijn-ubuntu-24-04");
        assert_eq!(slugify("***"), "vm");
    }
}
