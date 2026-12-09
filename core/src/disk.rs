//! Schijfbewerkingen via qemu-img: info, converteren, vergroten, controleren.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::qemu::{background_cmd, qesc, QemuLocator};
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
    pub encrypted: bool,
    pub snapshots: Vec<SnapshotInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotInfo {
    pub name: String,
    /// Unix-tijd van het moment van de snapshot
    pub date: u64,
    /// Bevat ook het geheugen (live snapshot van een draaiende VM)
    pub with_memory: bool,
}

/// Wachtwoord van een versleutelde schijf, tijdelijk in een bestand dat alleen
/// de eigenaar kan lezen. Zo staat het nooit op de opdrachtregel (zichtbaar
/// voor andere programma's). Het bestand wordt gewist zodra dit object weg is.
pub struct KeyFile {
    path: PathBuf,
}

impl KeyFile {
    pub fn new(dir: &Path, password: &str) -> Result<KeyFile> {
        if password.is_empty() {
            return Err(Error::Invalid("wachtwoord mag niet leeg zijn".into()));
        }
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!(".key-{}", crate::share::new_token()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write;
        opts.open(&path)?.write_all(password.as_bytes())?;
        Ok(KeyFile { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn object(&self) -> String {
        format!("secret,id=yorvm-key,format=raw,file={}", qesc(&self.path))
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Argumenten om een (mogelijk versleutelde) qcow2 te openen in qemu-img.
fn target(path: &Path, key: Option<&KeyFile>) -> Vec<std::ffi::OsString> {
    match key {
        None => vec![path.into()],
        Some(k) => vec![
            "--object".into(),
            k.object().into(),
            "--image-opts".into(),
            format!("driver=qcow2,file.filename={},encrypt.key-secret=yorvm-key", qesc(path)).into(),
        ],
    }
}

/// Onderdelen voor een versleutelde uitvoer bij `convert`/`create`.
/// Het openen kost bewust ~2 s rekenwerk (LUKS-standaard), wat raden van
/// wachtwoorden extreem traag maakt. In unit-tests korter, anders duren die minuten.
#[cfg(not(test))]
const LUKS: &str = "encrypt.format=luks,encrypt.key-secret=yorvm-key";
#[cfg(test)]
const LUKS: &str = "encrypt.format=luks,encrypt.key-secret=yorvm-key,encrypt.iter-time=50";

impl DiskInfo {
    pub fn virtual_gb(&self) -> u32 {
        self.virtual_size.div_ceil(1 << 30).max(1) as u32
    }
}

fn run(loc: &QemuLocator, args: &[&std::ffi::OsStr]) -> Result<String> {
    let out = background_cmd(loc.img()?).args(args).output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if msg.contains("Invalid password") {
            return Err(Error::Invalid("verkeerd wachtwoord".into()));
        }
        return Err(Error::Qemu(if msg.is_empty() { format!("qemu-img faalde ({})", out.status) } else { msg }));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

macro_rules! os {
    ($($e:expr),* $(,)?) => { &[$(std::ffi::OsStr::new($e)),*] };
}

pub fn info(loc: &QemuLocator, path: &Path) -> Result<DiskInfo> {
    info_as(loc, path, None)
}

/// Zoals `info`, maar met een vast formaat in plaats van raden (`-f`).
pub fn info_as(loc: &QemuLocator, path: &Path, format: Option<&str>) -> Result<DiskInfo> {
    let mut a: Vec<&std::ffi::OsStr> = os!["info", "-U", "--output=json"].to_vec();
    if let Some(f) = format {
        a.push(std::ffi::OsStr::new("-f"));
        a.push(std::ffi::OsStr::new(f));
    }
    a.push(path.as_os_str());
    let out = run(loc, &a)?;
    let v: serde_json::Value = serde_json::from_str(&out)?;
    Ok(DiskInfo {
        format: v["format"].as_str().unwrap_or("?").into(),
        virtual_size: v["virtual-size"].as_u64().unwrap_or(0),
        actual_size: v["actual-size"].as_u64().unwrap_or(0),
        backing_file: v["full-backing-filename"].as_str().or(v["backing-filename"].as_str()).map(String::from),
        encrypted: v["encrypted"].as_bool().unwrap_or(false),
        snapshots: v["snapshots"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| SnapshotInfo {
                name: s["name"].as_str().unwrap_or_default().into(),
                date: s["date-sec"].as_u64().unwrap_or(0),
                with_memory: s["vm-state-size"].as_u64().unwrap_or(0) > 0,
            })
            .collect(),
    })
}

fn run_os(loc: &QemuLocator, args: Vec<std::ffi::OsString>) -> Result<String> {
    let refs: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    run(loc, &refs)
}

/// Nieuwe versleutelde qcow2 (LUKS, AES-256-XTS).
pub fn create_encrypted(loc: &QemuLocator, path: &Path, size_gb: u32, key: &KeyFile) -> Result<()> {
    run_os(loc, vec![
        "create".into(), "-q".into(), "-f".into(), "qcow2".into(),
        "--object".into(), key.object().into(), "-o".into(), LUKS.into(),
        path.into(), format!("{size_gb}G").into(),
    ]).map(|_| ())
}

/// Klopt het wachtwoord? (Opent de schijf echt, dus faalt bij een fout wachtwoord.)
pub fn verify_key(loc: &QemuLocator, path: &Path, key: &KeyFile) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["check".into(), "-q".into()];
    a.extend(target(path, Some(key)));
    match run_os(loc, a) {
        // Lekken e.d. zijn geen wachtwoordprobleem; die toont "Schijf controleren".
        Err(Error::Qemu(m)) if !m.contains("Could not open") => Ok(()),
        other => other.map(|_| ()),
    }
}

/// Kopie van een schijf als qcow2, met keuze voor versleuteling van bron en doel.
/// Wordt gebruikt voor versleutelen, ontsleutelen en klonen.
pub fn recode(loc: &QemuLocator, src: &Path, src_key: Option<&KeyFile>, dst: &Path, dst_key: Option<&KeyFile>) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["convert".into(), "-O".into(), "qcow2".into()];
    // Beide sleutels zijn hetzelfde object (zelfde wachtwoord) of er is er maar één.
    let key = src_key.or(dst_key);
    if src_key.is_none()
        && let Some(k) = key {
            a.extend(["--object".into(), k.object().into()]);
        }
    a.extend(target(src, src_key));
    if dst_key.is_some() {
        a.extend(["-o".into(), LUKS.into()]);
    }
    a.push(dst.into());
    run_os(loc, a).map(|_| ())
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
    convert_with_key(loc, src, None, dst, fmt)
}

/// Zoals `convert`, maar een versleutelde bron wordt eerst ontgrendeld
/// (het resultaat is dan onversleuteld: bedoeld voor export naar andere hypervisors).
/// Zoals `convert`, maar met een vast bronformaat (`-f`). QEMU raadt dan niet
/// zelf het formaat: een onbetrouwbare schijf kan zich anders voordoen als een
/// ander formaat om bestanden van de computer in de kopie te trekken.
pub fn convert_from(loc: &QemuLocator, src: &Path, src_format: &str, dst: &Path, fmt: ExportFormat) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["convert".into(), "-f".into(), src_format.into(), "-O".into(), fmt.qemu_name().into()];
    // Snel omzetten: geen compressie (die is traag en maakt de VM niet sneller),
    // 16 parallelle lees- en schrijfopdrachten en geen flush per blok. Het doel is een
    // nieuw bestand dat bij een fout toch weggegooid wordt, dus dat is veilig.
    a.extend(["-m".into(), "16".into(), "-t".into(), "unsafe".into()]);
    a.push(src.into());
    a.push(dst.into());
    run_os(loc, a).map(|_| ())
}

pub fn convert_with_key(loc: &QemuLocator, src: &Path, key: Option<&KeyFile>, dst: &Path, fmt: ExportFormat) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["convert".into(), "-O".into(), fmt.qemu_name().into()];
    if fmt == ExportFormat::Qcow2 {
        a.push("-c".into()); // gecomprimeerd: kleinere bestanden
    }
    if fmt == ExportFormat::Vhd {
        a.extend(["-o".into(), "subformat=dynamic,force_size=on".into()]);
    }
    a.extend(target(src, key));
    a.push(dst.into());
    run_os(loc, a).map(|_| ())
}

/// Nieuwe qcow2-overlay op een basisschijf (voor gekoppelde klonen).
/// `backing` mag relatief zijn t.o.v. de map van `overlay`.
pub fn create_overlay(loc: &QemuLocator, overlay: &Path, backing: &str) -> Result<()> {
    run(loc, os!["create", "-f", "qcow2", "-F", "qcow2", "-b", backing, overlay]).map(|_| ())
}

pub fn resize(loc: &QemuLocator, path: &Path, gb: u32) -> Result<()> {
    resize_with_key(loc, path, None, gb)
}

pub fn resize_with_key(loc: &QemuLocator, path: &Path, key: Option<&KeyFile>, gb: u32) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["resize".into()];
    a.extend(target(path, key));
    a.push(format!("{gb}G").into());
    run_os(loc, a).map(|_| ())
}

/// Offline snapshot: "-c" (maken), "-a" (terugzetten), "-d" (verwijderen).
pub fn snapshot_op(loc: &QemuLocator, path: &Path, key: Option<&KeyFile>, flag: &str, name: &str) -> Result<()> {
    let mut a: Vec<std::ffi::OsString> = vec!["snapshot".into(), flag.into(), name.into()];
    a.extend(target(path, key));
    run_os(loc, a).map(|_| ())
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
    check_with_key(loc, path, None, repair)
}

pub fn check_with_key(loc: &QemuLocator, path: &Path, key: Option<&KeyFile>, repair: bool) -> Result<CheckReport> {
    let mut cmd = background_cmd(loc.img()?);
    cmd.args(["check", "--output=json"]);
    if repair {
        cmd.args(["-r", "all"]);
    }
    // qemu-img check geeft exitcode 2/3 bij gevonden fouten; JSON staat dan nog op stdout.
    let out = cmd.args(target(path, key)).output()?;
    if String::from_utf8_lossy(&out.stderr).contains("Invalid password") {
        return Err(Error::Invalid("verkeerd wachtwoord".into()));
    }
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

/// Is deze qcow2-schijf nog nooit beschreven (net aangemaakt, nog niets
/// geïnstalleerd)? Leest alleen de onversleutelde metadata: werkt dus ook
/// voor versleutelde schijven zonder wachtwoord. Een schijf met een
/// backing-bestand (gekoppelde kloon) of een ander formaat telt als niet leeg.
pub fn is_blank(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut h = [0u8; 48];
    if f.read_exact(&mut h).is_err() || &h[0..4] != b"QFI\xfb" {
        return false;
    }
    let be64 = |b: &[u8]| u64::from_be_bytes(b.try_into().unwrap());
    let backing = be64(&h[8..16]);
    let l1_size = u32::from_be_bytes(h[36..40].try_into().unwrap()) as usize;
    let l1_off = be64(&h[40..48]);
    if backing != 0 || l1_size > 1 << 22 {
        return false;
    }
    let mut l1 = vec![0u8; l1_size * 8];
    if f.seek(SeekFrom::Start(l1_off)).is_err() || f.read_exact(&mut l1).is_err() {
        return false;
    }
    // Een L1-item wijst naar een L2-tabel; zonder L2-tabellen geen data.
    l1.as_chunks::<8>().0.iter().all(|e| be64(e) & 0x00ff_ffff_ffff_fe00 == 0)
}
