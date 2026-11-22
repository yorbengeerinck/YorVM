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
use crate::vm::{Arch, DiskBus, NicModel, VmConfig};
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

/// Hoe goed een onderdeel van de bron in YorVM past.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CompatStatus {
    /// Draait zoals het was.
    Native,
    /// YorVM past het automatisch aan; de VM start gewoon.
    Adapted,
    /// Werkt alleen onder een voorwaarde, of verliest iets (staat in de reden).
    Conditional,
    /// Kan niet worden meegenomen; staat in de reden hoe het wel kan.
    Unsupported,
}

/// Een regel van het compatibiliteitsrapport.
#[derive(Debug, Clone, Serialize)]
pub struct CompatItem {
    pub area: &'static str,
    pub status: CompatStatus,
    pub detail: String,
}

/// Soort schijfcontroller in de bron.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ControllerKind {
    Ide,
    Sata,
    /// LSI Logic, BusLogic, PVSCSI, SAS: de guest verwacht een SCSI-kaart.
    Scsi,
    Nvme,
    Virtio,
    Unknown,
}

/// Soort netwerkkaart in de bron.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NicKind {
    E1000,
    Virtio,
    /// PCnet, vmxnet3, RTL8139, enzovoort: bestaat niet in QEMU of vraagt een driver.
    Other,
    Unknown,
}

pub fn classify_controller(hint: &str) -> ControllerKind {
    let h = hint.to_ascii_lowercase();
    if h.is_empty() {
        ControllerKind::Unknown
    } else if h.contains("virtio") {
        ControllerKind::Virtio
    } else if h.contains("nvme") {
        ControllerKind::Nvme
    } else if h.contains("ahci") || h.contains("sata") {
        ControllerKind::Sata
    } else if h.contains("piix") || h.contains("ich6") || h.contains("ide") || h.contains("i82078") {
        ControllerKind::Ide
    } else if ["lsi", "bus", "scsi", "sas", "pvscsi"].iter().any(|k| h.contains(k)) {
        ControllerKind::Scsi
    } else {
        ControllerKind::Unknown
    }
}

pub fn classify_nic(hint: &str) -> NicKind {
    let h = hint.to_ascii_lowercase();
    if h.is_empty() {
        NicKind::Unknown
    } else if h.contains("virtio") {
        NicKind::Virtio
    } else if h.contains("e1000") || h.contains("8254") || h.contains("82545") || h.contains("82543") {
        NicKind::E1000
    } else {
        NicKind::Other
    }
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
    /// Map van het bronbestand (daar mag een schijfketen in staan).
    pub source_dir: PathBuf,
    pub controller: ControllerKind,
    pub nic_kind: NicKind,
    /// De bron heeft snapshots.
    pub snapshots: bool,
    /// De schijf die de huidige status bevat is een differentieel van een
    /// VirtualBox-schijf, die QEMU niet kan lezen. `disks[0]` is dan de basis.
    pub differencing: bool,
    /// De bron had een virtuele TPM.
    pub tpm: bool,
    /// De bron is versleuteld door de hypervisor.
    pub encrypted: bool,
    /// Compatibiliteitsrapport per onderdeel.
    pub report: Vec<CompatItem>,
}

impl ImportPlan {
    fn blank(kind: SourceKind, name: String, source_dir: PathBuf) -> Self {
        ImportPlan {
            kind,
            name,
            cpus: None,
            memory_mb: None,
            uefi: false,
            family: GuestFamily::Other,
            disks: vec![],
            warnings: vec![],
            source_dir,
            controller: ControllerKind::Unknown,
            nic_kind: NicKind::Unknown,
            snapshots: false,
            differencing: false,
            tpm: false,
            encrypted: false,
            report: vec![],
        }
    }

    /// Kaart en controller waarmee de VM eerst start: wat in de guest zeker
    /// werkt. Een bron die al virtio of NVMe gebruikte houdt dat; al het andere
    /// start op SATA/AHCI en e1000, die elk besturingssysteem kent. Naar virtio
    /// schakel je pas als de drivers erin zitten.
    pub fn start_profile(&self) -> (DiskBus, NicModel) {
        let bus = match self.controller {
            ControllerKind::Virtio => DiskBus::Virtio,
            ControllerKind::Nvme => DiskBus::Nvme,
            _ => DiskBus::Sata,
        };
        let nic = if self.nic_kind == NicKind::Virtio { NicModel::Virtio } else { NicModel::E1000 };
        (bus, nic)
    }
}

/// Grootste configuratiebestand dat we inlezen (.vbox, .vmx, .ovf).
const MAX_CONFIG_BYTES: u64 = 16 << 20;
/// Grenzen voor het uitpakken van een .ova.
const MAX_OVA_ENTRIES: usize = 64;
const MAX_OVA_BYTES: u64 = 4 << 40;
/// Een schijfketen is nooit dieper dan dit.
const MAX_CHAIN: usize = 32;

fn read_config(path: &Path) -> Result<String> {
    let len = fs::metadata(path)?.len();
    if len > MAX_CONFIG_BYTES {
        return Err(Error::Invalid(format!("{} is te groot voor een configuratiebestand", path.display())));
    }
    Ok(fs::read_to_string(path)?)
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
    let mut plan = inspect_raw(path, scratch)?;
    plan.report = build_report(&plan);
    Ok(plan)
}

