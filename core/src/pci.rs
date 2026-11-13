//! PCI-doorgifte (VFIO): een echt PCI-apparaat van de host (b.v. een tweede
//! grafische kaart, een netwerkkaart of een NVMe-schijf) rechtstreeks aan een VM
//! geven. Kan alleen op een Linux-host met KVM en een ingeschakelde IOMMU.
//!
//! YorVM wijzigt zelf niets aan de drivers van de host: het apparaat moet al aan
//! `vfio-pci` gekoppeld zijn. De app toont de commando's daarvoor.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Een PCI-apparaat dat bij het starten aan de VM gegeven wordt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PciDevice {
    /// Adres op de host, b.v. "0000:01:00.0".
    pub address: String,
    #[serde(default)]
    pub name: String,
}

/// Een PCI-apparaat zoals de host het ziet.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HostPciDevice {
    pub address: String,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class: u32,
    pub name: String,
    pub driver: Option<String>,
    pub iommu_group: Option<u32>,
    /// Andere apparaten in dezelfde IOMMU-groep (die moeten mee).
    pub group_members: Vec<String>,
    /// Klaar om door te geven (gekoppeld aan vfio-pci, hele groep in orde).
    pub ready: bool,
    /// Waarom het (nog) niet kan, in gewone taal.
    pub problem: Option<String>,
}

/// Geldig PCI-adres: domein:bus:apparaat.functie, hexadecimaal.
pub fn valid_address(a: &str) -> bool {
    let b = a.as_bytes();
    if b.len() != 12 || b[4] != b':' || b[7] != b':' || b[10] != b'.' {
        return false;
    }
    let hex = |r: std::ops::Range<usize>| a[r].bytes().all(|c| c.is_ascii_hexdigit());
    hex(0..4) && hex(5..7) && hex(8..10) && (b'0'..=b'7').contains(&b[11])
}

fn read_hex(p: &Path) -> Option<u32> {
    let s = std::fs::read_to_string(p).ok()?;
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn link_name(p: &Path) -> Option<String> {
    std::fs::read_link(p).ok()?.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn vendor_name(v: u16) -> &'static str {
    match v {
        0x10de => "NVIDIA",
        0x1002 => "AMD",
        0x8086 => "Intel",
        0x144d => "Samsung",
        0x10ec => "Realtek",
        0x14e4 => "Broadcom",
        0x1b21 => "ASMedia",
        0x15b7 => "Western Digital",
        _ => "",
    }
}

fn class_name(class: u32) -> &'static str {
    match class >> 8 {
        0x0300 | 0x0302 | 0x0380 => "Grafische kaart",
        0x0403 | 0x0401 => "Geluid",
        0x0200 => "Netwerkkaart",
        0x0280 => "Wifi",
        0x0108 => "NVMe-schijf",
        0x0106 => "SATA-controller",
        0x0c03 => "USB-controller",
        0x0604 => "PCI-brug",
        _ => "PCI-apparaat",
    }
}

/// PCI-bruggen mogen in de groep blijven: die gaan niet mee naar de VM.
fn is_bridge(class: u32) -> bool {
    class >> 8 == 0x0604
}

/// Staat de IOMMU aan (zonder IOMMU-groepen kan VFIO niet)?
pub fn iommu_enabled(root: &Path) -> bool {
    std::fs::read_dir(root.join("sys/kernel/iommu_groups")).is_ok_and(|mut d| d.next().is_some())
}

/// Alle PCI-apparaten van de host. `root` is "/" (of een testmap).
pub fn scan(root: &Path) -> Vec<HostPciDevice> {
    let base = root.join("sys/bus/pci/devices");
    let Ok(entries) = std::fs::read_dir(&base) else { return Vec::new() };
    let mut addrs: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|a| valid_address(a))
        .collect();
    addrs.sort();
    let class_of = |a: &str| read_hex(&base.join(a).join("class")).unwrap_or(0);
    let driver_of = |a: &str| link_name(&base.join(a).join("driver"));
    addrs
        .iter()
        .map(|a| {
            let dir = base.join(a);
            let vendor_id = read_hex(&dir.join("vendor")).unwrap_or(0) as u16;
            let device_id = read_hex(&dir.join("device")).unwrap_or(0) as u16;
            let class = class_of(a);
            let driver = driver_of(a);
            let iommu_group = link_name(&dir.join("iommu_group")).and_then(|g| g.parse().ok());
            let group_members: Vec<String> = iommu_group
                .and_then(|g| std::fs::read_dir(root.join(format!("sys/kernel/iommu_groups/{g}/devices"))).ok())
                .map(|d| {
                    let mut v: Vec<String> = d
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|m| m != a)
                        .collect();
                    v.sort();
                    v
                })
                .unwrap_or_default();
            let vendor = vendor_name(vendor_id);
            let name = format!("{}{}{}", class_name(class), if vendor.is_empty() { "" } else { " " }, vendor);
            let problem = if is_bridge(class) {
                Some("Een PCI-brug kan niet doorgegeven worden.".to_string())
            } else if iommu_group.is_none() {
                Some("Geen IOMMU-groep: zet IOMMU aan in het BIOS/UEFI (VT-d of AMD-Vi) en op de kernelregel (intel_iommu=on of amd_iommu=on).".to_string())
            } else if driver.as_deref() != Some("vfio-pci") {
                Some(format!(
                    "Gekoppeld aan {}, niet aan vfio-pci. Koppel het eerst om (zie hieronder).",
                    driver.as_deref().unwrap_or("geen driver")
                ))
            } else if let Some(m) = group_members
                .iter()
                .find(|m| !is_bridge(class_of(m)) && driver_of(m).as_deref().is_some_and(|d| d != "vfio-pci"))
            {
                Some(format!("Apparaat {m} zit in dezelfde IOMMU-groep en is nog niet aan vfio-pci gekoppeld."))
            } else {
                None
            };
            HostPciDevice {
                address: a.clone(),
                vendor_id,
                device_id,
                class,
                name,
                driver,
                iommu_group,
                group_members,
                ready: problem.is_none(),
                problem,
            }
        })
        .collect()
}

