//! Detectie van het host-systeem en keuze van de hardware-accelerator.
//!
//! Dit is het hart van "één app, een eigen versie per platform": dezelfde code
//! kiest op elk OS de native hypervisor-API van dat OS.

use serde::{Deserialize, Serialize};

use crate::vm::Arch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostOs {
    Linux,
    Windows,
    MacOs,
    FreeBsd,
    NetBsd,
    Other,
}

impl HostOs {
    pub fn current() -> Self {
        match std::env::consts::OS {
            "linux" => HostOs::Linux,
            "windows" => HostOs::Windows,
            "macos" => HostOs::MacOs,
            "freebsd" => HostOs::FreeBsd,
            "netbsd" => HostOs::NetBsd,
            _ => HostOs::Other,
        }
    }
}

/// Hardware-accelerators die QEMU kent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accelerator {
    /// Linux
    Kvm,
    /// Windows Hypervisor Platform
    Whpx,
    /// macOS Hypervisor.framework
    Hvf,
    /// NetBSD
    Nvmm,
    /// Pure software-emulatie (werkt overal, ook voor andere CPU-architecturen)
    Tcg,
}

impl Accelerator {
    pub fn qemu_name(self) -> &'static str {
        match self {
            Accelerator::Kvm => "kvm",
            Accelerator::Whpx => "whpx",
            Accelerator::Hvf => "hvf",
            Accelerator::Nvmm => "nvmm",
            Accelerator::Tcg => "tcg",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostInfo {
    pub os: HostOs,
    pub arch: Option<Arch>,
    /// Native accelerator van dit OS, als die bruikbaar lijkt.
    pub native_accel: Option<Accelerator>,
}

impl HostInfo {
    pub fn detect() -> Self {
        let os = HostOs::current();
        let arch = Arch::from_rust_arch(std::env::consts::ARCH);
        let native_accel = native_accel_for(os);
        HostInfo { os, arch, native_accel }
    }

    /// Geordende lijst accelerators voor een guest. QEMU probeert meerdere
    /// `-accel`-opties op volgorde, dus TCG staat altijd als vangnet achteraan.
    pub fn accelerators_for(&self, guest: Arch) -> Vec<Accelerator> {
        let mut list = Vec::new();
        if self.arch == Some(guest) {
            if let Some(a) = self.native_accel {
                list.push(a);
            }
        }
        list.push(Accelerator::Tcg);
        list
    }

    /// Kan deze guest op volle snelheid draaien (zelfde architectuur + native accel)?
    pub fn is_native(&self, guest: Arch) -> bool {
        self.arch == Some(guest) && self.native_accel.is_some()
    }

    /// Standaard weergave-backend per platform: zo voelt elke versie native aan.
    pub fn default_display(&self) -> &'static str {
        match self.os {
            HostOs::MacOs => "cocoa",
            HostOs::Windows => "sdl",
            _ => "gtk",
        }
    }
}

fn native_accel_for(os: HostOs) -> Option<Accelerator> {
    match os {
        HostOs::Linux => {
            if std::path::Path::new("/dev/kvm").exists() {
                Some(Accelerator::Kvm)
            } else {
                None
            }
        }
        // Of WHPX echt aan staat weten we pas als QEMU start; TCG vangt het op.
        HostOs::Windows => Some(Accelerator::Whpx),
        HostOs::MacOs => Some(Accelerator::Hvf),
        HostOs::NetBsd => Some(Accelerator::Nvmm),
        HostOs::FreeBsd | HostOs::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcg_is_always_last_fallback() {
        let host = HostInfo {
            os: HostOs::Linux,
            arch: Some(Arch::X86_64),
            native_accel: Some(Accelerator::Kvm),
        };
        assert_eq!(
            host.accelerators_for(Arch::X86_64),
            vec![Accelerator::Kvm, Accelerator::Tcg]
        );
        // Andere architectuur: alleen emulatie.
        assert_eq!(host.accelerators_for(Arch::Aarch64), vec![Accelerator::Tcg]);
    }

    #[test]
    fn display_per_platform() {
        let mac = HostInfo { os: HostOs::MacOs, arch: Some(Arch::Aarch64), native_accel: Some(Accelerator::Hvf) };
        assert_eq!(mac.default_display(), "cocoa");
        assert!(mac.is_native(Arch::Aarch64));
        assert!(!mac.is_native(Arch::X86_64));
    }
}