fn inspect_raw(path: &Path, scratch: &Path) -> Result<ImportPlan> {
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
        e if DISK_EXT.contains(&e) => {
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Geïmporteerd").to_string();
            let mut plan = ImportPlan::blank(SourceKind::Disk, name, path.parent().unwrap_or(Path::new(".")).to_path_buf());
            plan.family = family_from(&path.display().to_string());
            plan.disks = vec![path.to_path_buf()];
            Ok(plan)
        }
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
    let (src_format, info) = validate_disk(loc, plan, src)?;
    if plan.encrypted {
        return Err(Error::Invalid("de bron is versleuteld; ontsleutel hem eerst in de oorspronkelijke app".into()));
    }
    let mut vm = templates::find(tpl).expect("template bestaat").instantiate(name);
    if let Some(c) = plan.cpus {
        vm.cpus = c.clamp(1, 256);
    }
    if let Some(m) = plan.memory_mb {
        vm.memory_mb = m.max(128);
    }
    vm.uefi = plan.uefi;
    vm.windows_guest = plan.family == GuestFamily::Windows;
    // Onbekende gasten (pfSense, BSD, appliances): geen extra USB-schijf, die kan het opstarten blokkeren.
    vm.guest_station = plan.family != GuestFamily::Other;
    // Idem een voorzichtige processor en geen geluidskaart: FreeBSD (pfSense) crasht met "max".
    vm.cpu_compat = plan.family == GuestFamily::Other && vm.arch == Arch::X86_64;
    if plan.family == GuestFamily::Other {
        vm.sound = false;
    }
    // Veilig startprofiel: wat in de guest zeker werkt (zie `start_profile`).
    let (bus, nic) = plan.start_profile();
    vm.disk_bus = bus;
    vm.nic = nic;
    vm.tpm = plan.tpm;
    vm.secure_boot = false;
    vm.notes = format!(
        "Geïmporteerd uit {}. Start op {}/{}; schakel pas over naar virtio als de drivers in de guest staan.",
        src.display(),
        if bus == DiskBus::Sata { "SATA" } else if bus == DiskBus::Nvme { "NVMe" } else { "virtio" },
        nic.qemu_name()
    );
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
    if let Err(e) = disk::convert_from(loc, src, &src_format, &store.disk_path(&vm.id), ExportFormat::Qcow2) {
        let _ = fs::remove_dir_all(store.vm_dir(&vm.id));
        return Err(e);
    }
    Ok(vm)
}


// ---------------------------------------------------------------- rapport

fn item(area: &'static str, status: CompatStatus, detail: impl Into<String>) -> CompatItem {
    CompatItem { area, status, detail: detail.into() }
}

/// Bepaalt per onderdeel of de bron in YorVM past, zonder iets te starten.
pub fn build_report(plan: &ImportPlan) -> Vec<CompatItem> {
    use CompatStatus::*;
    let windows = plan.family == GuestFamily::Windows;
    let mut r = Vec::new();

    r.push(match plan.family {
        GuestFamily::Other => item("Besturingssysteem", Conditional, "Niet herkend. YorVM start de VM met veilige standaardinstellingen (SATA en e1000); werkt het niet, kies het juiste type bij Instellingen."),
        GuestFamily::Windows => item("Besturingssysteem", Native, "Windows"),
        GuestFamily::Linux => item("Besturingssysteem", Native, "Linux"),
    });

    r.push(match (plan.uefi, windows) {
        (false, _) => item("Firmware", Native, "BIOS (SeaBIOS)"),
        (true, true) => item("Firmware", Conditional, "UEFI. Secure Boot werkt niet met hardwareversnelling op Windows (WHPX); de VM start met UEFI zonder Secure Boot."),
        (true, false) => item("Firmware", Native, "UEFI"),
    });

    r.push(match plan.controller {
        ControllerKind::Virtio => item("Schijfcontroller", Native, "virtio, zoals in de bron"),
        ControllerKind::Nvme => item("Schijfcontroller", Native, "NVMe, zoals in de bron"),
        ControllerKind::Sata => item("Schijfcontroller", Native, "SATA/AHCI, zoals in de bron"),
        ControllerKind::Ide => item("Schijfcontroller", Adapted, if windows {
            "IDE. De VM start op SATA/AHCI. Windows 7 en nieuwer heeft daarvoor drivers; Windows XP en Vista niet, die starten mogelijk niet."
        } else {
            "IDE. De VM start op SATA/AHCI; Linux kent die standaard. Staat /etc/fstab op /dev/hdX, wijs dan naar /dev/sdX of UUID's."
        }),
        ControllerKind::Scsi => item("Schijfcontroller", Adapted, "SCSI/SAS (LSI Logic, BusLogic of PVSCSI). De VM start op SATA/AHCI, wat Windows en Linux standaard kennen."),
        ControllerKind::Unknown => item("Schijfcontroller", Conditional, "Niet te zien in de bron. De VM start op SATA/AHCI, de veiligste keuze."),
    });

    r.push(match plan.nic_kind {
        NicKind::E1000 => item("Netwerkkaart", Native, "Intel e1000, zoals in de bron"),
        NicKind::Virtio => item("Netwerkkaart", Native, "virtio, zoals in de bron"),
        NicKind::Other => item("Netwerkkaart", Adapted, "De kaart uit de bron bestaat niet in YorVM. De VM krijgt een Intel e1000; de guest ziet een nieuwe kaart en vraagt zijn netwerk opnieuw (DHCP)."),
        NicKind::Unknown => item("Netwerkkaart", Adapted, "Niet te zien in de bron; de VM krijgt een Intel e1000 met NAT."),
    });

    r.push(if !plan.snapshots {
        item("Snapshots", Native, "Geen")
    } else if plan.differencing {
        item("Snapshots", Conditional, "De huidige status staat in een VirtualBox-differentieelschijf die QEMU niet kan lezen. YorVM neemt de basisschijf mee, dus zonder wat er daarna is gedaan. Wil je de huidige status, kloon de VM eerst in VirtualBox (Machine, Klonen, Huidige machinestatus) of exporteer als OVA en importeer dat.")
    } else {
        item("Snapshots", Adapted, "De huidige status wordt meegenomen als één schijf; de snapshots zelf komen niet mee.")
    });

    r.push(if plan.encrypted {
        item("Versleuteling", Unsupported, "De bron is door de hypervisor versleuteld. Ontsleutel de VM in de oorspronkelijke app en importeer opnieuw.")
    } else {
        item("Versleuteling", Native, "Geen")
    });

    r.push(match (plan.tpm, windows) {
        (false, _) => item("TPM en BitLocker", Native, "Geen TPM in de bron"),
        (true, true) => item("TPM en BitLocker", Conditional, "De bron had een TPM. YorVM geeft een nieuwe software-TPM; een met BitLocker versleutelde schijf vraagt dan om de herstelsleutel. Zoek die voor het importeren op."),
        (true, false) => item("TPM en BitLocker", Adapted, "De bron had een TPM; YorVM geeft een nieuwe software-TPM."),
    });

    if plan.disks.len() > 1 {
        r.push(item("Extra schijven", Conditional, format!("{} schijven in de bron; alleen de eerste wordt geïmporteerd.", plan.disks.len())));
    }
    if plan.disks.is_empty() {
        r.push(item("Schijf", Unsupported, "Geen schijf gevonden in de bron."));
    }
    r
}

