//! VM-configuratie: wat de gebruiker instelt en wat op schijf bewaard wordt.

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

    /// Naam van het QEMU-systeemprogramma, b.v. `qemu-system-x86_64`.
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

    /// ARM en RISC-V hebben UEFI-firmware nodig om van een ISO te booten.
    pub fn needs_uefi(self) -> bool {
        !matches!(self, Arch::X86_64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiskBus {
    /// Snelst; Linux/BSD hebben de drivers standaard.
    Virtio,
    /// Werkt zonder extra drivers (b.v. Windows-installatie).
    Sata,
    /// NVMe-SSD: snel én zonder extra drivers in Windows (ook op ARM).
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

/// Waarop een netwerkkaart van de VM is aangesloten.
///
/// In JSON: `"nat"`, `"none"`, `{"yornet": "yornet8"}` of `{"bridged": "br0"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NetMode {
    /// NAT via QEMU user-netwerk: werkt overal, zonder admin-rechten.
    #[default]
    Nat,
    /// Geen netwerk (volledig geïsoleerd).
    None,
    /// Een eigen virtueel netwerk van YorVM (zoals vmnet bij VMware), op id.
    Yornet(String),
    /// Bridged: de VM hangt rechtstreeks aan het netwerk van de host en krijgt
    /// een eigen IP van je router. Waarde = brug (Linux), TAP-adapter (Windows)
    /// of socket_vmnet-socket (macOS).
    Bridged(String),
}

/// Een USB-apparaat van de host dat aan de VM gegeven wordt (op vendor/product-id,
/// zodat het ook na opnieuw insteken weer naar de VM gaat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    #[serde(default)]
    pub name: String,
}

impl UsbDevice {
    /// QEMU-id van het apparaat, b.v. "usb-046d-c52b".
    pub fn qemu_id(&self) -> String {
        format!("usb-{:04x}-{:04x}", self.vendor_id, self.product_id)
    }
}

/// Een map van de host die in de VM zichtbaar is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFolder {
    /// Korte naam (ook de naam in de VM), b.v. "documenten".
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

/// Poort op de host die doorgestuurd wordt naar een poort in de VM,
/// b.v. host 2222 -> guest 22 voor SSH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForward {
    pub protocol: Protocol,
    pub host_port: u16,
    pub guest_port: u16,
    /// Alleen bereikbaar vanaf deze computer (127.0.0.1) of ook vanaf het netwerk.
    #[serde(default)]
    pub expose_to_lan: bool,
}

fn yes() -> bool {
    true
}

fn one_screen() -> u8 {
    1
}

/// Hoogste aantal schermen per VM.
pub const MAX_SCREENS: u8 = 4;

/// Wat een extra scherm (2, 3, 4) toont, zoals bij een echte pc met meerdere
/// monitors. De agent in de VM stelt dit in (X11: xrandr, GNOME: gdctl).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenMode {
    /// Eigen bureaublad, rechts van het vorige scherm.
    #[default]
    Extend,
    /// Hetzelfde als scherm 1.
    Mirror,
    /// Scherm uit.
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
    /// Aantal schermen dat deze VM echt krijgt.
    pub fn effective_screens(&self) -> u8 {
        if self.windows_guest { 1 } else { self.screens.clamp(1, MAX_SCREENS) }
    }

    /// Modus van elk extra scherm (ontbrekend = uitbreiden).
    pub fn screen_layout(&self) -> Vec<ScreenMode> {
        (0..self.effective_screens().saturating_sub(1) as usize)
            .map(|i| self.screen_modes.get(i).copied().unwrap_or_default())
            .collect()
    }

    /// Regel voor de agent in de VM: `{"layout":["extend","mirror"]}`.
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
    /// Installatie-ISO (optioneel; na installatie kan die weg).
    pub iso: Option<PathBuf>,
    /// Pad naar UEFI-firmware; leeg = automatisch zoeken.
    pub firmware: Option<PathBuf>,
    /// Template waarmee de VM gemaakt is (alleen informatief).
    pub template: Option<String>,
    /// Extra QEMU-argumenten voor gevorderde gebruikers.
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// Opstarten via UEFI (verplicht voor ARM/RISC-V, optioneel voor x86).
    #[serde(default)]
    pub uefi: bool,
    /// Secure Boot (alleen x86 + UEFI). Nodig voor Windows 11.
    #[serde(default)]
    pub secure_boot: bool,
    /// Virtuele TPM 2.0 (via swtpm). Nodig voor Windows 11.
    #[serde(default)]
    pub tpm: bool,
    #[serde(default)]
    pub network: NetMode,
    #[serde(default)]
    pub port_forwards: Vec<PortForward>,
    /// Gedeeld klembord (vereist spice-vdagent in de guest).
    #[serde(default = "yes")]
    pub clipboard: bool,
    /// Aantal schermen (1 tot 4). Alleen Linux-guests: de Windows-driver in de
    /// guest (viogpudo) kent maar een scherm, daar blijft het 1.
    #[serde(default = "one_screen")]
    pub screens: u8,
    /// Per extra scherm (index 0 = scherm 2): uitbreiden, dupliceren of uit.
    #[serde(default)]
    pub screen_modes: Vec<ScreenMode>,
    /// Gekoppelde kloon: id van de VM waarvan deze kloon gemaakt is (informatief).
    #[serde(default)]
    pub cloned_from: Option<String>,
    /// Vrije notities van de gebruiker.
    #[serde(default)]
    pub notes: String,
    /// Windows als guest. Op ARM heeft Windows een eenvoudige framebuffer
    /// (ramfb) nodig om tijdens het opstarten beeld te tonen.
    #[serde(default)]
    pub windows_guest: bool,
    /// Extra netwerkkaarten (kaart 2, 3, ...). Kaart 1 is `network`.
    #[serde(default)]
    pub extra_nics: Vec<NetMode>,
    /// USB-apparaten die bij het starten aan de VM gegeven worden.
    #[serde(default)]
    pub usb_devices: Vec<UsbDevice>,
    /// PCI-apparaten (VFIO) die bij het starten aan de VM gegeven worden. Alleen Linux-host.
    #[serde(default)]
    pub pci_devices: Vec<crate::pci::PciDevice>,
    /// Gedeelde mappen.
    #[serde(default)]
    pub shares: Vec<SharedFolder>,
    /// Geluidskaart (uitvoer en microfoon).
    #[serde(default)]
    pub sound: bool,
    /// Schermresolutie van de VM laten meeschalen met het venster.
    #[serde(default = "yes")]
    pub auto_resize: bool,
    /// Schijf versleuteld (qcow2 + LUKS, AES-256). Het wachtwoord wordt nooit opgeslagen.
    #[serde(default)]
    pub encrypted: bool,
    /// Er staat een automatische installatie klaar voor de volgende start vanaf ISO.
    #[serde(default)]
    pub unattended_pending: bool,
    /// Compatibele processor (x86: Nehalem in plaats van "max"/"host"). Voor gasten die met
    /// de volledige set processorfuncties crashen, bv. pfSense/FreeBSD (ZFS, GP-fout).
    #[serde(default)]
    pub cpu_compat: bool,
    /// YorVM-station (USB-schijf met hulpbestanden) aan de VM koppelen. Uit te zetten
    /// voor gasten die zich eraan storen (bv. pfSense/FreeBSD blijft hangen op de USB-schijf).
    #[serde(default = "yes")]
    pub guest_station: bool,
    /// Uitwisselmap: bestanden die je op het VM-venster sleept komen daar
    /// terecht, en de VM ziet de map als gedeelde map "Uitwisselen".
    #[serde(default)]
    pub exchange: bool,
}

