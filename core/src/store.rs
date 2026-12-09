//! Storage of VMs on disk: one folder per VM with `vm.json` and `disk.qcow2`.
//!
//! Standaardlocaties:
//! - Windows: %APPDATA%\YorVM\vms
//! - macOS:   ~/Library/Application Support/YorVM/vms
//! - Linux:   ~/.local/share/YorVM/vms

use std::fs;
use std::path::{Path, PathBuf};

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::disk::KeyFile;
use crate::qemu::QemuLocator;
use crate::vm::VmConfig;
use crate::{Error, Result, APP_NAME};

/// One snapshot in the tree.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SnapNode {
    pub name: String,
    /// Snapshot this one is based on (`None` = root)
    pub parent: Option<String>,
    /// Unix-tijd
    pub date: u64,
    /// "You are here": the VM continues from this snapshot.
    pub current: bool,
    /// Automatische vangnet-snapshot
    pub auto: bool,
    /// Also contains the working memory (made live)
    pub with_memory: bool,
}

/// What QEMU does not keep track of: which snapshot is the parent of which.
#[derive(Debug, Default, Serialize, Deserialize)]
struct SnapMeta {
    current: Option<String>,
    parents: HashMap<String, Option<String>>,
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn default_location() -> Result<Self> {
        let base = dirs::data_dir().ok_or_else(|| Error::Invalid("no data folder found".into()))?;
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
            if p.is_file()
                && let Ok(vm) = serde_json::from_str::<VmConfig>(&fs::read_to_string(&p)?) {
                    out.push(vm);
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

    /// Create a new VM: choose a unique id, save the config, make the disk.
    pub fn create(&self, vm: VmConfig, locator: &QemuLocator) -> Result<VmConfig> {
        self.create_with_password(vm, locator, None)
    }

    /// Like `create`; with a password the disk is encrypted straight away.
    pub fn create_with_password(&self, mut vm: VmConfig, locator: &QemuLocator, password: Option<&str>) -> Result<VmConfig> {
        vm.validate().map_err(Error::Invalid)?;
        vm.encrypted = password.is_some();
        vm.id = self.unique_id(&vm.name);
        self.save(&vm)?;
        let made = match password {
            Some(pw) => KeyFile::new(&self.vm_dir(&vm.id), pw)
                .and_then(|k| crate::disk::create_encrypted(locator, &self.disk_path(&vm.id), vm.disk_gb, &k)),
            None => crate::qemu::create_disk(locator, &self.disk_path(&vm.id), vm.disk_gb),
        };
        if let Err(e) = made {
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

    /// Delete a VM and then clean up unused base disks.
    pub fn delete_and_gc(&self, id: &str, locator: &QemuLocator) -> Result<()> {
        self.delete(id)?;
        // Cleaning up is best-effort: when in doubt a base rather stays.
        let _ = self.gc_bases(locator);
        Ok(())
    }

    fn bases_dir(&self) -> PathBuf {
        self.root.join(".bases")
    }

    /// Key file for an encrypted VM; `None` for a normal VM.
    /// A wrong password gives "wrong password" during the operation itself
    /// (checking separately would double the slow unlocking).
    pub fn key_for(&self, vm: &VmConfig, password: Option<&str>, _locator: &QemuLocator) -> Result<Option<KeyFile>> {
        if !vm.encrypted {
            return Ok(None);
        }
        let pw = password.filter(|p| !p.is_empty()).ok_or_else(|| Error::Invalid("this VM is encrypted: password needed".into()))?;
        Ok(Some(KeyFile::new(&self.vm_dir(&vm.id), pw)?))
    }

    /// Change settings. A larger disk is enlarged straight away;
    /// shrinking is not possible (that would destroy data).
    pub fn update(&self, new: &VmConfig, locator: &QemuLocator) -> Result<VmConfig> {
        self.update_with_password(new, locator, None)
    }

    pub fn update_with_password(&self, new: &VmConfig, locator: &QemuLocator, password: Option<&str>) -> Result<VmConfig> {
        let old = self.get(&new.id)?;
        new.validate().map_err(Error::Invalid)?;
        if new.arch != old.arch {
            return Err(Error::Invalid("the architecture of an existing VM cannot change".into()));
        }
        if new.disk_gb < old.disk_gb {
            return Err(Error::Invalid("a disk cannot be shrunk; create a new VM instead if needed".into()));
        }
        if new.disk_gb > old.disk_gb {
            let key = self.key_for(&old, password, locator)?;
            crate::disk::resize_with_key(locator, &self.disk_path(&new.id), key.as_ref(), new.disk_gb)?;
        }
        let mut cfg = new.clone();
        // Not changeable by the user through settings:
        cfg.cloned_from = old.cloned_from;
        cfg.encrypted = old.encrypted;
        cfg.unattended_pending = old.unattended_pending;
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

    /// Clone a VM.
    ///
    /// - Full: independent copy (separate from the original).
    /// - Linked: takes almost no space. The current disk of the original
    ///   becomes a read-only base in `.bases/`; original and clone each get
    ///   their own overlay on top. That way neither can damage the other.
    pub fn clone_vm(&self, id: &str, new_name: &str, linked: bool, locator: &QemuLocator) -> Result<VmConfig> {
        self.clone_vm_with_password(id, new_name, linked, locator, None)
    }

    /// Clone; an encrypted VM stays encrypted (same password).
    pub fn clone_vm_with_password(&self, id: &str, new_name: &str, linked: bool, locator: &QemuLocator, password: Option<&str>) -> Result<VmConfig> {
        let src = self.get(id)?;
        if linked && src.encrypted {
            return Err(Error::Invalid("from an encrypted VM only a full clone can be made".into()));
        }
        let key = self.key_for(&src, password, locator)?;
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
                        "a linked clone cannot be made from a VM with snapshots; make a full clone".into(),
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
            } else if let Some(k) = &key {
                crate::disk::recode(locator, &src_disk, Some(k), &self.disk_path(&vm.id), Some(k))?;
            } else {
                crate::disk::convert(locator, &src_disk, &self.disk_path(&vm.id), crate::disk::ExportFormat::Qcow2)?;
            }
            // Take the UEFI settings along; the clone gets a new TPM (its own identity).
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

    /// Delete base disks that no VM uses any more.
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

    /// Export the disk to a format of another hypervisor.
    pub fn export_disk(&self, id: &str, dest: &Path, fmt: crate::disk::ExportFormat, locator: &QemuLocator) -> Result<()> {
        self.export_disk_with_password(id, dest, fmt, locator, None)
    }

    /// Export; an encrypted disk is decrypted in the process (other
    /// hypervisors cannot read QEMU encryption).
    pub fn export_disk_with_password(&self, id: &str, dest: &Path, fmt: crate::disk::ExportFormat, locator: &QemuLocator, password: Option<&str>) -> Result<()> {
        if dest.exists() {
            return Err(Error::Invalid(format!("{} already exists", dest.display())));
        }
        let key = self.key_for(&self.get(id)?, password, locator)?;
        crate::disk::convert_with_key(locator, &self.disk_path(id), key.as_ref(), dest, fmt)
    }

    /// Encrypt (or decrypt) the disk of an existing VM.
    /// Snapshots cannot come along (qemu-img convert does not copy them), so they
    /// must go first; the user decides.
    pub fn set_encryption(&self, id: &str, encrypt: bool, password: &str, locator: &QemuLocator) -> Result<VmConfig> {
        let mut vm = self.get(id)?;
        if vm.encrypted == encrypt {
            return Ok(vm);
        }
        if !self.list_snapshots(id, locator)?.is_empty() {
            return Err(Error::Invalid("delete all snapshots first (they cannot come along when encrypting)".into()));
        }
        let key = if encrypt {
            KeyFile::new(&self.vm_dir(id), password)?
        } else {
            self.key_for(&vm, Some(password), locator)?.expect("encrypted VM has a key")
        };
        let disk = self.disk_path(id);
        let tmp = self.vm_dir(id).join("disk.recode.qcow2");
        let _ = fs::remove_file(&tmp);
        let res = if encrypt {
            crate::disk::recode(locator, &disk, None, &tmp, Some(&key))
        } else {
            crate::disk::recode(locator, &disk, Some(&key), &tmp, None)
        };
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        // First the new disk in its place; only then the config.
        fs::rename(&tmp, &disk)?;
        vm.encrypted = encrypt;
        self.save(&vm)?;
        // A linked clone is now independent; clean up the unused base.
        let _ = self.gc_bases(locator);
        Ok(vm)
    }

    /// Restore a snapshot, but first make a safety snapshot automatically
    /// of the current state. Returns the name of the safety snapshot.
    pub fn apply_snapshot_safely(&self, id: &str, name: &str, locator: &QemuLocator) -> Result<String> {
        self.apply_snapshot_safely_with_password(id, name, locator, None)
    }

    pub fn apply_snapshot_safely_with_password(&self, id: &str, name: &str, locator: &QemuLocator, password: Option<&str>) -> Result<String> {
        let safety = safety_snapshot_name();
        self.offline_snapshot_with_password(id, "create", &safety, locator, password)?;
        self.offline_snapshot_with_password(id, "apply", name, locator, password)?;
        Ok(safety)
    }

    /// Snapshots of a powered-off VM (reads the qcow2 via qemu-img;
    /// also works without password for an encrypted disk).
    pub fn list_snapshots(&self, id: &str, locator: &QemuLocator) -> Result<Vec<String>> {
        Ok(crate::disk::info(locator, &self.disk_path(id))?.snapshots.into_iter().map(|s| s.name).collect())
    }

    /// Offline snapshot actions: "create" (-c), "apply" (-a) or "delete" (-d).
    pub fn offline_snapshot(&self, id: &str, action: &str, name: &str, locator: &QemuLocator) -> Result<()> {
        self.offline_snapshot_with_password(id, action, name, locator, None)
    }

    pub fn offline_snapshot_with_password(&self, id: &str, action: &str, name: &str, locator: &QemuLocator, password: Option<&str>) -> Result<()> {
        crate::qmp::check_name(name)?;
        let flag = match action {
            "create" => "-c",
            "apply" => "-a",
            "delete" => "-d",
            _ => return Err(Error::Invalid(format!("onbekende actie {action}"))),
        };
        let key = self.key_for(&self.get(id)?, password, locator)?;
        crate::disk::snapshot_op(locator, &self.disk_path(id), key.as_ref(), flag, name)?;
        self.snapshot_event(id, action, name);
        Ok(())
    }

    fn snap_meta_path(&self, id: &str) -> PathBuf {
        self.vm_dir(id).join("snapshots.json")
    }

    fn snap_meta(&self, id: &str) -> SnapMeta {
        fs::read_to_string(self.snap_meta_path(id)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Keep the tree up to date after a snapshot action (also for live snapshots via QMP).
    /// Best-effort: an error here must never make the snapshot itself fail.
    pub fn snapshot_event(&self, id: &str, action: &str, name: &str) {
        let mut m = self.snap_meta(id);
        match action {
            "create" => {
                let parent = m.current.clone();
                m.parents.insert(name.to_string(), parent);
                m.current = Some(name.to_string());
            }
            "apply" => m.current = Some(name.to_string()),
            "delete" => {
                let parent = m.parents.remove(name).flatten();
                for p in m.parents.values_mut() {
                    if p.as_deref() == Some(name) {
                        *p = parent.clone();
                    }
                }
                if m.current.as_deref() == Some(name) {
                    m.current = parent;
                }
            }
            _ => return,
        }
        if let Ok(s) = serde_json::to_string_pretty(&m) {
            let _ = fs::write(self.snap_meta_path(id), s);
        }
    }

    /// All snapshots with their parent, for the snapshot tree in the app.
    pub fn snapshot_tree(&self, id: &str, locator: &QemuLocator) -> Result<Vec<SnapNode>> {
        let mut snaps = crate::disk::info(locator, &self.disk_path(id))?.snapshots;
        snaps.sort_by_key(|s| s.date);
        let m = self.snap_meta(id);
        let names: std::collections::HashSet<&str> = snaps.iter().map(|s| s.name.as_str()).collect();
        let mut prev_unknown: Option<String> = None;
        let mut out = Vec::new();
        for s in &snaps {
            let parent = match m.parents.get(&s.name) {
                // Parent no longer exists (e.g. deleted outside YorVM): root.
                Some(p) => p.clone().filter(|p| names.contains(p.as_str())),
                // Snapshots from before the tree: one after another in order.
                None => prev_unknown.clone(),
            };
            if !m.parents.contains_key(&s.name) {
                prev_unknown = Some(s.name.clone());
            }
            out.push(SnapNode {
                current: m.current.as_deref() == Some(&s.name),
                auto: s.name.starts_with("auto-"),
                name: s.name.clone(),
                parent,
                date: s.date,
                with_memory: s.with_memory,
            });
        }
        Ok(out)
    }
}

/// Name for an automatic safety snapshot, e.g. "auto-1762425600".
pub fn safety_snapshot_name() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("auto-{t}")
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
    fn snapshot_tree_tracks_branches() {
        let loc = QemuLocator::default();
        if loc.img().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path()).unwrap();
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Boom");
        vm.disk_gb = 1;
        let vm = store.create(vm, &loc).unwrap();
        let snap = |a: &str, n: &str| store.offline_snapshot(&vm.id, a, n, &loc).unwrap();
        snap("create", "basis");
        snap("create", "tak-a");
        snap("apply", "basis");
        snap("create", "tak-b");
        let tree = store.snapshot_tree(&vm.id, &loc).unwrap();
        let parent = |n: &str| tree.iter().find(|x| x.name == n).unwrap().parent.clone();
        assert_eq!(parent("basis"), None);
        assert_eq!(parent("tak-a").as_deref(), Some("basis"));
        assert_eq!(parent("tak-b").as_deref(), Some("basis"));
        assert!(tree.iter().find(|x| x.name == "tak-b").unwrap().current);
        // Remove the trunk: branches become roots, "you are here" stays.
        snap("delete", "basis");
        let tree = store.snapshot_tree(&vm.id, &loc).unwrap();
        assert!(tree.iter().all(|x| x.parent.is_none()));
        assert!(tree.iter().find(|x| x.name == "tak-b").unwrap().current);
    }

    #[test]
    fn encrypted_vm_lifecycle() {
        let loc = QemuLocator::default();
        if loc.img().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path()).unwrap();
        let mut vm = templates::find("linux-x86").unwrap().instantiate("Kluis");
        vm.disk_gb = 1;
        let vm = store.create_with_password(vm, &loc, Some("Correct paard 1")).unwrap();
        assert!(vm.encrypted && crate::disk::info(&loc, &store.disk_path(&vm.id)).unwrap().encrypted);
        // Without or with a wrong password: refused.
        assert!(store.offline_snapshot(&vm.id, "create", "s1", &loc).is_err());
        let e = store.offline_snapshot_with_password(&vm.id, "create", "s1", &loc, Some("fout")).unwrap_err();
        assert!(e.to_string().contains("wrong password"), "{e}");
        store.offline_snapshot_with_password(&vm.id, "create", "s1", &loc, Some("Correct paard 1")).unwrap();
        assert_eq!(store.list_snapshots(&vm.id, &loc).unwrap(), vec!["s1"]);
        // Clone stays encrypted; a linked clone is not possible.
        assert!(store.clone_vm_with_password(&vm.id, "K2", true, &loc, Some("Correct paard 1")).is_err());
        let k = store.clone_vm_with_password(&vm.id, "K3", false, &loc, Some("Correct paard 1")).unwrap();
        assert!(crate::disk::info(&loc, &store.disk_path(&k.id)).unwrap().encrypted);
        // Decrypting is only possible without snapshots.
        assert!(store.set_encryption(&vm.id, false, "Correct paard 1", &loc).is_err());
        store.offline_snapshot_with_password(&vm.id, "delete", "s1", &loc, Some("Correct paard 1")).unwrap();
        let plain = store.set_encryption(&vm.id, false, "Correct paard 1", &loc).unwrap();
        assert!(!plain.encrypted && !crate::disk::info(&loc, &store.disk_path(&vm.id)).unwrap().encrypted);
        let again = store.set_encryption(&vm.id, true, "nieuw wachtwoord", &loc).unwrap();
        assert!(again.encrypted);
        store.offline_snapshot_with_password(&vm.id, "create", "s2", &loc, Some("nieuw wachtwoord")).unwrap();
        // No key files left behind.
        let leftovers: Vec<_> = fs::read_dir(store.vm_dir(&vm.id)).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".key-")).collect();
        assert!(leftovers.is_empty());
    }
}