fn expected_formats(ext: &str) -> &'static [&'static str] {
    match ext {
        "vdi" => &["vdi"],
        "vmdk" => &["vmdk"],
        "vhd" => &["vpc"],
        "vhdx" => &["vhdx"],
        "qcow2" => &["qcow2"],
        "qcow" => &["qcow"],
        "img" | "raw" => &["raw", "qcow2", "vmdk", "vhdx", "vdi", "vpc"],
        _ => &[],
    }
}

fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    fs::canonicalize(path).is_ok_and(|p| roots.iter().any(|r| p.starts_with(r)))
}

/// Controleert dat een schijf veilig te converteren is. Een geïmporteerde
/// schijf is onbetrouwbaar: het formaat moet kloppen met de extensie (geen
/// raden), een schijfketen mag alleen naar bestanden in de bronmap wijzen
/// (anders leest QEMU willekeurige bestanden van de computer), en de grootte
/// moet redelijk zijn. Geeft het bronformaat terug.
pub fn validate_disk(loc: &QemuLocator, plan: &ImportPlan, src: &Path) -> Result<(String, disk::DiskInfo)> {
    let ext = ext(src);
    let allowed = expected_formats(&ext);
    if allowed.is_empty() {
        return Err(Error::Invalid(format!("onbekend schijftype .{ext}")));
    }
    // Eerst raden, om te zien wat het bestand werkelijk is.
    let probe = disk::info(loc, src)?;
    if !allowed.contains(&probe.format.as_str()) {
        return Err(Error::Invalid(format!(
            "{} lijkt een {}-schijf, maar de extensie .{ext} zegt iets anders. YorVM importeert dit niet.",
            src.display(),
            probe.format
        )));
    }
    let fixed = disk::info_as(loc, src, Some(&probe.format))?;
    if fixed.encrypted {
        return Err(Error::Invalid("de schijf is versleuteld; ontsleutel hem eerst in de oorspronkelijke app".into()));
    }
    if fixed.virtual_size == 0 || fixed.virtual_size > (128u64 << 40) {
        return Err(Error::Invalid("de schijfgrootte is niet geloofwaardig".into()));
    }
    // Schijfketen: elk deel moet in de bronmap of de map van de schijf staan.
    let mut roots: Vec<PathBuf> = Vec::new();
    for d in [plan.source_dir.as_path(), src.parent().unwrap_or(Path::new("."))] {
        if let Ok(c) = fs::canonicalize(d) {
            if !roots.contains(&c) {
                roots.push(c);
            }
        }
    }
    let mut cur = fixed.clone();
    let mut cur_path = src.to_path_buf();
    for _ in 0..MAX_CHAIN {
        let Some(b) = cur.backing_file.clone() else { return Ok((probe.format, fixed)) };
        let bp = {
            let p = PathBuf::from(&b);
            if p.is_absolute() { p } else { cur_path.parent().unwrap_or(Path::new(".")).join(p) }
        };
        if !bp.is_file() {
            return Err(Error::Invalid(format!("het bovenliggende schijfbestand ontbreekt: {}", bp.display())));
        }
        if !inside(&bp, &roots) {
            return Err(Error::Invalid(format!(
                "de schijf verwijst naar {}, buiten de map van de VM. YorVM volgt dat niet.",
                bp.display()
            )));
        }
        cur = disk::info(loc, &bp)?;
        cur_path = bp;
    }
    Err(Error::Invalid("de schijfketen is te lang".into()))
}

/// Vult het rapport aan met wat alleen aan de schijf te zien is. Mislukt de
/// controle, dan komt dat als "Niet ondersteund" in het rapport.
pub fn check_disks(loc: &QemuLocator, plan: &mut ImportPlan) {
    let Some(src) = plan.disks.first().cloned() else { return };
    if !src.is_file() {
        plan.report.push(item("Schijf", CompatStatus::Unsupported, format!("Bestand niet gevonden: {}", src.display())));
        return;
    }
    match validate_disk(loc, plan, &src) {
        Ok((fmt, info)) => {
            let chain = if info.backing_file.is_some() { " Met schijfketen; YorVM voegt die samen tot één schijf." } else { "" };
            plan.report.push(item("Schijf", CompatStatus::Native, format!("{} van {} GB.{chain}", fmt.to_uppercase(), info.virtual_gb())));
        }
        Err(e) => plan.report.push(item("Schijf", CompatStatus::Unsupported, e.to_string())),
    }
}

