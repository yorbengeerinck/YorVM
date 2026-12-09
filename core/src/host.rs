//! Detection of the host system and choice of the hardware accelerator.
//!
//! This is the heart of "one app, a native version per platform": the same code
//! picks the native hypervisor API of each OS.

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

/// Hardware accelerators that QEMU knows.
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
    /// Pure software emulation (works everywhere, also for other CPU architectures)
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
    /// Native accelerator of this OS, if it looks usable.
    pub native_accel: Option<Accelerator>,
}

impl HostInfo {
    pub fn detect() -> Self {
        let os = HostOs::current();
        let arch = Arch::from_rust_arch(std::env::consts::ARCH);
        let native_accel = native_accel_for(os);
        HostInfo { os, arch, native_accel }
    }

    /// Ordered list of accelerators for a guest. QEMU tries several
    /// `-accel` options in order, so TCG is always at the end as the safety net.
    pub fn accelerators_for(&self, guest: Arch) -> Vec<Accelerator> {
        let mut list = Vec::new();
        if self.arch == Some(guest)
            && let Some(a) = self.native_accel {
                list.push(a);
            }
        list.push(Accelerator::Tcg);
        list
    }

    /// Can this guest run at full speed (same architecture + native accel)?
    pub fn is_native(&self, guest: Arch) -> bool {
        self.arch == Some(guest) && self.native_accel.is_some()
    }

    /// Default display backend per platform: this way every version feels native.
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
        // Whether WHPX is really on only becomes clear when QEMU starts; TCG catches that.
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
        // Other architecture: emulation only.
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
