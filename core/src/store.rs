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
        vm.id = self.unique_id(&vm.name);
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

    /// Verwijder een VM en ruim daarna ongebruikte basisschijven op.
    pub fn delete_and_gc(&self, id: &str, locator: &QemuLocator) -> Result<()> {
        self.delete(id)?;
        // Opruimen is best-effort: bij twijfel blijft een basis liever staan.
        let _ = self.gc_bases(locator);
        Ok(())
    }

    fn bases_dir(&self) -> PathBuf {
        self.root.join(".bases")
    }

    /// Instellingen wijzigen. Een grotere schijf wordt meteen vergroot;
    /// verkleinen kan niet (dat zou data vernietigen).
    pub fn update(&self, new: &VmConfig, locator: &QemuLocator) -> Result<VmConfig> {
        let old = self.get(&new.id)?;
        new.validate().map_err(Error::Invalid)?;
        if new.arch != old.arch {
            return Err(Error::Invalid("de architectuur van een bestaande VM kan niet veranderen".into()));
        }
        if new.disk_gb < old.disk_gb {
            return Err(Error::Invalid("een schijf verkleinen kan niet; maak eventueel een nieuwe VM".into()));
        }
        if new.disk_gb > old.disk_gb {
            crate::disk::resize(locator, &self.disk_path(&new.id), new.disk_gb)?;
        }
        let mut cfg = new.clone();
        cfg.cloned_from = old.cloned_from; // niet door de gebruiker te wijzigen
        self.save(&cfg)?;
        Ok(cfg)
    }

    fn unique_id(&self, name: &str) -> String {
        let base = crate::vm::slugify(name);
        let mut id = base.clone();
        let mut n = 2;
        while self.vm_dir(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// Kloon een VM.
    ///
    /// - Volledig: zelfstandige kopie (los van het origineel).
    /// - Gekoppeld: neemt bijna geen ruimte in. De huidige schijf van het origineel
    ///   wordt een alleen-lezen basis in `.bases/`; origineel en kloon krijgen elk
    ///   een eigen overlay erop. Zo kan geen van beide de ander beschadigen.
    pub fn clone_vm(&self, id: &str, new_name: &str, linked: bool, locator: &QemuLocator) -> Result<VmConfig> {
        let src = self.get(id)?;
        let mut vm = src.clone();
        vm.name = new_name.trim().to_string();
        vm.id = self.unique_id(&vm.name);
        vm.cloned_from = Some(src.id.clone());
        vm.validate().map_err(Error::Invalid)?;

        let src_disk = self.disk_path(id);
        let new_dir = self.vm_dir(&vm.id);
        fs::create_dir_all(&new_dir)?;
        let result = (|| -> Result<()> {
            if linked {
                if !self.list_snapshots(id, locator)?.is_empty() {
                    return Err(Error::Invalid(
                        "een gekoppelde kloon kan niet van een VM met snapshots; maak een volledige kloon".into(),
                    ));
                }
                fs::create_dir_all(self.bases_dir())?;
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                let base_name = format!("{id}-{stamp}.qcow2");
                let base = self.bases_dir().join(&base_name);
                fs::rename(&src_disk, &base)?;
                let rel = format!("../.bases/{base_name}");
                if let Err(e) = crate::disk::create_overlay(locator, &src_disk, &rel) {
                    let _ = fs::rename(&base, &src_disk); // origineel herstellen
                    return Err(e);
                }
                crate::disk::create_overlay(locator, &self.disk_path(&vm.id), &rel)?;
                let mut perm = fs::metadata(&base)?.permissions();
                perm.set_readonly(true);
                fs::set_permissions(&base, perm)?;
            } else {
                crate::disk::convert(locator, &src_disk, &self.disk_path(&vm.id), crate::disk::ExportFormat::Qcow2)?;
            }
            // UEFI-instellingen meenemen; de TPM krijgt de kloon nieuw (eigen identiteit).
            for f in ["efivars.fd", "efivars-secure.fd"] {
                let p = self.vm_dir(id).join(f);
                if p.is_file() {
                    fs::copy(&p, new_dir.join(f))?;
                }
            }
            self.save(&vm)
        })();
        if let Err(e) = result {
            let _ = fs::remove_dir_all(&new_dir);
            return Err(e);
        }
        Ok(vm)
    }

    /// Verwijder basisschijven die door geen enkele VM meer gebruikt worden.
    pub fn gc_bases(&self, locator: &QemuLocator) -> Result<Vec<PathBuf>> {
        let dir = self.bases_dir();
        if !dir.is_dir() {
            return Ok(vec![]);
        }
        let mut used = std::collections::HashSet::new();
        for vm in self.list()? {
            for f in crate::disk::backing_chain(locator, &self.disk_path(&vm.id))? {
                used.insert(f);
            }
        }
        let mut removed = Vec::new();
        for e in fs::read_dir(&dir)? {
            let p = fs::canonicalize(e?.path())?;
            if !used.contains(&p) {
                let mut perm = fs::metadata(&p)?.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perm.set_readonly(false);
                fs::set_permissions(&p, perm)?;
                fs::remove_file(&p)?;
                removed.push(p);
            }
        }
        Ok(removed)
    }

    /// Exporteer de schijf naar een formaat van een andere hypervisor.
    pub fn export_disk(&self, id: &str, dest: &Path, fmt: crate::disk::ExportFormat, locator: &QemuLocator) -> Result<()> {
        if dest.exists() {
            return Err(Error::Invalid(format!("{} bestaat al", dest.display())));
        }
        crate::disk::convert(locator, &self.disk_path(id), dest, fmt)
    }

    /// Zet een snapshot terug, maar maak eerst automatisch een vangnet-snapshot
    /// van de huidige toestand. Geeft de naam van het vangnet terug.
    pub fn apply_snapshot_safely(&self, id: &str, name: &str, locator: &QemuLocator) -> Result<String> {
        let safety = safety_snapshot_name();
        self.offline_snapshot(id, "create", &safety, locator)?;
        self.offline_snapshot(id, "apply", name, locator)?;
        Ok(safety)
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

/// Naam voor een automatische vangnet-snapshot, b.v. "auto-1762425600".
pub fn safety_snapshot_name() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("auto-{t}")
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
