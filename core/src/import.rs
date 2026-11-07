//! VM's importeren uit VirtualBox, VMware en andere hypervisors.
//!
//! Ondersteund:
//! - `.ova` / `.ovf`  (export van VirtualBox, VMware, Proxmox, ...)
//! - `.vbox`          (VirtualBox-machine)
//! - `.vmx`           (VMware Workstation/Fusion-machine)
//! - losse schijven:  `.vdi`, `.vmdk`, `.vhd`, `.vhdx`, `.qcow2`, `.img`, `.raw`
//!
//! Instellingen (naam, CPU's, geheugen, UEFI, type besturingssysteem) worden
//! uit het configuratiebestand gelezen; de schijf wordt naar qcow2 omgezet.
//! Het origineel wordt nooit aangepast.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::disk::{self, ExportFormat};
use crate::qemu::QemuLocator;
use crate::store::Store;
use crate::templates;
use crate::vm::VmConfig;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Ova,
    Ovf,
    VirtualBox,
    Vmware,
    Disk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GuestFamily {
    Windows,
    Linux,
    Other,
}

/// Wat er geïmporteerd gaat worden (getoond aan de gebruiker vóór het importeren).
#[derive(Debug, Clone, Serialize)]
pub struct ImportPlan {
    pub kind: SourceKind,
    pub name: String,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u32>,
    pub uefi: bool,
    pub family: GuestFamily,
    /// Schijven in de bron; de eerste wordt de hoofdschijf.
    pub disks: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

const DISK_EXT: &[&str] = &["vdi", "vmdk", "vhd", "vhdx", "qcow2", "qcow", "img", "raw"];

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn family_from(hint: &str) -> GuestFamily {
    let h = hint.to_ascii_lowercase();
    if h.contains("win") {
        GuestFamily::Windows
    } else if ["linux", "ubuntu", "debian", "fedora", "centos", "rhel", "suse", "arch", "mint", "gentoo", "kali"]
        .iter()
        .any(|k| h.contains(k))
    {
        GuestFamily::Linux
    } else {
        GuestFamily::Other
    }
}

/// Bekijk een bronbestand en bepaal wat er geïmporteerd wordt.
/// `scratch` is een map waar een .ova uitgepakt mag worden.
pub fn inspect(path: &Path, scratch: &Path) -> Result<ImportPlan> {
    if !path.is_file() {
        return Err(Error::Invalid(format!("bestand niet gevonden: {}", path.display())));
    }
    match ext(path).as_str() {
        "ova" => {
            fs::create_dir_all(scratch)?;
            let files = untar(path, scratch)?;
            let ovf = files
                .iter()
                .find(|f| ext(f) == "ovf")
                .ok_or_else(|| Error::Invalid("geen .ovf gevonden in de .ova".into()))?;
            let mut plan = parse_ovf(ovf)?;
            plan.kind = SourceKind::Ova;
            Ok(plan)
        }
        "ovf" => parse_ovf(path),
        "vbox" => parse_vbox(path),
        "vmx" => parse_vmx(path),
        e if DISK_EXT.contains(&e) => Ok(ImportPlan {
            kind: SourceKind::Disk,
            name: path.file_stem().and_then(|s| s.to_str()).unwrap_or("Geïmporteerd").to_string(),
            cpus: None,
            memory_mb: None,
            uefi: false,
            family: family_from(&path.display().to_string()),
            disks: vec![path.to_path_buf()],
            warnings: vec![],
        }),
        other => Err(Error::Invalid(format!("onbekend bestandstype .{other}"))),
    }
}

/// Voer de import uit: nieuwe VM aanmaken en de schijf omzetten naar qcow2.
pub fn import(plan: &ImportPlan, name: &str, store: &Store, loc: &QemuLocator) -> Result<VmConfig> {
    let src = plan.disks.first().ok_or_else(|| Error::Invalid("de bron bevat geen schijf".into()))?;
    if !src.is_file() {
        return Err(Error::Invalid(format!("schijfbestand niet gevonden: {}", src.display())));
    }
    let tpl = match plan.family {
        GuestFamily::Windows => "windows10",
        _ => "linux-x86",
    };
    let mut vm = templates::find(tpl).expect("template bestaat").instantiate(name);
    if let Some(c) = plan.cpus {
        vm.cpus = c.clamp(1, 256);
    }
    if let Some(m) = plan.memory_mb {
        vm.memory_mb = m.max(128);
    }
    vm.uefi = plan.uefi;
    vm.windows_guest = plan.family == GuestFamily::Windows;
    vm.notes = format!("Geïmporteerd uit {}", src.display());
    let info = disk::info(loc, src)?;
    vm.disk_gb = info.virtual_gb();

    // VM-map aanmaken zonder lege schijf; daarna de geconverteerde schijf erin.
    vm.id = {
        let base = crate::vm::slugify(name);
        let mut id = base.clone();
        let mut n = 2;
        while store.vm_dir(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    };
    store.save(&vm)?;
    if let Err(e) = disk::convert(loc, src, &store.disk_path(&vm.id), ExportFormat::Qcow2) {
        let _ = fs::remove_dir_all(store.vm_dir(&vm.id));
        return Err(e);
    }
    Ok(vm)
}

// ---------------------------------------------------------------- OVF / OVA

fn parse_ovf(path: &Path) -> Result<ImportPlan> {
    let text = fs::read_to_string(path)?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| Error::Invalid(format!("ongeldige OVF: {e}")))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let local = |n: roxmltree::Node, name: &str| n.is_element() && n.tag_name().name() == name;
    let attr = |n: roxmltree::Node, name: &str| {
        n.attributes().find(|a| a.name() == name).map(|a| a.value().to_string())
    };

    // Bestandsreferenties: id -> href
    let files: Vec<(String, String)> = doc
        .descendants()
        .filter(|n| local(*n, "File"))
        .filter_map(|n| Some((attr(n, "id")?, attr(n, "href")?)))
        .collect();
    // Schijven: volgorde van <Disk ovf:fileRef=...>
    let mut disks: Vec<PathBuf> = doc
        .descendants()
        .filter(|n| local(*n, "Disk"))
        .filter_map(|n| attr(n, "fileRef"))
        .filter_map(|r| files.iter().find(|(id, _)| *id == r).map(|(_, h)| dir.join(h)))
        .collect();
    if disks.is_empty() {
        disks = files.iter().map(|(_, h)| dir.join(h)).filter(|p| DISK_EXT.contains(&ext(p).as_str())).collect();
    }

    let name = doc
        .descendants()
        .find(|n| local(*n, "VirtualSystem"))
        .and_then(|n| {
            n.children().find(|c| local(*c, "Name")).and_then(|c| c.text()).map(String::from).or_else(|| attr(n, "id"))
        })
        .unwrap_or_else(|| "Geïmporteerd".into());

    // Hardware: <Item> met <rasd:ResourceType> 3 = CPU, 4 = geheugen
    let mut cpus = None;
    let mut memory_mb = None;
    for item in doc.descendants().filter(|n| local(*n, "Item")) {
        let child = |name: &str| item.children().find(|c| local(*c, name)).and_then(|c| c.text()).map(str::trim);
        let qty = child("VirtualQuantity").and_then(|q| q.parse::<u64>().ok());
        match child("ResourceType") {
            Some("3") => cpus = qty.map(|q| q as u32),
            Some("4") => {
                let unit = child("AllocationUnits").unwrap_or("byte * 2^20").replace(' ', "").to_lowercase();
                memory_mb = qty.map(|q| match unit.as_str() {
                    "byte*2^30" | "gigabytes" | "gb" => q * 1024,
                    "byte*2^10" | "kilobytes" | "kb" => q / 1024,
                    "byte" | "bytes" => q / (1 << 20),
                    _ => q,
                } as u32);
            }
            _ => {}
        }
    }

    let os_hint = doc
        .descendants()
        .filter(|n| local(*n, "OperatingSystemSection") || local(*n, "Machine"))
        .flat_map(|n| {
            [attr(n, "osType"), attr(n, "OSType"), n.children().find(|c| local(*c, "Description")).and_then(|c| c.text()).map(String::from)]
        })
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = text.to_lowercase();
    let uefi = lower.contains("firmware=\"efi\"") || lower.contains("type=\"efi\"") || lower.contains("vmw:key=\"firmware\" vmw:value=\"efi\"");

    let mut warnings = vec![];
    if disks.len() > 1 {
        warnings.push(format!("{} schijven gevonden; alleen de eerste wordt geïmporteerd.", disks.len()));
    }
    Ok(ImportPlan { kind: SourceKind::Ovf, name, cpus, memory_mb, uefi, family: family_from(&os_hint), disks, warnings })
}

/// Minimale tar-lezer (OVA = tar-archief). Pakt alle bestanden uit in `dest`.
fn untar(path: &Path, dest: &Path) -> Result<Vec<PathBuf>> {
    let mut f = std::io::BufReader::new(fs::File::open(path)?);
    let mut out = Vec::new();
    let mut header = [0u8; 512];
    loop {
        if f.read_exact(&mut header).is_err() || header.iter().all(|&b| b == 0) {
            break;
        }
        let field = |a: usize, b: usize| {
            let s = &header[a..b];
            let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            String::from_utf8_lossy(&s[..end]).trim().to_string()
        };
        let mut name = field(0, 100);
        let prefix = field(345, 500);
        if !prefix.is_empty() && &header[257..262] == b"ustar" {
            name = format!("{prefix}/{name}");
        }
        let size = u64::from_str_radix(field(124, 136).trim_matches(|c: char| c == ' ' || c == '\0'), 8)
            .map_err(|_| Error::Invalid("ongeldige tar-header in .ova".into()))?;
        let kind = header[156];
        let padded = size.div_ceil(512) * 512;
        // Alleen gewone bestanden, en nooit buiten `dest` schrijven.
        let file_name = Path::new(&name).file_name().map(PathBuf::from);
        if let (true, Some(file_name)) = (kind == b'0' || kind == 0, file_name) {
            let target = dest.join(file_name);
            let mut w = fs::File::create(&target)?;
            std::io::copy(&mut (&mut f).take(size), &mut w)?;
            std::io::copy(&mut (&mut f).take(padded - size), &mut std::io::sink())?;
            out.push(target);
        } else {
            std::io::copy(&mut (&mut f).take(padded), &mut std::io::sink())?;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- VirtualBox

fn parse_vbox(path: &Path) -> Result<ImportPlan> {
    let text = fs::read_to_string(path)?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| Error::Invalid(format!("ongeldig .vbox-bestand: {e}")))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let el = |name: &str| doc.descendants().find(|n| n.is_element() && n.tag_name().name() == name);

    let machine = el("Machine").ok_or_else(|| Error::Invalid("geen <Machine> in .vbox".into()))?;
    let name = machine.attribute("name").unwrap_or("VirtualBox-VM").to_string();
    let os = machine.attribute("OSType").unwrap_or("");
    let memory_mb = el("Memory").and_then(|n| n.attribute("RAMSize")).and_then(|v| v.parse().ok());
    let cpus = el("CPU").and_then(|n| n.attribute("count")).and_then(|v| v.parse().ok()).or(Some(1));
    let uefi = el("Firmware").and_then(|n| n.attribute("type")).is_some_and(|t| t.to_uppercase().starts_with("EFI"));

    // Schijven in volgorde van koppeling aan de controllers.
    let registry: Vec<(String, String)> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "HardDisk")
        .filter_map(|n| Some((n.attribute("uuid")?.to_string(), n.attribute("location")?.to_string())))
        .collect();
    let mut disks: Vec<PathBuf> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "AttachedDevice" && n.attribute("type") == Some("HardDisk"))
        .filter_map(|n| n.children().find(|c| c.tag_name().name() == "Image")?.attribute("uuid").map(String::from))
        .filter_map(|u| registry.iter().find(|(id, _)| *id == u).map(|(_, loc)| loc.clone()))
        .map(|loc| resolve(dir, &loc))
        .collect();
    if disks.is_empty() {
        disks = registry.iter().map(|(_, l)| resolve(dir, l)).collect();
    }
    let mut warnings = vec![];
    if text.contains("<Snapshot ") {
        warnings.push("Deze VM heeft VirtualBox-snapshots; de basisschijf wordt geïmporteerd (zonder latere snapshotwijzigingen).".into());
    }
    Ok(ImportPlan { kind: SourceKind::VirtualBox, name, cpus, memory_mb, uefi, family: family_from(os), disks, warnings })
}

// ---------------------------------------------------------------- VMware

fn parse_vmx(path: &Path) -> Result<ImportPlan> {
    let text = fs::read_to_string(path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let kv: Vec<(String, String)> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_string()))
        })
        .collect();
    let get = |k: &str| kv.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone());

    let name = get("displayname").unwrap_or_else(|| "VMware-VM".into());
    let memory_mb = get("memsize").and_then(|v| v.parse().ok());
    let cpus = get("numvcpus").and_then(|v| v.parse().ok()).or(Some(1));
    let uefi = get("firmware").is_some_and(|f| f.eq_ignore_ascii_case("efi"));
    let family = family_from(&get("guestos").unwrap_or_default());

    // b.v. scsi0:0.fileName = "disk.vmdk", alleen als het apparaat aanwezig is.
    let mut disks = Vec::new();
    for (k, v) in &kv {
        if let Some(dev) = k.strip_suffix(".filename") {
            let present = get(&format!("{dev}.present")).is_none_or(|p| p.eq_ignore_ascii_case("true"));
            let is_disk = ext(Path::new(v)) == "vmdk";
            if present && is_disk && ["scsi", "sata", "ide", "nvme"].iter().any(|b| dev.starts_with(b)) {
                disks.push(resolve(dir, v));
            }
        }
    }
    let mut warnings = vec![];
    if fs::read_dir(dir)?.flatten().any(|e| ext(&e.path()) == "vmsn") {
        warnings.push("Deze VM heeft VMware-snapshots; de huidige schijfstatus wordt geïmporteerd.".into());
    }
    Ok(ImportPlan { kind: SourceKind::Vmware, name, cpus, memory_mb, uefi, family, disks, warnings })
}

