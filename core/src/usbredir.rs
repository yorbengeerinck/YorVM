//! USB passthrough on Windows without replacing drivers.
//!
//! QEMU's normal `usb-host` uses libusb with the WinUSB backend on Windows:
//! then every device first needs another driver (with Zadig), and it is then
//! no longer usable for Windows itself. That is why YorVM uses on
//! Windows the Red Hat method (virt-viewer, spice-gtk):
//!
//! - **UsbDk** (Red Hat filter driver, signed) lends a device
//!   temporarily; afterwards Windows gets it back by itself. The installer
//!   installs UsbDk silently along.
//! - **usbredirect** (usbredir project) opens the device via UsbDk and sends
//!   the traffic over a local TCP connection to QEMU (`usb-redir`).
//!   usbredirect switches the UsbDk backend on by itself on Windows.
//!
//! On Windows ARM64 UsbDk does not exist. There (and on x64 if UsbDk is missing)
//! **usbipd-win** lends the device via USB/IP, and YorVM translates that
//! itself to usbredir (see [`crate::usbip`]). For QEMU it is the same
//! `usb-redir` device.
//!
//! On Linux and macOS `usb-host` stays (no extra driver needed).

use std::path::PathBuf;
use std::process::{Child, Stdio};

use crate::host::{HostInfo, HostOs};
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::{Arch, UsbDevice};
use crate::Result;

/// UsbDk installed? (Program folder of the UsbDk Runtime Library)
pub fn usbdk_installed() -> bool {
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    pf.join("UsbDk Runtime Library").join("UsbDkController.exe").exists()
}

/// How a device is lent to QEMU's usb-redir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// UsbDk + usbredirect (Windows x64).
    UsbDk,
    /// usbipd-win + our own USB/IP bridge (Windows ARM64, or x64 without UsbDk).
    UsbIp,
}

/// Which route this computer has (Windows only).
pub fn backend(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> Option<Backend> {
    if host.os != HostOs::Windows || !crate::devices::supports_device(loc, arch, "usb-redir") {
        return None;
    }
    if loc.find("usbredirect").is_some() && usbdk_installed() {
        Some(Backend::UsbDk)
    } else if crate::usbip::usbipd_installed() {
        Some(Backend::UsbIp)
    } else {
        None
    }
}

/// Can this computer pass on USB via usbredir?
pub fn available(loc: &QemuLocator, host: &HostInfo, arch: Arch) -> bool {
    backend(loc, host, arch).is_some()
}

/// A running loan (process or our own bridge).
pub enum Redirector {
    Process(Child),
    Bridge(Box<crate::usbip::Bridge>),
}

impl Redirector {
    /// Give the device back to the host.
    pub fn stop(&mut self) {
        match self {
            Redirector::Process(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            Redirector::Bridge(b) => b.stop(),
        }
    }
}

impl Drop for Redirector {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Id of the chardev in QEMU for a device.
pub fn chardev_id(dev: &UsbDevice) -> String {
    format!("chr-{}", dev.qemu_id())
}

/// QEMU arguments: a listening socket + usb-redir device per USB device.
pub fn qemu_args(dev: &UsbDevice, port: u16, usb_bus: &str) -> [String; 4] {
    [
        "-chardev".into(),
        format!("socket,id={},host=127.0.0.1,port={port},server=on,wait=off", chardev_id(dev)),
        "-device".into(),
        format!("usb-redir,chardev={},id={},bus={usb_bus}", chardev_id(dev), dev.qemu_id()),
    ]
}

/// Arguments for QMP (adding live while the VM runs).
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

/// Lend a device to QEMU (which listens on `port`).
pub fn spawn(loc: &QemuLocator, dev: &UsbDevice, port: u16, backend: Backend) -> Result<Redirector> {
    match backend {
        Backend::UsbDk => spawn_usbredirect(loc, dev, port).map(Redirector::Process),
        Backend::UsbIp => {
            let busid = crate::usbip::prepare_windows(dev)?;
            let b = crate::usbip::Bridge::start(
                &format!("127.0.0.1:{}", crate::usbip::USBIPD_PORT),
                &busid,
                &format!("127.0.0.1:{port}"),
                crate::usbip::BridgeOptions::default(),
            )?;
            Ok(Redirector::Bridge(Box::new(b)))
        }
    }
}

/// Start usbredirect for one device (connects to QEMU on `port`).
fn spawn_usbredirect(loc: &QemuLocator, dev: &UsbDevice, port: u16) -> Result<Child> {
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
    crate::qemu::contain(&child);
    // Write the output away so the pipe never fills up.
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
