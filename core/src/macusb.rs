//! USB sticks and disks on macOS.
//!
//! macOS takes storage devices into use itself; an ordinary program (also QEMU)
//! may not take them over. VirtualBox and VMware solve that with their own
//! kernel extension. YorVM does it without one: it detaches the stick in macOS and
//! gives the **disk** to the VM as a USB stick. For the VM that is the same
//! (same content, writing works), and as soon as you take the stick back, it attaches
//! macOS again.
//!
//! For that your password is needed once (macOS window): only then may
//! YorVM detach the stick and open the disk for you. Other
//! USB devices (mice, serial adapters, ...) simply go via `usb-host`.

use std::path::PathBuf;

use crate::vm::UsbDevice;
use crate::{Error, Result};

/// Find the disk ("disk4") of a USB device in the IORegistry overview
/// of `ioreg -a -r -c IOUSBHostDevice -l` (plist).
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

/// Disk of a USB device on this Mac (storage devices only).
pub fn disk_for(dev: &UsbDevice) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = crate::qemu::background_cmd("ioreg").args(["-a", "-r", "-c", "IOUSBHostDevice", "-l"]).output().ok()?;
    disk_from_ioreg(&out.stdout, dev.vendor_id, dev.product_id)
}

/// Raw device path for QEMU (fast, without the macOS cache).
pub fn raw_path(disk: &str) -> PathBuf {
    PathBuf::from(format!("/dev/r{disk}"))
}

/// Script (as administrator): detach the stick in macOS and open the disk for the
/// user. Only until the stick is pulled out: macOS then creates
/// the device again, with the normal rights.
const PREPARE: &str = r#"#!/bin/sh
set -eu
disk="$1"; user="$2"
case "$disk" in disk[0-9]*) ;; *) echo "ongeldige schijf" >&2; exit 2 ;; esac
/usr/sbin/diskutil unmountDisk force "/dev/$disk"
/usr/sbin/chown "$user" "/dev/$disk" "/dev/r$disk"
"#;

/// Prepare the stick for the VM (one macOS window for your password).
pub fn prepare(disk: &str) -> Result<()> {
    if !disk.starts_with("disk") || !disk[4..].chars().all(|c| c.is_ascii_digit()) {
        return Err(Error::Invalid(format!("ongeldige schijf {disk}")));
    }
    let user = std::env::var("USER").map_err(|_| Error::Invalid("gebruikersnaam onbekend".into()))?;
    crate::hostsetup::run_script_elevated(crate::host::HostOs::MacOs, "yorvm-usbdisk.sh", PREPARE, &[disk.to_string(), user])
}

/// Give the stick back to macOS (attach again; no password needed).
pub fn release(disk: &str) {
    let _ = crate::qemu::background_cmd("/usr/sbin/diskutil").args(["mountDisk", &format!("/dev/{disk}")]).status();
}

/// QEMU arguments: the disk as a USB stick in the VM.
pub fn qemu_args(dev: &UsbDevice, raw: &std::path::Path, usb_bus: &str) -> [String; 4] {
    let node = format!("disk-{}", dev.qemu_id());
    [
        "-drive".into(),
        format!("file={},format=raw,if=none,id={node},file.driver=host_device,cache=none", crate::qemu::qesc(raw)),
        "-device".into(),
        format!("usb-storage,drive={node},id={},bus={usb_bus},removable=on", dev.qemu_id()),
    ]
}

/// QMP: add the disk live (blockdev-add) and attach it as a USB stick.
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

    /// Built like `ioreg -a -r -c IOUSBHostDevice -l` on macOS 14/15:
    /// USB device > interface > storage driver > ... > IOMedia with "BSD Name".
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
        assert_eq!(disk_from_ioreg(IOREG.as_bytes(), 0x046d, 0xc52b), None, "mouse receiver is not a disk");
        assert_eq!(disk_from_ioreg(b"no plist", 1, 2), None);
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
