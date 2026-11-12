//! Uitwisselmap per VM: bestanden die je op het VM-venster sleept worden daarheen
//! gekopieerd, en de VM ziet de map als gedeelde map "Uitwisselen" (WebDAV of
//! 9p, zoals elke andere gedeelde map). Zo werkt slepen in beide richtingen
//! zonder extra drivers in de guest.

use std::fs;
use std::path::{Path, PathBuf};

use crate::vm::{SharedFolder, VmConfig};
use crate::{Error, Result};

pub const SHARE_NAME: &str = "Uitwisselen";
/// Grenzen tegen per ongeluk slepen van een hele schijf.
const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 16;

/// Map van de uitwisselmap in de VM-map.
pub fn dir_for(vm_dir: &Path) -> PathBuf {
    vm_dir.join("uitwisselen")
}

/// De VM met de uitwisselmap als extra gedeelde map (de map wordt aangemaakt).
pub fn with_exchange_share(vm: &VmConfig, vm_dir: &Path) -> Result<VmConfig> {
    let dir = dir_for(vm_dir);
    fs::create_dir_all(&dir)?;
    let mut out = vm.clone();
    if !out.shares.iter().any(|s| s.name.eq_ignore_ascii_case(SHARE_NAME)) {
        out.shares.push(SharedFolder { name: SHARE_NAME.into(), path: dir, read_only: false });
    }
    Ok(out)
}

fn free_name(dest: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dest.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| dest.join(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .expect("oneindige reeks")
}

fn copy_tree(src: &Path, dst: &Path, depth: usize, count: &mut usize) -> Result<()> {
    // Koppelingen worden niet gevolgd: die kunnen buiten de gesleepte map wijzen.
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        if depth > MAX_DEPTH {
            return Err(Error::Invalid("de map is te diep om te kopiëren".into()));
        }
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()), depth + 1, count)?;
        }
    } else if meta.is_file() {
        *count += 1;
        if *count > MAX_FILES {
            return Err(Error::Invalid("te veel bestanden om in één keer te kopiëren".into()));
        }
        fs::copy(src, dst)?;
    }
    Ok(())
}

/// Kopieert gesleepte bestanden en mappen naar de uitwisselmap. Geeft de
/// namen terug waaronder ze er nu staan. Bestaande bestanden blijven staan.
pub fn copy_in(vm_dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let dest = dir_for(vm_dir);
    fs::create_dir_all(&dest)?;
    let dest_canon = fs::canonicalize(&dest)?;
    let mut names = Vec::new();
    let mut count = 0usize;
    for p in paths {
        let name = p.file_name().ok_or_else(|| Error::Invalid(format!("geen bestandsnaam: {}", p.display())))?;
        // Niet de uitwisselmap in zichzelf kopiëren.
        if fs::canonicalize(p).is_ok_and(|c| c.starts_with(&dest_canon) || dest_canon.starts_with(&c)) {
            continue;
        }
        let target = free_name(&dest, name);
        copy_tree(p, &target, 0, &mut count)?;
        names.push(target.file_name().unwrap_or_default().to_string_lossy().into_owned());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_files_and_folders_without_overwriting() {
        let d = tempfile::tempdir().unwrap();
        let vm_dir = d.path().join("vm");
        let src = d.path().join("bron");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "een").unwrap();
        fs::write(src.join("sub/b.txt"), "twee").unwrap();
        let names = copy_in(&vm_dir, &[src.join("a.txt"), src.clone()]).unwrap();
        assert_eq!(names, vec!["a.txt", "bron"]);
        assert_eq!(fs::read_to_string(dir_for(&vm_dir).join("bron/sub/b.txt")).unwrap(), "twee");
        // Nog een keer: nieuwe naam, niets overschreven.
        fs::write(src.join("a.txt"), "nieuw").unwrap();
        let again = copy_in(&vm_dir, &[src.join("a.txt")]).unwrap();
        assert_eq!(again, vec!["a (2).txt"]);
        assert_eq!(fs::read_to_string(dir_for(&vm_dir).join("a.txt")).unwrap(), "een");
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinks_or_copy_itself() {
        let d = tempfile::tempdir().unwrap();
        let vm_dir = d.path().join("vm");
        let secret = d.path().join("geheim.txt");
        fs::write(&secret, "geheim").unwrap();
        let src = d.path().join("bron");
        fs::create_dir_all(&src).unwrap();
        std::os::unix::fs::symlink(&secret, src.join("link")).unwrap();
        fs::write(src.join("ok.txt"), "ok").unwrap();
        copy_in(&vm_dir, &[src.clone()]).unwrap();
        assert!(dir_for(&vm_dir).join("bron/ok.txt").is_file());
        assert!(!dir_for(&vm_dir).join("bron/link").exists());
        // De uitwisselmap zelf slepen doet niets.
        assert!(copy_in(&vm_dir, &[dir_for(&vm_dir)]).unwrap().is_empty());
    }

    #[test]
    fn adds_the_share_once() {
        let d = tempfile::tempdir().unwrap();
        let mut vm = crate::templates::find("linux-x86").unwrap().instantiate("X");
        vm.exchange = true;
        let a = with_exchange_share(&vm, d.path()).unwrap();
        assert_eq!(a.shares.len(), 1);
        assert_eq!(a.shares[0].name, SHARE_NAME);
        assert!(a.validate().is_ok());
        let b = with_exchange_share(&a, d.path()).unwrap();
        assert_eq!(b.shares.len(), 1);
    }
}