/// QEMU-argumenten voor een apparaat.
pub fn qemu_args(d: &PciDevice) -> Vec<String> {
    vec!["-device".into(), format!("vfio-pci,host={}", d.address)]
}

/// Commando's (als root) om een apparaat aan vfio-pci te koppelen.
pub fn bind_commands(address: &str) -> String {
    format!(
        "sudo modprobe vfio-pci\n\
         echo vfio-pci | sudo tee /sys/bus/pci/devices/{address}/driver_override\n\
         echo {address} | sudo tee /sys/bus/pci/devices/{address}/driver/unbind\n\
         echo {address} | sudo tee /sys/bus/pci/drivers_probe"
    )
}

/// Uitleg bij PCI-doorgifte.
pub const HELP: &str = "PCI-doorgifte geeft een echt apparaat (b.v. een tweede grafische kaart) rechtstreeks aan de VM. \
Je computer kan het apparaat dan niet meer gebruiken zolang de VM draait. Geef nooit de grafische kaart door waarop je eigen scherm draait. \
Nodig: Linux als host, KVM, IOMMU aan in het BIOS/UEFI en op de kernelregel, en het apparaat (met de hele IOMMU-groep) gekoppeld aan vfio-pci.";

/// Controleer de gekozen apparaten vlak voor het starten.
pub fn check(root: &Path, wanted: &[PciDevice]) -> Result<(), String> {
    if wanted.is_empty() {
        return Ok(());
    }
    if !iommu_enabled(root) {
        return Err("PCI-doorgifte: de IOMMU staat uit. Zet VT-d of AMD-Vi aan in het BIOS/UEFI en voeg intel_iommu=on of amd_iommu=on toe aan de kernelregel.".into());
    }
    let host = scan(root);
    for w in wanted {
        if !valid_address(&w.address) {
            return Err(format!("PCI-doorgifte: ongeldig adres {:?}", w.address));
        }
        match host.iter().find(|h| h.address == w.address) {
            None => return Err(format!("PCI-doorgifte: apparaat {} bestaat niet op deze computer.", w.address)),
            Some(h) if !h.ready => {
                return Err(format!(
                    "PCI-doorgifte: {} ({}) is niet klaar. {}",
                    h.address,
                    h.name,
                    h.problem.clone().unwrap_or_default()
                ))
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Wortel van het bestandssysteem voor `scan` en `check`.
pub fn host_root() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    #[test]
    fn addresses() {
        assert!(valid_address("0000:01:00.0"));
        assert!(valid_address("0000:0a:1f.7"));
        assert!(!valid_address("0000:01:00.8"));
        assert!(!valid_address("01:00.0"));
        assert!(!valid_address("0000:01:00.0,x=1"));
    }

    #[test]
    fn args() {
        let d = PciDevice { address: "0000:01:00.0".into(), name: String::new() };
        assert_eq!(qemu_args(&d), vec!["-device", "vfio-pci,host=0000:01:00.0"]);
    }

    #[cfg(unix)]
    #[test]
    fn scan_fake_sysfs() {
        let t = std::env::temp_dir().join(format!("yorvm-pci-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let dev = |a: &str, class: &str, vendor: &str, driver: &str, group: u32| {
            let d = t.join("sys/bus/pci/devices").join(a);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("class"), class).unwrap();
            std::fs::write(d.join("vendor"), vendor).unwrap();
            std::fs::write(d.join("device"), "0x1234\n").unwrap();
            let drv = t.join("sys/bus/pci/drivers").join(driver);
            std::fs::create_dir_all(&drv).unwrap();
            symlink(&drv, d.join("driver")).unwrap();
            let g = t.join("sys/kernel/iommu_groups").join(group.to_string());
            std::fs::create_dir_all(g.join("devices")).unwrap();
            symlink(&g, d.join("iommu_group")).unwrap();
            symlink(&d, g.join("devices").join(a)).unwrap();
        };
        dev("0000:01:00.0", "0x030000\n", "0x10de\n", "vfio-pci", 12);
        dev("0000:01:00.1", "0x040300\n", "0x10de\n", "snd_hda_intel", 12);
        dev("0000:02:00.0", "0x020000\n", "0x10ec\n", "vfio-pci", 13);
        let all = scan(&t);
        assert_eq!(all.len(), 3);
        let gpu = &all[0];
        assert_eq!(gpu.name, "Grafische kaart NVIDIA");
        assert_eq!(gpu.group_members, vec!["0000:01:00.1"]);
        assert!(!gpu.ready, "audio in dezelfde groep is nog niet omgekoppeld");
        assert!(all[1].problem.as_deref().unwrap().contains("snd_hda_intel"));
        assert!(all[2].ready);
        assert!(iommu_enabled(&t));
        let nic = PciDevice { address: "0000:02:00.0".into(), name: String::new() };
        assert!(check(&t, &[nic]).is_ok());
        let gpu_w = PciDevice { address: "0000:01:00.0".into(), name: String::new() };
        assert!(check(&t, &[gpu_w]).is_err());
        let _ = std::fs::remove_dir_all(&t);
    }
}
