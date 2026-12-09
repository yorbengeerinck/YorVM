//! Kant-en-klare VM-sjablonen, zodat gebruikers niet hoeven te weten wat
//! "virtio" of "q35" betekent.

use serde::Serialize;

use crate::vm::{slugify, Arch, DiskBus, NicModel, VmConfig};

#[derive(Debug, Clone, Serialize)]
pub struct Template {
    pub key: &'static str,
    pub label: &'static str,
    pub arch: Arch,
    pub cpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub disk_bus: DiskBus,
    pub nic: NicModel,
    pub note: &'static str,
    pub uefi: bool,
    pub secure_boot: bool,
    pub tpm: bool,
    pub windows_guest: bool,
}

pub fn all() -> Vec<Template> {
    vec![
        Template {
            key: "linux-x86",
            label: "Linux (x86_64)",
            arch: Arch::X86_64,
            cpus: 2,
            memory_mb: 4096,
            disk_gb: 32,
            disk_bus: DiskBus::Virtio,
            nic: NicModel::Virtio,
            note: "Ubuntu, Fedora, Debian, Arch, ...",
            uefi: false, secure_boot: false, tpm: false, windows_guest: false,
        },
        Template {
            key: "linux-arm",
            label: "Linux (ARM64)",
            arch: Arch::Aarch64,
            cpus: 2,
            memory_mb: 4096,
            disk_gb: 32,
            disk_bus: DiskBus::Virtio,
            nic: NicModel::Virtio,
            note: "Native snelheid op Apple Silicon en ARM-laptops",
            uefi: true, secure_boot: false, tpm: false, windows_guest: false,
        },
        Template {
            key: "windows11",
            label: "Windows 11 (x86_64)",
            arch: Arch::X86_64,
            cpus: 4,
            memory_mb: 8192,
            disk_gb: 80,
            disk_bus: DiskBus::Sata,
            nic: NicModel::E1000,
            note: "UEFI + Secure Boot + TPM 2.0. Zonder swtpm worden de controles automatisch overgeslagen.",
            uefi: true, secure_boot: true, tpm: true, windows_guest: true,
        },
        Template {
            key: "windows11-arm",
            label: "Windows 11 (ARM64)",
            arch: Arch::Aarch64,
            cpus: 4,
            memory_mb: 8192,
            disk_gb: 80,
            disk_bus: DiskBus::Nvme,
            nic: NicModel::Virtio,
            note: "Native snelheid op Snapdragon-laptops (WHPX) en Apple Silicon (HVF). Netwerk vereist de virtio-win-drivers voor ARM64.",
            uefi: true, secure_boot: false, tpm: true, windows_guest: true,
        },
        Template {
            key: "windows10",
            label: "Windows 10 (x86_64)",
            arch: Arch::X86_64,
            cpus: 4,
            memory_mb: 4096,
            disk_gb: 64,
            disk_bus: DiskBus::Sata,
            nic: NicModel::E1000,
            note: "SATA + e1000: installeert zonder extra drivers",
            uefi: false, secure_boot: false, tpm: false, windows_guest: true,
        },
        Template {
            key: "bsd-x86",
            label: "FreeBSD / OpenBSD (x86_64)",
            arch: Arch::X86_64,
            cpus: 2,
            memory_mb: 2048,
            disk_gb: 20,
            disk_bus: DiskBus::Virtio,
            nic: NicModel::Virtio,
            note: "",
            uefi: false, secure_boot: false, tpm: false, windows_guest: false,
        },
        Template {
            key: "riscv",
            label: "RISC-V (experimenteel)",
            arch: Arch::Riscv64,
            cpus: 2,
            memory_mb: 2048,
            disk_gb: 16,
            disk_bus: DiskBus::Virtio,
            nic: NicModel::Virtio,
            note: "Altijd via emulatie, dus trager",
            uefi: true, secure_boot: false, tpm: false, windows_guest: false,
        },
    ]
}

pub fn find(key: &str) -> Option<Template> {
    all().into_iter().find(|t| t.key == key)
}

impl Template {
    pub fn instantiate(&self, name: &str) -> VmConfig {
        VmConfig {
            id: slugify(name),
            name: name.to_string(),
            arch: self.arch,
            cpus: self.cpus,
            memory_mb: self.memory_mb,
            disk_gb: self.disk_gb,
            disk_bus: self.disk_bus,
            nic: self.nic,
            iso: None,
            firmware: None,
            template: Some(self.key.to_string()),
            extra_args: Vec::new(),
            uefi: self.uefi,
            secure_boot: self.secure_boot,
            tpm: self.tpm,
            windows_guest: self.windows_guest,
            network: Default::default(),
            port_forwards: Vec::new(),
            clipboard: true,
            screens: 1,
            screen_modes: Vec::new(),
            cloned_from: None,
            notes: String::new(),
            extra_nics: Vec::new(),
            usb_devices: Vec::new(),
            pci_devices: Vec::new(),
            shares: Vec::new(),
            sound: true,
            // shortcut: Linux-guests standaard uit (F58: lege tekstconsole na groottewijziging), upgraden als dit zonder bureaublad veilig blijkt
            auto_resize: self.windows_guest,
            encrypted: false,
            unattended_pending: false,
            guest_station: true,
            cpu_compat: false,
            exchange: false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_templates_are_valid() {
        for t in super::all() {
            t.instantiate("test").validate().unwrap();
        }
    }

    #[test]
    fn auto_resize_only_for_windows_guests() {
        for t in super::all() {
            assert_eq!(t.instantiate("test").auto_resize, t.windows_guest, "{}", t.key);
        }
    }
}
