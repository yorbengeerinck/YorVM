//! USB-doorgifte op Windows zonder drivers te vervangen.
//!
//! QEMU's gewone `usb-host` gebruikt op Windows libusb met de WinUSB-backend:
//! dan moet elk apparaat eerst (met Zadig) een andere driver krijgen, en is het
//! daarna niet meer bruikbaar voor Windows zelf. Daarom gebruikt YorVM op
//! Windows de methode van Red Hat (virt-viewer, spice-gtk):
//!
//! - **UsbDk** (filterdriver van Red Hat, ondertekend) leent een apparaat
//!   tijdelijk uit; daarna krijgt Windows het vanzelf terug. De installer zet
//!   UsbDk stil mee.
//! - **usbredirect** (usbredir-project) opent het apparaat via UsbDk en stuurt
//!   het verkeer over een lokale TCP-verbinding naar QEMU (`usb-redir`).
//!   usbredirect zet de UsbDk-backend op Windows zelf aan.
//!
//! Op Linux en macOS blijft `usb-host` (geen extra driver nodig).

use std::path::PathBuf;
use std::process::{Child, Stdio};

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::{Arch, UsbDevice};
use crate::Result;

/// UsbDk geïnstalleerd? (Programmamap van de UsbDk Runtime Library)
pub fn usbdk_installed() -> bool {
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    pf.join("UsbDk Runtime Library").join("UsbDkController.exe").exists()
}

/// Kan deze computer USB via usbredir doorgeven?
pub fn available(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> bool {
    host.os == HostOs::Windows
        && loc.find("usbredirect").is_some()
        && usbdk_installed()
        && crate::devices::supports_device(loc, arch, "usb-redir")
}

/// Id van de chardev in QEMU voor een apparaat.
pub fn chardev_id(dev: &UsbDevice) -> String {
    format!("chr-{}", dev.qemu_id())
}

/// QEMU-argumenten: een luisterende socket + usb-redir-apparaat per USB-apparaat.
pub fn qemu_args(dev: &UsbDevice, port: u16, usb_bus: &str) -> [String; 4] {
    [
        "-chardev".into(),
        format!("socket,id={},host=127.0.0.1,port={port},server=on,wait=off", chardev_id(dev)),
        "-device".into(),
        format!("usb-redir,chardev={},id={},bus={usb_bus}", chardev_id(dev), dev.qemu_id()),
    ]
}

/// Argumenten voor QMP (live toevoegen terwijl de VM draait).
pub fn qmp_chardev_add(dev: &UsbDevice, port: u16) -> serde_json::Value {
    serde_json::json!({
        "id": chardev_id(dev),
        "backend": { "type": "socket", "data": {
            "addr": { "type": "inet", "data": { "host": "127.0.0.1", "port": port.to_string() } },
            "server": true, "wait": false
        }}
    })
}

pub fn qmp_device_add(dev: &UsbDevice) -> serde_json::Value {
    serde_json::json!({ "driver": "usb-redir", "chardev": chardev_id(dev), "id": dev.qemu_id(), "bus": "xhci.0" })
}

/// Start usbredirect voor één apparaat (verbindt met QEMU op `port`).
pub fn spawn(loc: &QemuLocator, dev: &UsbDevice, port: u16) -> Result<Child> {
    let bin = loc.find("usbredirect").ok_or_else(|| crate::Error::QemuNotFound("usbredirect".into()))?;
    let mut child = background_cmd(bin)
        .arg("--device")
        .arg(format!("{:04x}:{:04x}", dev.vendor_id, dev.product_id))
        .arg("--to")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--keepalive")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    // Uitvoer wegschrijven zodat de pipe nooit volloopt.
    if let Some(mut e) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        });
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        let d = UsbDevice { vendor_id: 0x046d, product_id: 0xc52b, name: String::new() };
        let a = qemu_args(&d, 4321, "xhci.0").join(" ");
        assert_eq!(a, "-chardev socket,id=chr-usb-046d-c52b,host=127.0.0.1,port=4321,server=on,wait=off -device usb-redir,chardev=chr-usb-046d-c52b,id=usb-046d-c52b,bus=xhci.0");
        assert_eq!(qmp_chardev_add(&d, 5)["backend"]["data"]["addr"]["data"]["port"], "5");
    }
}
