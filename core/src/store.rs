//! Opslag van VM's op schijf: één map per VM met `vm.json` en `disk.qcow2`.
//!
//! Standaardlocaties:
//! - Windows: %APPDATA%\YorVM\vms
//! - macOS:   ~/Library/Application Support/YorVM/vms
//! - Linux:   ~/.local/share/YorVM/vms

use std::fs;
use std::path::{Path, PathBuf};

use crate::qemu::QemuLocator;
use crate::vm::VmConfig;
use crate::{Error, Result, APP_NAME};

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn default_location() -> Result<Self> {
        let base = dirs::data_dir().ok_or_else(|| Error::Invalid("geen data-map gevonden".into()))?;
        Self::at(base.join(APP_NAME).join("vms"))
    }

    pub fn at(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Store { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn vm_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn disk_path(&self, id: &str) -> PathBuf {
        self.vm_dir(id).join("disk.qcow2")
    }

    pub fn list(&self) -> Result<Vec<VmConfig>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let p = entry?.path().join("vm.json");
            if p.is_file() {
                if let Ok(vm) = serde_json::from_str::<VmConfig>(&fs::read_to_string(&p)?) {
                    out.push(vm);
                }
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Result<VmConfig> {
        let p = self.vm_dir(id).join("vm.json");
        let s = fs::read_to_string(&p).map_err(|_| Error::NotFound(id.into()))?;
        Ok(serde_json::from_str(&s)?)
    }

    pub fn save(&self, vm: &VmConfig) -> Result<()> {
        vm.validate().map_err(Error::Invalid)?;
        let dir = self.vm_dir(&vm.id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("vm.json"), serde_json::to_string_pretty(vm)?)?;
        Ok(())
    }

    /// Nieuwe VM aanmaken: unieke id kiezen, config opslaan, schijf maken.
    pub fn create(&self, mut vm: VmConfig, locator: &QemuLocator) -> Result<VmConfig> {
        vm.validate().map_err(Error::Invalid)?;
        let base = vm.id.clone();
        let mut n = 2;
        while self.vm_dir(&vm.id).exists() {
            vm.id = format!("{base}-{n}");
            n += 1;
        }
        self.save(&vm)?;
        if let Err(e) = crate::qemu::create_disk(locator, &self.disk_path(&vm.id), vm.disk_gb) {
            let _ = fs::remove_dir_all(self.vm_dir(&vm.id));
            return Err(e);
        }
        Ok(vm)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let dir = self.vm_dir(id);
        if !dir.join("vm.json").is_file() {
            return Err(Error::NotFound(id.into()));
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    /// Snapshots van een uitgeschakelde VM (leest de qcow2 via qemu-img).
    pub fn list_snapshots(&self, id: &str, locator: &QemuLocator) -> Result<Vec<String>> {
        let out = crate::qemu::background_cmd(locator.img()?)
            .args(["snapshot", "-U", "-l"])
            .arg(self.disk_path(id))
            .output()?;
        if !out.status.success() {
            return Err(Error::Qemu(String::from_utf8_lossy(&out.stderr).into()));
        }
        Ok(parse_snapshot_list(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Offline snapshot-acties: "create" (-c), "apply" (-a) of "delete" (-d).
    pub fn offline_snapshot(&self, id: &str, action: &str, name: &str, locator: &QemuLocator) -> Result<()> {
        crate::qmp::check_name(name)?;
        let flag = match action {
            "create" => "-c",
            "apply" => "-a",
            "delete" => "-d",
            _ => return Err(Error::Invalid(format!("onbekende actie {action}"))),
        };
        let out = crate::qemu::background_cmd(locator.img()?)
            .args(["snapshot", flag, name])
            .arg(self.disk_path(id))
            .output()?;
        if !out.status.success() {
            return Err(Error::Qemu(String::from_utf8_lossy(&out.stderr).into()));
        }
        Ok(())
    }
}

/// Parseert de tabel van `qemu-img snapshot -l`.
fn parse_snapshot_list(s: &str) -> Vec<String> {
    s.lines()
        .skip_while(|l| !l.trim_start().starts_with("ID"))
        .skip(1)
        .filter_map(|l| l.split_whitespace().nth(1).map(String::from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates;

    #[test]
    fn save_list_get_delete() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path()).unwrap();
        let vm = templates::find("linux-x86").unwrap().instantiate("Ubuntu Test");
        store.save(&vm).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert_eq!(store.get("ubuntu-test").unwrap(), vm);
        store.delete("ubuntu-test").unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn parses_qemu_img_output() {
        let out = "Snapshot list:\nID        TAG               VM SIZE                DATE     VM CLOCK     ICOUNT\n1         schoon            0 B 2026-11-06 10:00:00 00:00:00.000          0\n2         na-update     512 MiB 2026-11-06 11:00:00 00:12:01.000          0\n";
        assert_eq!(parse_snapshot_list(out), vec!["schoon", "na-update"]);
    }
}
