//! Teststart na een import: start de VM kort op een wegwerpkopie en kijkt of
//! ze echt opkomt. De geïmporteerde schijf wordt alleen gelezen (de kopie
//! schrijft in een tijdelijke laag), dus de VM zelf blijft zoals hij na de
//! import was. Bij een mislukking stelt YorVM een herstelrecept voor.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::host::HostInfo;
use crate::launch::{self, DisplayMode};
use crate::qemu::QemuLocator;
use crate::store::Store;
use crate::vm::{DiskBus, NicModel, VmConfig};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Ok,
    Warn,
    Fail,
}

/// Wat op het scherm te zien was na de wachttijd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Screen {
    /// Alleen zwart: de guest heeft (nog) niets getekend.
    Black,
    /// Grotendeels blauw: zeer waarschijnlijk een Windows-foutscherm (BSOD).
    Blue,
    /// Er staat beeld.
    Active,
    /// Geen beeld op te halen.
    Unknown,
}

/// Een voorgestelde, omkeerbare wijziging van de instellingen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipeChange {
    DiskBusSata,
    NicE1000,
    UefiOff,
    UefiOn,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recipe {
    pub change: RecipeChange,
    pub title: String,
    pub why: String,
}

impl Recipe {
    /// Past de wijziging toe op een VM-configuratie (alleen instellingen, de
    /// schijf zelf blijft ongemoeid, dus terugdraaien kan altijd).
    pub fn apply(&self, vm: &mut VmConfig) {
        match self.change {
            RecipeChange::DiskBusSata => vm.disk_bus = DiskBus::Sata,
            RecipeChange::NicE1000 => vm.nic = NicModel::E1000,
            RecipeChange::UefiOff => {
                vm.uefi = false;
                vm.secure_boot = false;
            }
            RecipeChange::UefiOn => vm.uefi = true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TestStart {
    pub verdict: Verdict,
    pub message: String,
    pub seconds: u64,
    pub accelerator: Option<String>,
    pub screen: Screen,
    pub log_tail: String,
    pub recipes: Vec<Recipe>,
}

/// Bekijkt een PPM-schermafdruk (P6, wat QEMU's `screendump` levert).
pub fn analyze_ppm(data: &[u8]) -> Screen {
    // Kop: "P6\n<breedte> <hoogte>\n255\n", met eventuele commentaarregels.
    let mut pos = 0;
    let mut tokens: Vec<String> = Vec::new();
    while tokens.len() < 4 && pos < data.len() {
        while pos < data.len() && data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos < data.len() && data[pos] == b'#' {
            while pos < data.len() && data[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        let start = pos;
        while pos < data.len() && !data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        tokens.push(String::from_utf8_lossy(&data[start..pos]).into_owned());
    }
    pos += 1; // één witruimte na maxval
    if tokens.len() < 4 || tokens[0] != "P6" || pos > data.len() {
        return Screen::Unknown;
    }
    let pixels = &data[pos..];
    let count = pixels.len() / 3;
    if count == 0 {
        return Screen::Unknown;
    }
    let (mut dark, mut blue) = (0usize, 0usize);
    for p in pixels.as_chunks::<3>().0 {
        let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
        if r < 24 && g < 24 && b < 24 {
            dark += 1;
        }
        if b > 90 && b > r + 50 && b > g {
            blue += 1;
        }
    }
    if dark * 100 >= count * 99 {
        Screen::Black
    } else if blue * 100 >= count * 60 {
        Screen::Blue
    } else {
        Screen::Active
    }
}

/// Herstelrecepten voor een VM die niet goed opkwam. Alleen wijzigingen die
/// veilig en omkeerbaar zijn, en alleen als ze nog iets veranderen.
pub fn recipes_for(vm: &VmConfig, screen: Screen, died: bool) -> Vec<Recipe> {
    let mut r = Vec::new();
    if !(died || matches!(screen, Screen::Black | Screen::Blue)) {
        return r;
    }
    if vm.disk_bus != DiskBus::Sata {
        r.push(Recipe {
            change: RecipeChange::DiskBusSata,
            title: "Schijf op SATA zetten".into(),
            why: "De guest kent SATA/AHCI altijd; een ontbrekende virtio- of NVMe-driver geeft vaak een blauw scherm (INACCESSIBLE_BOOT_DEVICE).".into(),
        });
    }
    if vm.nic != NicModel::E1000 {
        r.push(Recipe {
            change: RecipeChange::NicE1000,
            title: "Netwerkkaart op Intel e1000 zetten".into(),
            why: "Bijna elk besturingssysteem heeft een driver voor de e1000, ook zonder virtio.".into(),
        });
    }
    if vm.uefi && !vm.arch.needs_uefi() {
        r.push(Recipe {
            change: RecipeChange::UefiOff,
            title: "Opstarten met BIOS in plaats van UEFI".into(),
            why: "Is de VM met BIOS geïnstalleerd, dan start UEFI niet (zwart scherm).".into(),
        });
    } else if !vm.uefi && !vm.arch.needs_uefi() {
        r.push(Recipe {
            change: RecipeChange::UefiOn,
            title: "Opstarten met UEFI in plaats van BIOS".into(),
            why: "Is de VM met UEFI geïnstalleerd, dan start BIOS niet (zwart scherm).".into(),
        });
    }
    r
}

/// Start `id` uit `store` op een wegwerpkopie in `tmp` en bekijkt het resultaat.
/// De VM in `store` wordt niet gewijzigd.
pub fn test_start(store: &Store, id: &str, loc: &QemuLocator, host: &HostInfo, tmp: &Path, wait: Duration) -> Result<TestStart> {
    let vm = store.get(id)?;
    if vm.encrypted {
        return Err(Error::Invalid("een versleutelde VM heeft een wachtwoord nodig; teststart slaat die over".into()));
    }
    std::fs::create_dir_all(tmp)?;
    let tstore = Store::at(tmp.join("vms"))?;
    let mut t = vm.clone();
    t.id = "teststart".into();
    t.name = format!("Teststart {}", vm.name);
    // Alleen wat de start zelf test: geen netwerk, USB, mappen of geluid.
    t.network = crate::vm::NetMode::None;
    t.extra_nics.clear();
    t.usb_devices.clear();
    t.shares.clear();
    t.sound = false;
    t.iso = None;
    t.unattended_pending = false;
    tstore.save(&t)?;
    let backing = std::fs::canonicalize(store.disk_path(id))?;
    crate::disk::create_overlay(loc, &tstore.disk_path(&t.id), &backing.to_string_lossy())?;

    let started = Instant::now();
    let mut run = match launch::start(&tstore, loc, host, &t, false, DisplayMode::Headless) {
        Ok(r) => r,
        Err(e) => {
            return Ok(TestStart {
                verdict: Verdict::Fail,
                message: format!("De VM kon niet starten: {e}"),
                seconds: started.elapsed().as_secs(),
                accelerator: None,
                screen: Screen::Unknown,
                log_tail: String::new(),
                recipes: recipes_for(&vm, Screen::Unknown, true),
            });
        }
    };
    let mut died = false;
    while started.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(500));
        if !run.alive() {
            died = true;
            break;
        }
    }
    let accelerator = run.info.accelerator.clone();
    let mut screen = Screen::Unknown;
    if !died {
        let shot = tmp.join("screen.ppm");
        if let Ok(mut q) = crate::qmp::Qmp::connect(run.info.qmp_port) {
            if q.execute("screendump", Some(serde_json::json!({ "filename": shot.to_string_lossy() }))).is_ok() {
                screen = analyze_ppm(&std::fs::read(&shot).unwrap_or_default());
            }
            let _ = q.quit();
        }
    }
    let log_tail = crate::qemu::log_tail(&run.log, 12);
    let _ = run.qemu.kill();
    let _ = run.qemu.wait();
    run.alive();
    let seconds = started.elapsed().as_secs();

    let (verdict, message) = if died {
        (Verdict::Fail, "De VM stopte meteen na het starten. Zie het logboek hieronder.".to_string())
    } else {
        match screen {
            Screen::Active => (Verdict::Ok, format!("De VM draait en toont beeld na {seconds} seconden.")),
            Screen::Blue => (Verdict::Fail, "De VM draait, maar toont een blauw scherm: Windows start niet goed op deze hardware.".into()),
            Screen::Black => (Verdict::Warn, "De VM draait, maar het scherm blijft zwart. Dat kan een trage start zijn, of een verkeerde firmware.".into()),
            Screen::Unknown => (Verdict::Warn, "De VM draait, maar het scherm was niet uit te lezen.".into()),
        }
    };
    let recipes = if verdict == Verdict::Ok { Vec::new() } else { recipes_for(&vm, screen, died) };
    Ok(TestStart { verdict, message, seconds, accelerator, screen, log_tail, recipes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ppm(w: usize, h: usize, px: [u8; 3]) -> Vec<u8> {
        let mut d = format!("P6\n# QEMU\n{w} {h}\n255\n").into_bytes();
        for _ in 0..w * h {
            d.extend(px);
        }
        d
    }

    #[test]
    fn reads_black_blue_and_active_screens() {
        assert_eq!(analyze_ppm(&ppm(32, 16, [0, 0, 0])), Screen::Black);
        assert_eq!(analyze_ppm(&ppm(32, 16, [0, 120, 215])), Screen::Blue);
        assert_eq!(analyze_ppm(&ppm(32, 16, [200, 200, 200])), Screen::Active);
        assert_eq!(analyze_ppm(b"geen beeld"), Screen::Unknown);
        assert_eq!(analyze_ppm(&ppm(0, 0, [0, 0, 0])), Screen::Unknown);
    }

    fn vm(bus: DiskBus, nic: NicModel, uefi: bool) -> VmConfig {
        let mut v = crate::templates::find("windows10").unwrap().instantiate("T");
        v.disk_bus = bus;
        v.nic = nic;
        v.uefi = uefi;
        v
    }

    #[test]
    fn recipes_only_change_what_is_not_yet_safe() {
        let r = recipes_for(&vm(DiskBus::Virtio, NicModel::Virtio, true), Screen::Blue, false);
        let kinds: Vec<_> = r.iter().map(|x| x.change.clone()).collect();
        assert_eq!(kinds, vec![RecipeChange::DiskBusSata, RecipeChange::NicE1000, RecipeChange::UefiOff]);
        // Al op SATA en e1000: alleen de firmware blijft over.
        let r = recipes_for(&vm(DiskBus::Sata, NicModel::E1000, false), Screen::Black, false);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].change, RecipeChange::UefiOn);
        // Gezond: geen recepten.
        assert!(recipes_for(&vm(DiskBus::Virtio, NicModel::Virtio, true), Screen::Active, false).is_empty());
    }

    #[test]
    fn recipes_apply_and_are_reversible_settings() {
        let mut v = vm(DiskBus::Virtio, NicModel::Virtio, true);
        for r in recipes_for(&v.clone(), Screen::Blue, false) {
            r.apply(&mut v);
        }
        assert_eq!((v.disk_bus, v.nic, v.uefi), (DiskBus::Sata, NicModel::E1000, false));
    }
}