fn resolve(dir: &Path, loc: &str) -> PathBuf {
    let p = PathBuf::from(loc.replace('\\', std::path::MAIN_SEPARATOR_STR));
    if p.is_absolute() { p } else { dir.join(p) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vmx() {
        let d = tempfile::tempdir().unwrap();
        let vmx = d.path().join("Win.vmx");
        fs::write(&vmx, "displayName = \"Mijn Windows\"\nmemsize = \"6144\"\nnumvcpus = \"4\"\nfirmware = \"efi\"\nguestOS = \"windows11-64\"\nnvme0:0.fileName = \"Win.vmdk\"\nnvme0:0.present = \"TRUE\"\nide1:0.fileName = \"setup.iso\"\nsata0:1.fileName = \"oud.vmdk\"\nsata0:1.present = \"FALSE\"\n").unwrap();
        let p = parse_vmx(&vmx).unwrap();
        assert_eq!(p.name, "Mijn Windows");
        assert_eq!((p.cpus, p.memory_mb, p.uefi, p.family), (Some(4), Some(6144), true, GuestFamily::Windows));
        assert_eq!(p.disks, vec![d.path().join("Win.vmdk")]);
    }

    #[test]
    fn parses_vbox() {
        let d = tempfile::tempdir().unwrap();
        let vbox = d.path().join("Ubuntu.vbox");
        fs::write(&vbox, r#"<?xml version="1.0"?>
<VirtualBox xmlns="http://www.virtualbox.org/" version="1.19-linux">
  <Machine uuid="{m}" name="Ubuntu Dev" OSType="Ubuntu_64">
    <MediaRegistry><HardDisks>
      <HardDisk uuid="{d1}" location="Ubuntu Dev.vdi" format="VDI" type="Normal"/>
    </HardDisks></MediaRegistry>
    <Hardware>
      <CPU count="3"/><Memory RAMSize="4096"/><Firmware type="EFI"/>
    </Hardware>
    <StorageControllers><StorageController name="SATA" type="AHCI">
      <AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{d1}"/></AttachedDevice>
    </StorageController></StorageControllers>
  </Machine>
</VirtualBox>"#).unwrap();
        let p = parse_vbox(&vbox).unwrap();
        assert_eq!(p.name, "Ubuntu Dev");
        assert_eq!((p.cpus, p.memory_mb, p.uefi, p.family), (Some(3), Some(4096), true, GuestFamily::Linux));
        assert_eq!(p.disks, vec![d.path().join("Ubuntu Dev.vdi")]);
    }

    #[test]
    fn parses_ovf() {
        let d = tempfile::tempdir().unwrap();
        let ovf = d.path().join("x.ovf");
        fs::write(&ovf, r#"<?xml version="1.0"?>
<Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1" xmlns:ovf="http://schemas.dmtf.org/ovf/envelope/1" xmlns:rasd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_ResourceAllocationSettingData">
  <References><File ovf:id="file1" ovf:href="disk1.vmdk"/></References>
  <DiskSection><Disk ovf:diskId="vmdisk1" ovf:fileRef="file1" ovf:capacity="10"/></DiskSection>
  <VirtualSystem ovf:id="debian">
    <Name>Debian Server</Name>
    <OperatingSystemSection ovf:id="96"><Description>Debian_64</Description></OperatingSystemSection>
    <VirtualHardwareSection>
      <Item><rasd:ResourceType>3</rasd:ResourceType><rasd:VirtualQuantity>2</rasd:VirtualQuantity></Item>
      <Item><rasd:AllocationUnits>byte * 2^30</rasd:AllocationUnits><rasd:ResourceType>4</rasd:ResourceType><rasd:VirtualQuantity>3</rasd:VirtualQuantity></Item>
    </VirtualHardwareSection>
  </VirtualSystem>
</Envelope>"#).unwrap();
        let p = parse_ovf(&ovf).unwrap();
        assert_eq!(p.name, "Debian Server");
        assert_eq!((p.cpus, p.memory_mb, p.family), (Some(2), Some(3072), GuestFamily::Linux));
        assert_eq!(p.disks, vec![d.path().join("disk1.vmdk")]);
    }
}
