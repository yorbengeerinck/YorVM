//! Schijfbewerkingen via qemu-img: info, converteren, vergroten, controleren.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::qemu::{background_cmd, QemuLocator};
use crate::{Error, Result};

/// Formaten waarnaar je een VM-schijf kunt exporteren.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    /// VMware Workstation / Fusion / ESXi
    Vmdk,
    /// VirtualBox
    Vdi,
    /// Hyper-V (modern)
    Vhdx,
    /// Hyper-V (oud), Azure, Virtual PC
    Vhd,
    /// QEMU/KVM, Proxmox, UTM
    Qcow2,
    /// Ruwe image (dd, USB-stick)
    Raw,
}

impl ExportFormat {
    pub fn qemu_name(self) -> &'static str {
        match self {
            ExportFormat::Vmdk => "vmdk",
            ExportFormat::Vdi => "vdi",
            ExportFormat::Vhdx => "vhdx",
            ExportFormat::Vhd => "vpc",
            ExportFormat::Qcow2 => "qcow2",
            ExportFormat::Raw => "raw",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Vhd => "vhd",
            ExportFormat::Raw => "img",
            other => other.qemu_name(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskInfo {
    pub format: String,
    pub virtual_size: u64,
    pub actual_size: u64,
    pub backing_file: Option<String>,
}

impl DiskInfo {
    pub fn virtual_gb(&self) -> u32 {
        self.virtual_size.div_ceil(1 << 30).max(1) as u32
    }
}

fn run(loc: &QemuLocator, args: &[&std::ffi::OsStr]) -> Result<String> {
    let out = background_cmd(loc.img()?).args(args).output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(Error::Qemu(if msg.is_empty() { format!("qemu-img faalde ({})", out.status) } else { msg }));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

macro_rules! os {
    ($($e:expr),* $(,)?) => { &[$(std::ffi::OsStr::new($e)),*] };
}

pub fn info(loc: &QemuLocator, path: &Path) -> Result<DiskInfo> {
    let out = run(loc, os!["info", "-U", "--output=json", path])?;
    let v: serde_json::Value = serde_json::from_str(&out)?;
    Ok(DiskInfo {
        format: v["format"].as_str().unwrap_or("?").into(),
        virtual_size: v["virtual-size"].as_u64().unwrap_or(0),
        actual_size: v["actual-size"].as_u64().unwrap_or(0),
        backing_file: v["backing-filename"].as_str().map(String::from),
    })
}

/// Alle bestanden in de backing-keten (inclusief de schijf zelf), absoluut.
pub fn backing_chain(loc: &QemuLocator, path: &Path) -> Result<Vec<PathBuf>> {
    let out = run(loc, os!["info", "-U", "--backing-chain", "--output=json", path])?;
    let v: serde_json::Value = serde_json::from_str(&out)?;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["filename"].as_str())
        .map(|f| std::fs::canonicalize(f).unwrap_or_else(|_| PathBuf::from(f)))
        .collect())
}

/// Converteer een schijf naar een ander formaat (ook: VDI/VMDK/VHDX -> qcow2).
pub fn convert(loc: &QemuLocator, src: &Path, dst: &Path, fmt: ExportFormat) -> Result<()> {
    let mut args: Vec<&std::ffi::OsStr> = os!["convert", "-O", fmt.qemu_name()].to_vec();
    if fmt == ExportFormat::Qcow2 {
        args.extend(os!["-c"]); // gecomprimeerd: kleinere bestanden
    }
    if fmt == ExportFormat::Vhd {
        args.extend(os!["-o", "subformat=dynamic,force_size=on"]);
    }
    args.push(src.as_os_str());
    args.push(dst.as_os_str());
    run(loc, &args).map(|_| ())
}

/// Nieuwe qcow2-overlay op een basisschijf (voor gekoppelde klonen).
/// `backing` mag relatief zijn t.o.v. de map van `overlay`.
pub fn create_overlay(loc: &QemuLocator, overlay: &Path, backing: &str) -> Result<()> {
    run(loc, os!["create", "-f", "qcow2", "-F", "qcow2", "-b", backing, overlay]).map(|_| ())
}

pub fn resize(loc: &QemuLocator, path: &Path, gb: u32) -> Result<()> {
    run(loc, os!["resize", path, &format!("{gb}G")]).map(|_| ())
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub ok: bool,
    pub corruptions: u64,
    pub leaks: u64,
    pub errors: u64,
    pub repaired: bool,
    pub message: String,
}

/// Controleer (en optioneel herstel) een qcow2-schijf.
pub fn check(loc: &QemuLocator, path: &Path, repair: bool) -> Result<CheckReport> {
    let mut cmd = background_cmd(loc.img()?);
    cmd.args(["check", "--output=json"]);
    if repair {
        cmd.args(["-r", "all"]);
    }
    // qemu-img check geeft exitcode 2/3 bij gevonden fouten; JSON staat dan nog op stdout.
    let out = cmd.arg(path).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| {
        Error::Qemu(String::from_utf8_lossy(&out.stderr).trim().to_string())
    })?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let (corruptions, leaks, errors) = (n("corruptions"), n("leaks"), n("check-errors"));
    let fixed = n("corruptions-fixed") + n("leaks-fixed");
    let ok = corruptions == 0 && errors == 0 && (leaks == 0 || repair);
    let message = match (ok, corruptions + leaks + errors) {
        (true, 0) => "Schijf is in orde.".to_string(),
        (true, _) => format!("{fixed} probleem/problemen hersteld."),
        (false, _) if repair => format!("Niet alles kon hersteld worden: {corruptions} beschadigd, {errors} fouten."),
        (false, _) => format!("{corruptions} beschadigd, {leaks} lekken, {errors} fouten. Herstel aanbevolen."),
    };
    Ok(CheckReport { ok, corruptions, leaks, errors, repaired: repair && fixed > 0, message })
}