// ---------------------------------------------------------------- OVF / OVA

fn parse_ovf(path: &Path) -> Result<ImportPlan> {
    let text = read_config(path)?;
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
    let mut controller_hint = String::new();
    let mut nic_hint = String::new();
    for item in doc.descendants().filter(|n| local(*n, "Item")) {
        let child = |name: &str| item.children().find(|c| local(*c, name)).and_then(|c| c.text()).map(str::trim);
        let qty = child("VirtualQuantity").and_then(|q| q.parse::<u64>().ok());
        match child("ResourceType") {
            // 5 = IDE, 6 = SCSI, 20 = SATA, 10 = netwerkkaart
            Some("5") | Some("6") | Some("20") if controller_hint.is_empty() => {
                let sub = child("ResourceSubType").unwrap_or("");
                controller_hint = match child("ResourceType") {
                    Some("5") => "ide".into(),
                    Some("20") => "sata".into(),
                    _ => format!("scsi {sub}"),
                };
            }
            Some("10") if nic_hint.is_empty() => nic_hint = child("ResourceSubType").unwrap_or("onbekend").to_string(),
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
    let mut plan = ImportPlan::blank(SourceKind::Ovf, name, dir.to_path_buf());
    plan.cpus = cpus;
    plan.memory_mb = memory_mb;
    plan.uefi = uefi;
    plan.family = family_from(&os_hint);
    plan.disks = disks;
    plan.warnings = warnings;
    plan.controller = classify_controller(&controller_hint);
    plan.nic_kind = classify_nic(&nic_hint);
    Ok(plan)
}

/// Tar-lezer voor OVA's (een OVA is een tar-archief). Kent ustar, pax
/// (lange namen, grootte boven 8 GB), GNU-lange namen, base-256-groottes en
/// sparse bestanden (GNU sparse 0.1 en 1.0, zoals tar op Windows en Linux
/// maakt van een schijfbestand met gaten). Schrijft nooit buiten `dest`.
fn untar(path: &Path, dest: &Path) -> Result<Vec<PathBuf>> {
    let bad = |m: &str| Error::Invalid(format!("ongeldige tar in .ova: {m}"));
    let mut f = std::io::BufReader::new(fs::File::open(path)?);
    let mut out = Vec::new();
    let mut header = [0u8; 512];
    let mut total = 0u64;
    let mut pax: std::collections::HashMap<String, String> = Default::default();
    let mut long_name: Option<String> = None;
    loop {
        if f.read_exact(&mut header).is_err() || header.iter().all(|&b| b == 0) {
            break;
        }
        if out.len() >= MAX_OVA_ENTRIES {
            return Err(Error::Invalid("de .ova bevat verdacht veel bestanden".into()));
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
        let mut size = if header[124] & 0x80 != 0 {
            // base-256 (grote bestanden): big-endian over de rest van het veld
            let mut v: u64 = (header[124] & 0x7f) as u64;
            for &c in &header[125..136] {
                v = v.checked_mul(256).and_then(|v| v.checked_add(c as u64)).ok_or_else(|| bad("grootte te groot"))?;
            }
            v
        } else {
            u64::from_str_radix(field(124, 136).trim_matches(|c: char| c == ' ' || c == '\0'), 8).map_err(|_| bad("grootte"))?
        };
        let kind = header[156];
        let padded = |n: u64| n.div_ceil(512) * 512;
        match kind {
            // pax-kop voor het volgende bestand / globaal (genegeerd) / GNU lange naam
            b'x' | b'g' | b'L' => {
                if size > 1 << 20 {
                    return Err(bad("kop te groot"));
                }
                let mut data = vec![0u8; size as usize];
                f.read_exact(&mut data)?;
                std::io::copy(&mut (&mut f).take(padded(size) - size), &mut std::io::sink())?;
                match kind {
                    b'x' => pax = parse_pax(&data),
                    b'L' => long_name = Some(String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()),
                    _ => {}
                }
                continue;
            }
            b'S' => return Err(bad("oud GNU-sparseformaat; pak de OVA uit en importeer de .ovf")),
            _ => {}
        }
        if let Some(n) = long_name.take() {
            name = n;
        }
        if let Some(p) = pax.get("path") {
            name = p.clone();
        }
        if let Some(n) = pax.get("size").and_then(|v| v.parse().ok()) {
            size = n;
        }
        let sparse_name = pax.get("GNU.sparse.name").cloned();
        let real_size: Option<u64> = pax.get("GNU.sparse.realsize").or_else(|| pax.get("GNU.sparse.size")).and_then(|v| v.parse().ok());
        let major = pax.get("GNU.sparse.major").cloned();
        let map01 = pax.get("GNU.sparse.map").cloned();
        pax.clear();
        if let Some(n) = sparse_name {
            name = n;
        }
        total = total.saturating_add(real_size.unwrap_or(size).max(size));
        if total > MAX_OVA_BYTES {
            return Err(Error::Invalid("de .ova is groter dan toegestaan".into()));
        }
        // Alleen gewone bestanden, en nooit buiten `dest` schrijven.
        let file_name = Path::new(&name).file_name().map(PathBuf::from);
        let (true, Some(file_name)) = (kind == b'0' || kind == 0, file_name) else {
            std::io::copy(&mut (&mut f).take(padded(size)), &mut std::io::sink())?;
            continue;
        };
        let target = dest.join(file_name);
        let mut w = fs::File::create(&target)?;
        let mut used = 0u64;
        if let Some(real) = real_size {
            // Sparse: kaart met (offset, lengte) en daarna alleen de gevulde stukken.
            let map: Vec<(u64, u64)> = if major.as_deref() == Some("1") {
                let (m, n) = read_sparse_map_10(&mut f)?;
                used = n;
                m
            } else if let Some(m) = map01 {
                let v: Vec<u64> = m.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                v.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect()
            } else {
                return Err(bad("onbekend sparseformaat"));
            };
            w.set_len(real)?;
            for (off, len) in map {
                if off.checked_add(len).is_none_or(|e| e > real) {
                    return Err(bad("sparse-kaart buiten het bestand"));
                }
                std::io::Seek::seek(&mut w, std::io::SeekFrom::Start(off))?;
                let n = std::io::copy(&mut (&mut f).take(len), &mut w)?;
                used += n;
                if n != len {
                    return Err(bad("bestand afgebroken"));
                }
            }
        } else {
            used = std::io::copy(&mut (&mut f).take(size), &mut w)?;
        }
        // Rest van het laatste blok overslaan.
        std::io::copy(&mut (&mut f).take(padded(size).saturating_sub(used)), &mut std::io::sink())?;
        out.push(target);
    }
    Ok(out)
}

/// pax-records: "lengte sleutel=waarde\n".
fn parse_pax(data: &[u8]) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|&c| c == b' ') else { break };
        let Ok(len) = std::str::from_utf8(&rest[..sp]).unwrap_or("").parse::<usize>() else { break };
        if len <= sp || len > rest.len() {
            break;
        }
        let rec = String::from_utf8_lossy(&rest[sp + 1..len]).trim_end_matches('\n').to_string();
        if let Some((k, v)) = rec.split_once('=') {
            m.insert(k.to_string(), v.to_string());
        }
        rest = &rest[len..];
    }
    m
}

