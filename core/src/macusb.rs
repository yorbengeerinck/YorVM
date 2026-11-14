//! USB-sticks en -schijven op macOS.
//!
//! macOS neemt opslagapparaten zelf in gebruik; een gewoon programma (ook QEMU)
//! mag die niet overnemen. VirtualBox en VMware lossen dat op met een eigen
//! kernel-extensie. YorVM doet het zonder: het koppelt de stick los in macOS en
//! geeft de **schijf** aan de VM als USB-stick. Voor de VM is dat hetzelfde
//! (zelfde inhoud, schrijven werkt), en zodra je de stick terugneemt, koppelt
//! macOS hem weer.
//!
//! Daarvoor is één keer je wachtwoord nodig (macOS-venster): alleen dan mag
//! YorVM de stick loskoppelen en de schijf voor jou openzetten. Andere
//! USB-apparaten (muizen, seriële adapters, ...) gaan gewoon via `usb-host`.

use std::path::PathBuf;

use crate::vm::UsbDevice;
use crate::{Error, Result};

/// Zoek de schijf ("disk4") van een USB-apparaat in het IORegistry-overzicht
/// van `ioreg -a -r -c IOUSBHostDevice -l` (plist).
pub fn disk_from_ioreg(plist_xml: &[u8], vendor: u16, product: u16) -> Option<String> {
    let v: plist::Value = plist::from_bytes(plist_xml).ok()?;
    let devices = v.as_array()?;
    for d in devices {
        let dict = d.as_dictionary()?;
        let num = |k: &str| dict.get(k).and_then(|x| x.as_signed_integer().or_else(|| x.as_unsigned_integer().map(|u| u as i64)));
        if num("idVendor") == Some(vendor as i64) && num("idProduct") == Some(product as i64)
            && let Some(name) = find_whole_disk(d) {
                return Some(name);
            }
    }
    None
}

fn find_whole_disk(v: &plist::Value) -> Option<String> {
    let dict = v.as_dictionary()?;
    if let (Some(name), Some(true)) = (dict.get("BSD Name").and_then(|x| x.as_string()), dict.get("Whole").and_then(|x| x.as_boolean()))
        && name.starts_with("disk") {
            return Some(name.to_string());
        }
    dict.get("IORegistryEntryChildren")?.as_array()?.iter().find_map(find_whole_disk)
}

/// Schijf van een USB-apparaat op deze Mac (alleen opslagapparaten).
pub fn disk_for(dev: &UsbDevice) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = crate::qemu::background_cmd("ioreg").args(["-a", "-r", "-c", "IOUSBHostDevice", "-l"]).output().ok()?;
    disk_from_ioreg(&out.stdout, dev.vendor_id, dev.product_id)
}

/// Rauw apparaatpad voor QEMU (snel, zonder cache van macOS).
pub fn raw_path(disk: &str) -> PathBuf {
    PathBuf::from(format!("/dev/r{disk}"))
}

/// Script (als beheerder): stick loskoppelen in macOS en de schijf voor de
/// gebruiker openzetten. Alleen tot de stick uitgetrokken wordt: macOS maakt
/// het apparaat dan opnieuw aan, met de gewone rechten.
const PREPARE: &str = r#"#!/bin/sh
set -eu
disk="$1"; user="$2"
case "$disk" in disk[0-9]*) ;; *) echo "ongeldige schijf" >&2; exit 2 ;; esac
/usr/sbin/diskutil unmountDisk force "/dev/$disk"
/usr/sbin/chown "$user" "/dev/$disk" "/dev/r$disk"
"#;

/// Stick klaarmaken voor de VM (één macOS-venster voor je wachtwoord).
pub fn prepare(disk: &str) -> Result<()> {
    if !disk.starts_with("disk") || !disk[4..].chars().all(|c| c.is_ascii_digit()) {
        return Err(Error::Invalid(format!("ongeldige schijf {disk}")));
    }
    let user = std::env::var("USER").map_err(|_| Error::Invalid("gebruikersnaam onbekend".into()))?;
    crate::hostsetup::run_script_elevated(crate::host::HostOs::MacOs, "yorvm-usbdisk.sh", PREPARE, &[disk.to_string(), user])
}

