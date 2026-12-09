//! yorvm-core: the platform-independent core of YorVM.
//!
//! All logic lives here; the desktop app (Tauri) and the CLI are thin shells
//! around it. That gives one codebase, with a native build per platform.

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

/// Product name. Used everywhere from here (folders, installers, window title).
pub const APP_NAME: &str = "YorVM";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("QEMU component not found: {0}. Install QEMU or set YORVM_QEMU_DIR.")]
    QemuNotFound(String),
    #[error("QEMU error: {0}")]
    Qemu(String),
    #[error("QMP error: {0}")]
    Qmp(String),
    #[error("VM not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