/// GNU sparse 1.0: aan het begin van de data een kaart in decimale regels
/// (aantal, dan offset en lengte per stuk), opgevuld tot een blok van 512.
/// Geeft de kaart en het aantal gelezen bytes terug.
fn read_sparse_map_10(f: &mut impl Read) -> Result<(Vec<(u64, u64)>, u64)> {
    let mut read = 0u64;
    let mut buf = Vec::new();
    let next = |f: &mut dyn Read, read: &mut u64, buf: &mut Vec<u8>| -> Result<u64> {
        loop {
            if let Some(i) = buf.iter().position(|&c| c == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                return std::str::from_utf8(&line[..i]).ok().and_then(|s| s.parse().ok())
                    .ok_or_else(|| Error::Invalid("ongeldige sparse-kaart in .ova".into()));
            }
            let mut blk = [0u8; 512];
            f.read_exact(&mut blk)?;
            *read += 512;
            buf.extend_from_slice(&blk);
        }
    };
    let n = next(f, &mut read, &mut buf)?;
    if n > 1 << 20 {
        return Err(Error::Invalid("sparse-kaart te groot".into()));
    }
    let mut map = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let off = next(f, &mut read, &mut buf)?;
        let len = next(f, &mut read, &mut buf)?;
        map.push((off, len));
    }
    Ok((map, read))
}

// ---------------------------------------------------------------- VirtualBox