impl VmConfig {
    pub fn uses_uefi(&self) -> bool {
        self.uefi || self.arch.needs_uefi()
    }

    /// Alle netwerkkaarten, kaart 1 eerst.
    pub fn nics(&self) -> Vec<&NetMode> {
        std::iter::once(&self.network).chain(self.extra_nics.iter()).collect()
    }

    /// Vast, uniek MAC-adres per VM en kaart. Nodig zodra VM's een netwerk delen
    /// (QEMU geeft anders elke VM hetzelfde adres). Afgeleid van de id, dus
    /// stabiel over herstarts heen (zelfde IP via DHCP); een kloon krijgt een nieuw.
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
            return Err("naam mag niet leeg zijn".into());
        }
        if self.cpus == 0 || self.cpus > 256 {
            return Err("aantal CPU's moet tussen 1 en 256 liggen".into());
        }
        if self.memory_mb < 128 {
            return Err("minstens 128 MB geheugen nodig".into());
        }
        if self.disk_gb == 0 {
            return Err("schijf moet minstens 1 GB zijn".into());
        }
        if self.secure_boot && (self.arch != Arch::X86_64 || !self.uses_uefi()) {
            return Err("Secure Boot vereist x86_64 met UEFI".into());
        }
        let mut seen = std::collections::HashSet::new();
        for pf in &self.port_forwards {
            if pf.host_port == 0 || pf.guest_port == 0 {
                return Err("poortnummers moeten tussen 1 en 65535 liggen".into());
            }
            if !seen.insert((pf.protocol, pf.host_port)) {
                return Err(format!("hostpoort {} wordt dubbel gebruikt", pf.host_port));
            }
        }
        if self.network != NetMode::Nat && !self.port_forwards.is_empty() {
            return Err("port forwarding werkt op kaart 1 met NAT; bij een YorNet stel je het in op het netwerk zelf".into());
        }
        if self.extra_nics.len() > 7 {
            return Err("maximaal 8 netwerkkaarten".into());
        }
        for n in self.nics() {
            match n {
                NetMode::Yornet(id) | NetMode::Bridged(id) if id.trim().is_empty() => {
                    return Err("kies een netwerk voor elke netwerkkaart".into());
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
                return Err(format!("ongeldige naam voor gedeelde map '{}': gebruik letters, cijfers, - en _ (max. 31)", sf.name));
            }
            if !names.insert(sf.name.to_lowercase()) {
                return Err(format!("gedeelde map '{}' bestaat al", sf.name));
            }
            if sf.path.as_os_str().is_empty() {
                return Err(format!("kies een map voor '{}'", sf.name));
            }
        }
        if self.extra_args.iter().any(|a| a == "-qmp" || a == "-vnc") {
            return Err("-qmp en -vnc worden door YorVM zelf beheerd".into());
        }
        if self.arch != Arch::X86_64 && self.disk_bus == DiskBus::Sata {
            return Err("SATA is alleen beschikbaar voor x86_64; gebruik virtio".into());
        }
        Ok(())
    }
}

/// Maakt een veilige map-id van een naam: "Mijn Ubuntu!" -> "mijn-ubuntu".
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
        assert!(old.screen_modes.is_empty(), "oude vm.json zonder veld blijft werken");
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
        // Oude vm.json zonder nieuwe velden blijft laden.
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
