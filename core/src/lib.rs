//! yorvm-core: de platformonafhankelijke kern van YorVM.
//!
//! Alle logica zit hier; de desktop-app (Tauri) en de CLI zijn dunne schillen
//! eromheen. Zo is er één codebase, met per platform een eigen native build.

pub mod devices;
pub mod exchange;
pub mod disk;
pub mod guest;
pub mod host;
pub mod hostsetup;
pub mod import;
pub mod launch;
pub mod macnat;
pub mod macusb;
pub mod pci;
pub mod qemu;
pub mod qmp;
pub mod remote;
pub mod restapi;
pub mod seamless;
pub mod selftest;
pub mod share;
pub mod sshterm;
pub mod store;
pub mod teststart;
pub mod templates;
pub mod unattend;
pub mod usbip;
pub mod usbredir;
pub mod vm;
pub mod yornet;

/// Productnaam. Overal (mappen, installers, venstertitel) vanaf hier gebruikt.
pub const APP_NAME: &str = "YorVM";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("QEMU-onderdeel niet gevonden: {0}. Installeer QEMU of zet YORVM_QEMU_DIR.")]
    QemuNotFound(String),
    #[error("QEMU-fout: {0}")]
    Qemu(String),
    #[error("QMP-fout: {0}")]
    Qmp(String),
    #[error("VM niet gevonden: {0}")]
    NotFound(String),
    #[error("ongeldige invoer: {0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