fn parse_vbox(path: &Path) -> Result<ImportPlan> {
    let text = read_config(path)?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| Error::Invalid(format!("ongeldig .vbox-bestand: {e}")))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let el = |name: &str| doc.descendants().find(|n| n.is_element() && n.tag_name().name() == name);

    let machine = el("Machine").ok_or_else(|| Error::Invalid("geen <Machine> in .vbox".into()))?;
    let name = machine.attribute("name").unwrap_or("VirtualBox-VM").to_string();
    let os = machine.attribute("OSType").unwrap_or("");
    let memory_mb = el("Memory").and_then(|n| n.attribute("RAMSize")).and_then(|v| v.parse().ok());
    let cpus = el("CPU").and_then(|n| n.attribute("count")).and_then(|v| v.parse().ok()).or(Some(1));
    let uefi = el("Firmware").and_then(|n| n.attribute("type")).is_some_and(|t| t.to_uppercase().starts_with("EFI"));

    // Schijven: uuid -> (locatie, ouder). Een schijf binnen een andere <HardDisk>
    // is een differentieel (snapshot) van die ouder.
    struct Disk {
        uuid: String,
        location: String,
        parent: Option<String>,
    }
    let registry: Vec<Disk> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "HardDisk")
        .filter_map(|n| {
            Some(Disk {
                uuid: n.attribute("uuid")?.to_string(),
                location: n.attribute("location")?.to_string(),
                parent: n
                    .parent()
                    .filter(|p| p.is_element() && p.tag_name().name() == "HardDisk")
                    .and_then(|p| p.attribute("uuid"))
                    .map(String::from),
            })
        })
        .collect();
    let find = |u: &str| registry.iter().find(|d| d.uuid == u);
    // Eerste schijf aan een controller, met het type van die controller.
    let attached = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "AttachedDevice" && n.attribute("type") == Some("HardDisk"))
        .filter_map(|n| {
            let uuid = n.children().find(|c| c.tag_name().name() == "Image")?.attribute("uuid")?.to_string();
            let ctrl = n.ancestors().find(|a| a.is_element() && a.tag_name().name() == "StorageController");
            Some((uuid, ctrl.and_then(|c| c.attribute("type")).unwrap_or("").to_string()))
        })
        .collect::<Vec<_>>();
    let controller_hint = attached.first().map(|(_, c)| c.clone()).unwrap_or_default();
    let mut differencing = false;
    let mut disks: Vec<PathBuf> = Vec::new();
    for (uuid, _) in &attached {
        // Loop naar de basisschijf: QEMU kan VirtualBox-differentiëlen niet lezen.
        let mut cur = find(uuid);
        let mut hops = 0;
        while let Some(d) = cur {
            match d.parent.as_deref().and_then(find) {
                Some(p) if hops < MAX_CHAIN => {
                    differencing = true;
                    cur = Some(p);
                    hops += 1;
                }
                _ => break,
            }
        }
        if let Some(d) = cur {
            disks.push(resolve(dir, &d.location));
        }
    }
    if disks.is_empty() {
        disks = registry.iter().filter(|d| d.parent.is_none()).map(|d| resolve(dir, &d.location)).collect();
    }
    let nic_hint = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Adapter" && n.attribute("enabled") == Some("true"))
        .and_then(|n| n.attribute("type"))
        .unwrap_or("")
        .to_string();
    let snapshots = text.contains("<Snapshot ");
    let mut warnings = vec![];
    if snapshots {
        warnings.push(if differencing {
            "Deze VM heeft VirtualBox-snapshots; de basisschijf wordt geïmporteerd, zonder de wijzigingen daarna.".to_string()
        } else {
            "Deze VM heeft VirtualBox-snapshots; de huidige schijf wordt geïmporteerd.".to_string()
        });
    }
    let mut plan = ImportPlan::blank(SourceKind::VirtualBox, name, dir.to_path_buf());
    plan.cpus = cpus;
    plan.memory_mb = memory_mb;
    plan.uefi = uefi;
    plan.family = family_from(os);
    plan.disks = disks;
    plan.warnings = warnings;
    plan.controller = classify_controller(&controller_hint);
    plan.nic_kind = classify_nic(&nic_hint);
    plan.snapshots = snapshots;
    plan.differencing = differencing;
    plan.tpm = el("TrustedPlatformModule").and_then(|n| n.attribute("type")).is_some_and(|t| t != "None");
    plan.encrypted = machine.attribute("encrypted") == Some("true") || el("Encryption").is_some();
    Ok(plan)
}

// ---------------------------------------------------------------- VMware

fn parse_vmx(path: &Path) -> Result<ImportPlan> {
    let text = read_config(path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let kv: Vec<(String, String)> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_string()))
        })
        .collect();
    let get = |k: &str| kv.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone());
    let truthy = |k: &str| get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));

    let name = get("displayname").unwrap_or_else(|| "VMware-VM".into());
    let memory_mb = get("memsize").and_then(|v| v.parse().ok());
    let cpus = get("numvcpus").and_then(|v| v.parse().ok()).or(Some(1));
    let uefi = get("firmware").is_some_and(|f| f.eq_ignore_ascii_case("efi"));
    let family = family_from(&get("guestos").unwrap_or_default());

    // b.v. scsi0:0.fileName = "disk.vmdk", alleen als het apparaat aanwezig is.
    let mut disks = Vec::new();
    let mut controller_hint = String::new();
    for (k, v) in &kv {
        if let Some(dev) = k.strip_suffix(".filename") {
            let present = get(&format!("{dev}.present")).is_none_or(|p| p.eq_ignore_ascii_case("true"));
            let is_disk = ext(Path::new(v)) == "vmdk";
            if present && is_disk && ["scsi", "sata", "ide", "nvme"].iter().any(|b| dev.starts_with(b)) {
                if disks.is_empty() {
                    let bus = dev.split(':').next().unwrap_or(dev);
                    controller_hint = if bus.starts_with("scsi") {
                        format!("scsi {}", get(&format!("{bus}.virtualdev")).unwrap_or_default())
                    } else {
                        bus.to_string()
                    };
                }
                disks.push(resolve(dir, v));
            }
        }
    }
    let snapshots = fs::read_dir(dir)?.flatten().any(|e| ext(&e.path()) == "vmsn");
    let mut warnings = vec![];
    if snapshots {
        warnings.push("Deze VM heeft VMware-snapshots; de huidige schijfstatus wordt geïmporteerd.".into());
    }
    let nic_hint = get("ethernet0.virtualdev").unwrap_or_default();
    let mut plan = ImportPlan::blank(SourceKind::Vmware, name, dir.to_path_buf());
    plan.cpus = cpus;
    plan.memory_mb = memory_mb;
    plan.uefi = uefi;
    plan.family = family;
    plan.disks = disks;
    plan.warnings = warnings;
    plan.controller = classify_controller(&controller_hint);
    plan.nic_kind = classify_nic(&nic_hint);
    plan.snapshots = snapshots;
    plan.tpm = truthy("vtpm.present") || truthy("managedvm.autoaddvtpm");
    plan.encrypted = get("encryption.keysafe").is_some();
    Ok(plan)
}