/// Stick teruggeven aan macOS (opnieuw koppelen; geen wachtwoord nodig).
pub fn release(disk: &str) {
    let _ = crate::qemu::background_cmd("/usr/sbin/diskutil").args(["mountDisk", &format!("/dev/{disk}")]).status();
}

/// QEMU-argumenten: de schijf als USB-stick in de VM.
pub fn qemu_args(dev: &UsbDevice, raw: &std::path::Path, usb_bus: &str) -> [String; 4] {
    let node = format!("disk-{}", dev.qemu_id());
    [
        "-drive".into(),
        format!("file={},format=raw,if=none,id={node},file.driver=host_device,cache=none", crate::qemu::qesc(raw)),
        "-device".into(),
        format!("usb-storage,drive={node},id={},bus={usb_bus},removable=on", dev.qemu_id()),
    ]
}

/// QMP: schijf live toevoegen (blockdev-add) en als USB-stick aankoppelen.
pub fn qmp_blockdev_add(dev: &UsbDevice, raw: &std::path::Path) -> serde_json::Value {
    serde_json::json!({
        "driver": "raw", "node-name": format!("disk-{}", dev.qemu_id()),
        "file": { "driver": "host_device", "filename": raw.display().to_string(), "cache": { "direct": true } }
    })
}

pub fn qmp_device_add(dev: &UsbDevice) -> serde_json::Value {
    serde_json::json!({
        "driver": "usb-storage", "drive": format!("disk-{}", dev.qemu_id()),
        "id": dev.qemu_id(), "bus": "xhci.0", "removable": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opgebouwd zoals `ioreg -a -r -c IOUSBHostDevice -l` op macOS 14/15:
    /// USB-apparaat > interface > opslagdriver > ... > IOMedia met "BSD Name".
    const IOREG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array>
 <dict><key>USB Product Name</key><string>USB Receiver</string><key>idVendor</key><integer>1133</integer><key>idProduct</key><integer>50475</integer>
  <key>IORegistryEntryChildren</key><array><dict><key>IOObjectClass</key><string>IOUSBHostInterface</string></dict></array></dict>
 <dict><key>USB Product Name</key><string>Ultra</string><key>idVendor</key><integer>1921</integer><key>idProduct</key><integer>21889</integer>
  <key>IORegistryEntryChildren</key><array><dict><key>IOObjectClass</key><string>IOUSBHostInterface</string>
   <key>IORegistryEntryChildren</key><array><dict><key>IOObjectClass</key><string>IOUSBMassStorageDriver</string>
    <key>IORegistryEntryChildren</key><array><dict><key>IOObjectClass</key><string>IOMedia</string><key>BSD Name</key><string>disk4</string><key>Whole</key><true/>
     <key>IORegistryEntryChildren</key><array><dict><key>IOObjectClass</key><string>IOMedia</string><key>BSD Name</key><string>disk4s1</string><key>Whole</key><false/></dict></array>
    </dict></array></dict></array></dict></array></dict>
</array></plist>"#;

    #[test]
    fn finds_whole_disk_of_usb_stick_only() {
        assert_eq!(disk_from_ioreg(IOREG.as_bytes(), 0x0781, 0x5581).as_deref(), Some("disk4"));
        assert_eq!(disk_from_ioreg(IOREG.as_bytes(), 0x046d, 0xc52b), None, "muis-ontvanger is geen schijf");
        assert_eq!(disk_from_ioreg(b"geen plist", 1, 2), None);
    }

    #[test]
    fn args_and_script() {
        let d = UsbDevice { vendor_id: 0x0781, product_id: 0x5581, name: String::new() };
        let a = qemu_args(&d, &raw_path("disk4"), "xhci.0").join(" ");
        assert_eq!(a, "-drive file=/dev/rdisk4,format=raw,if=none,id=disk-usb-0781-5581,file.driver=host_device,cache=none -device usb-storage,drive=disk-usb-0781-5581,id=usb-0781-5581,bus=xhci.0,removable=on");
        assert!(prepare("disk4; rm -rf /").is_err());
        #[cfg(unix)]
        {
            let st = std::process::Command::new("sh").args(["-n", "-c", PREPARE]).status().unwrap();
            assert!(st.success());
        }
    }
}
