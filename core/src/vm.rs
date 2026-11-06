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
}

impl VmConfig {
    pub fn uses_uefi(&self) -> bool {
        self.uefi || self.arch.needs_uefi()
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
    fn slug() {
        assert_eq!(slugify("Mijn Ubuntu 24.04!"), "mijn-ubuntu-24-04");
        assert_eq!(slugify("***"), "vm");
    }
}