fn resolve(dir: &Path, loc: &str) -> PathBuf {
    let p = PathBuf::from(loc.replace('\\', std::path::MAIN_SEPARATOR_STR));
    if p.is_absolute() { p } else { dir.join(p) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_header(name: &str, size: u64, kind: u8) -> [u8; 512] {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(b"0000644\0");
        let sz = format!("{size:011o}\0");
        h[124..136].copy_from_slice(sz.as_bytes());
        h[156] = kind;
        h[257..263].copy_from_slice(b"ustar\0");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h
    }
    fn pad(v: &mut Vec<u8>) {
        while v.len() % 512 != 0 {
            v.push(0);
        }
    }
    fn pax_rec(k: &str, v: &str) -> String {
        let body = format!(" {k}={v}\n");
        let mut n = body.len() + 1;
        while format!("{n}{body}").len() != n {
            n += 1;
        }
        format!("{n}{body}")
    }

    /// Tar zoals Windows (bsdtar) en GNU tar die maken van een schijf met gaten:
    /// pax-kop met GNU sparse 1.0. Moet terugkomen als het juiste bestand.
    #[test]
    fn untar_handles_pax_sparse_long_names_and_base256() {
        let d = tempfile::tempdir().unwrap();
        let mut t = Vec::new();
        // 1) gewoon bestand met een lange naam via pax 'path'
        let long = format!("{}/appliance.ovf", "x".repeat(120));
        let paxdata = pax_rec("path", &long);
        t.extend_from_slice(&tar_header("PaxHeader/a", paxdata.len() as u64, b'x'));
        t.extend_from_slice(paxdata.as_bytes());
        pad(&mut t);
        t.extend_from_slice(&tar_header("kort", 5, b'0'));
        t.extend_from_slice(b"hallo");
        pad(&mut t);
        // 2) sparse 1.0: 3000 bytes echt, data op 0..4 en 2048..2052
        let paxdata = [pax_rec("GNU.sparse.major", "1"), pax_rec("GNU.sparse.minor", "0"), pax_rec("GNU.sparse.name", "disk1.vmdk"), pax_rec("GNU.sparse.realsize", "3000")].concat();
        t.extend_from_slice(&tar_header("PaxHeader/b", paxdata.len() as u64, b'x'));
        t.extend_from_slice(paxdata.as_bytes());
        pad(&mut t);
        let mut body = b"2\n0\n4\n2048\n4\n".to_vec();
        pad(&mut body);
        body.extend_from_slice(b"KDMVABCD");
        let stored = body.len() as u64;
        t.extend_from_slice(&tar_header("GNUSparseFile.0/disk1.vmdk", stored, b'0'));
        t.extend_from_slice(&body);
        pad(&mut t);
        // 3) base-256 grootte
        let mut h = tar_header("groot.bin", 0, b'0');
        h[124..136].fill(0);
        h[124] = 0x80;
        h[135] = 3;
        t.extend_from_slice(&h);
        t.extend_from_slice(b"abc");
        pad(&mut t);
        t.extend_from_slice(&[0u8; 1024]);
        let ova = d.path().join("x.ova");
        std::fs::write(&ova, &t).unwrap();
        let out = d.path().join("uit");
        std::fs::create_dir_all(&out).unwrap();
        let files = untar(&ova, &out).unwrap();
        assert_eq!(files.len(), 3, "{files:?}");
        assert_eq!(std::fs::read(out.join("appliance.ovf")).unwrap(), b"hallo");
        let disk = std::fs::read(out.join("disk1.vmdk")).unwrap();
        assert_eq!(disk.len(), 3000);
        assert_eq!(&disk[..4], b"KDMV");
        assert_eq!(&disk[2048..2052], b"ABCD");
        assert!(disk[4..2048].iter().all(|&b| b == 0));
        assert_eq!(std::fs::read(out.join("groot.bin")).unwrap(), b"abc");
    }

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

    fn status<'a>(p: &'a ImportPlan, area: &str) -> CompatStatus {
        p.report.iter().find(|i| i.area == area).unwrap_or_else(|| panic!("{area} ontbreekt")).status
    }

    #[test]
    fn classifies_controllers_and_nics() {
        assert_eq!(classify_controller("AHCI"), ControllerKind::Sata);
        assert_eq!(classify_controller("PIIX4"), ControllerKind::Ide);
        assert_eq!(classify_controller("LsiLogic"), ControllerKind::Scsi);
        assert_eq!(classify_controller("scsi lsisas1068"), ControllerKind::Scsi);
        assert_eq!(classify_controller("NVMe"), ControllerKind::Nvme);
        assert_eq!(classify_controller("VirtioSCSI"), ControllerKind::Virtio);
        assert_eq!(classify_controller(""), ControllerKind::Unknown);
        assert_eq!(classify_nic("82540EM"), NicKind::E1000);
        assert_eq!(classify_nic("e1000e"), NicKind::E1000);
        assert_eq!(classify_nic("vmxnet3"), NicKind::Other);
        assert_eq!(classify_nic("Am79C973"), NicKind::Other);
        assert_eq!(classify_nic("virtio"), NicKind::Virtio);
    }

    #[test]
    fn old_vms_start_on_sata_and_e1000_but_virtio_sources_keep_virtio() {
        let d = tempfile::tempdir().unwrap();
        let vmx = d.path().join("Oud.vmx");
        fs::write(&vmx, "displayName = \"Oud\"\nguestOS = \"winxppro\"\nscsi0.virtualDev = \"lsilogic\"\nscsi0:0.fileName = \"Oud.vmdk\"\nethernet0.virtualDev = \"vmxnet3\"\n").unwrap();
        let p = inspect(&vmx, d.path()).unwrap();
        assert_eq!(p.start_profile(), (DiskBus::Sata, NicModel::E1000));
        assert_eq!(status(&p, "Schijfcontroller"), CompatStatus::Adapted);
        assert_eq!(status(&p, "Netwerkkaart"), CompatStatus::Adapted);

        let vmx = d.path().join("Nieuw.vmx");
        fs::write(&vmx, "displayName = \"Nieuw\"\nguestOS = \"ubuntu-64\"\nnvme0:0.fileName = \"N.vmdk\"\nethernet0.virtualDev = \"e1000\"\n").unwrap();
        let p = inspect(&vmx, d.path()).unwrap();
        assert_eq!(p.start_profile(), (DiskBus::Nvme, NicModel::E1000));
        assert_eq!(status(&p, "Schijfcontroller"), CompatStatus::Native);
    }

    #[test]
    fn report_flags_tpm_encryption_and_uefi() {
        let d = tempfile::tempdir().unwrap();
        let vmx = d.path().join("W11.vmx");
        fs::write(&vmx, "displayName = \"W11\"\nguestOS = \"windows11-64\"\nfirmware = \"efi\"\nvtpm.present = \"TRUE\"\nencryption.keySafe = \"vmware:key/list/x\"\nnvme0:0.fileName = \"W.vmdk\"\n").unwrap();
        let p = inspect(&vmx, d.path()).unwrap();
        assert_eq!(status(&p, "TPM en BitLocker"), CompatStatus::Conditional);
        assert_eq!(status(&p, "Versleuteling"), CompatStatus::Unsupported);
        assert_eq!(status(&p, "Firmware"), CompatStatus::Conditional);
    }

    #[test]
    fn vbox_snapshot_disk_resolves_to_its_base_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let vbox = d.path().join("S.vbox");
        fs::write(&vbox, r#"<?xml version="1.0"?>
<VirtualBox xmlns="http://www.virtualbox.org/" version="1.19-linux">
  <Machine uuid="{m}" name="Snap" OSType="Windows10_64">
    <MediaRegistry><HardDisks>
      <HardDisk uuid="{base}" location="base.vdi" format="VDI">
        <HardDisk uuid="{diff}" location="Snapshots/{diff}.vdi" format="VDI"/>
      </HardDisk>
    </HardDisks></MediaRegistry>
    <Hardware><CPU count="2"/><Memory RAMSize="2048"/>
      <Network><Adapter slot="0" enabled="true" type="Am79C973"/></Network>
      <TrustedPlatformModule type="2.0"/>
    </Hardware>
    <StorageControllers><StorageController name="IDE" type="PIIX4">
      <AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{diff}"/></AttachedDevice>
    </StorageController></StorageControllers>
    <Snapshot uuid="{s1}" name="a"/>
  </Machine>
</VirtualBox>"#).unwrap();
        let p = inspect(&vbox, d.path()).unwrap();
        assert!(p.differencing && p.snapshots && p.tpm);
        assert_eq!(p.disks, vec![d.path().join("base.vdi")]);
        assert_eq!(p.controller, ControllerKind::Ide);
        assert_eq!(p.nic_kind, NicKind::Other);
        assert_eq!(status(&p, "Snapshots"), CompatStatus::Conditional);
        assert_eq!(status(&p, "TPM en BitLocker"), CompatStatus::Conditional);
    }

    #[test]
    fn config_files_have_a_size_limit() {
        let d = tempfile::tempdir().unwrap();
        let big = d.path().join("groot.vmx");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_CONFIG_BYTES + 1).unwrap();
        assert!(inspect(&big, d.path()).is_err());
    }

    fn qemu_img(loc: &QemuLocator, args: &[&str]) -> bool {
        crate::qemu::background_cmd(loc.img().unwrap()).args(args).output().unwrap().status.success()
    }

    #[test]
    fn disk_validation_rejects_wrong_format_and_foreign_backing_files() {
        let loc = QemuLocator::default();
        if loc.img().is_err() {
            return; // geen qemu-img op deze computer
        }
        let d = tempfile::tempdir().unwrap();
        let plan_for = |dir: &Path, disk: &Path| {
            let mut p = ImportPlan::blank(SourceKind::Disk, "t".into(), dir.to_path_buf());
            p.disks = vec![disk.to_path_buf()];
            p
        };
        // Gewone schijf: goed.
        let ok = d.path().join("ok.qcow2");
        assert!(qemu_img(&loc, &["create", "-q", "-f", "qcow2", ok.to_str().unwrap(), "1M"]));
        assert!(validate_disk(&loc, &plan_for(d.path(), &ok), &ok).is_ok());

        // qcow2 die zich voordoet als vmdk: geweigerd.
        let fake = d.path().join("nep.vmdk");
        fs::copy(&ok, &fake).unwrap();
        let e = validate_disk(&loc, &plan_for(d.path(), &fake), &fake).unwrap_err().to_string();
        assert!(e.contains("extensie"), "{e}");

        // Schijf met een backing file buiten de map: geweigerd.
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("geheim.img");
        fs::write(&secret, vec![7u8; 4096]).unwrap();
        let evil = d.path().join("slecht.qcow2");
        assert!(qemu_img(&loc, &["create", "-q", "-f", "qcow2", "-b", secret.to_str().unwrap(), "-F", "raw", evil.to_str().unwrap()]));
        let e = validate_disk(&loc, &plan_for(d.path(), &evil), &evil).unwrap_err().to_string();
        assert!(e.contains("buiten de map"), "{e}");

        // Keten binnen de map: goed.
        let base = d.path().join("basis.qcow2");
        let top = d.path().join("top.qcow2");
        assert!(qemu_img(&loc, &["create", "-q", "-f", "qcow2", base.to_str().unwrap(), "1M"]));
        assert!(qemu_img(&loc, &["create", "-q", "-f", "qcow2", "-b", base.to_str().unwrap(), "-F", "qcow2", top.to_str().unwrap()]));
        assert!(validate_disk(&loc, &plan_for(d.path(), &top), &top).is_ok());
    }
}
