//! Hulpprogramma's ín de VM, zonder dat de gebruiker iets hoeft te doen.
//!
//! **Windows-guests** krijgen twee extra stations:
//! - de **virtio-win-cd** van Red Hat/Fedora (drivers + SPICE-agent + QEMU-agent:
//!   klembord, automatische resolutie, netwerk op ARM). YorVM downloadt die één
//!   keer en hangt hem aan elke Windows-VM;
//! - een klein, alleen-lezen **YorVM-station** (label YORVMTOOLS) met een script
//!   en de actuele lijst gedeelde mappen. Bij een automatische installatie
//!   registreert Windows dat script; daarna installeert het zelf de drivers en
//!   koppelt het bij elke aanmelding de gedeelde mappen als netwerkschijf.
//!   Bij een gewone installatie volstaat één dubbelklik op "YorVM drivers installeren.cmd".
//!
//! **Linux-guests** (automatische installatie) krijgen een systemd-dienst die
//! bij elke start alle gedeelde mappen (virtio-9p) koppelt onder /mnt/<naam>.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::Arc;

use serde::Serialize;

use crate::{Error, Result};

/// Officiële, altijd-nieuwste stabiele virtio-win-cd (Fedora-project).
pub const VIRTIO_WIN_URL: &str = "https://fedorapeople.org/groups/virt/virtio-win/direct-downloads/stable-virtio/virtio-win.iso";

/// Label van het YorVM-station in de guest (FAT: max. 11 tekens).
pub const TOOLS_LABEL: &str = "YORVMTOOLS";

pub fn virtio_win_path(data_root: &Path) -> PathBuf {
    data_root.join(".cache").join("virtio-win.iso")
}

/// De cd, als die al gedownload is.
pub fn virtio_win(data_root: &Path) -> Option<PathBuf> {
    let p = virtio_win_path(data_root);
    p.is_file().then_some(p)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    Absent,
    Downloading,
    Ready,
    Failed,
}

/// Voortgang van de download (gedeeld tussen threads).
#[derive(Default)]
pub struct Download {
    state: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    /// Unix-tijd van de laatste poging (na een fout pas na een minuut opnieuw).
    last_try: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadStatus {
    pub state: DownloadState,
    /// 0-100
    pub percent: u8,
}

impl Download {
    pub fn status(&self, data_root: &Path) -> DownloadStatus {
        let state = match self.state.load(Ordering::SeqCst) {
            1 => DownloadState::Downloading,
            3 => DownloadState::Failed,
            _ if virtio_win(data_root).is_some() => DownloadState::Ready,
            _ => DownloadState::Absent,
        };
        let (d, t) = (self.done.load(Ordering::SeqCst), self.total.load(Ordering::SeqCst));
        DownloadStatus { state, percent: (d * 100).checked_div(t).unwrap_or(0).min(100) as u8 }
    }

    /// Start de download op de achtergrond (doet niets als hij al bezig of klaar is).
    pub fn ensure(self: &Arc<Self>, data_root: &Path) {
        if virtio_win(data_root).is_some() {
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if now.saturating_sub(self.last_try.load(Ordering::SeqCst)) < 60 {
            return;
        }
        let cur = self.state.load(Ordering::SeqCst);
        // 1 = bezig; anders (nooit gestart of eerder mislukt) opnieuw proberen.
        if cur == 1 || self.state.compare_exchange(cur, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        self.last_try.store(now, Ordering::SeqCst);
        self.done.store(0, Ordering::SeqCst);
        let me = self.clone();
        let dest = virtio_win_path(data_root);
        std::thread::spawn(move || {
            let ok = download(VIRTIO_WIN_URL, &dest, &me.done, &me.total).is_ok();
            me.state.store(if ok { 2 } else { 3 }, Ordering::SeqCst);
        });
    }
}

/// Download naar `dest` (eerst naar .part, pas bij succes hernoemen).
pub fn download(url: &str, dest: &Path, done: &AtomicU64, total: &AtomicU64) -> Result<()> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = dest.with_extension("part");
    let mut resp = ureq::get(url).call().map_err(|e| Error::Invalid(format!("download mislukt: {e}")))?;
    let len = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    total.store(len, Ordering::SeqCst);
    let mut reader = resp.body_mut().with_config().limit(4 << 30).reader();
    let mut out = std::fs::File::create(&part)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done.fetch_add(n as u64, Ordering::SeqCst);
    }
    out.sync_all()?;
    drop(out);
    // Een cd-image begint op sector 16 met "CD001": controle tegen een foutpagina.
    crate::unattend::Iso::open(&part).map_err(|_| {
        let _ = std::fs::remove_file(&part);
        Error::Invalid("gedownload bestand is geen geldige cd".into())
    })?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// YorVM-station voor Windows
// ---------------------------------------------------------------------------

/// Script in de Windows-guest. Modi:
/// - `-Setup`  (eerste aanmelding, als beheerder): kopieert zichzelf, installeert
///   drivers als de cd er is, en registreert twee taken (drivers bij opstarten,
///   mappen bij aanmelden).
/// - `-Drivers` (bij opstarten, als SYSTEM): drivers installeren zodra de cd er is.
/// - `-Shares` (bij elke aanmelding): gedeelde mappen koppelen en de timer-taak starten.
/// - `-Timer` (blijft draaien): zet de Windows-timer op 1 ms voor een gelijkmatig beeld.
pub const WINDOWS_GUEST_PS1: &str = include_str!("../scripts/guest-windows.ps1");

/// Dubbelklik-bestand voor wie Windows met de hand installeerde.
const WINDOWS_GUEST_CMD: &str = "@echo off\r\nrem YorVM: drivers en gedeelde mappen in deze VM instellen (vraagt beheerdersrechten).\r\npowershell -NoProfile -ExecutionPolicy Bypass -Command \"Start-Process powershell -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','%~dp0yorvm-guest.ps1','-Setup'\"\r\n";

/// Linux: alle virtio-9p-mappen koppelen onder /mnt/<naam>.
pub const LINUX_SHARES_SH: &str = include_str!("../scripts/guest-linux-shares.sh");

/// Linux: seamless-agent (X11) en het installatiescript ervoor.
pub const LINUX_SEAMLESS_SH: &str = include_str!("../scripts/guest-linux-seamless.sh");
pub const LINUX_INSTALL_SH: &str = include_str!("../scripts/guest-linux-install.sh");
/// Linux: controle of alles van YorVM in de VM zit en werkt.
pub const LINUX_CHECK_SH: &str = include_str!("../scripts/guest-linux-check.sh");

/// Windows: dubbelklik-bestand voor de controle (zonder beheerdersrechten).
const WINDOWS_CHECK_CMD: &str = "@echo off\r\nrem YorVM: controleren of alles van YorVM in deze VM zit en werkt.\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0yorvm-guest.ps1\" -Check\r\npause\r\n";

pub const LINUX_SHARES_SERVICE: &str = "[Unit]\nDescription=YorVM: gedeelde mappen koppelen\nAfter=local-fs.target network-online.target\nWants=network-online.target\n\n[Service]\nType=oneshot\nExecStart=/usr/local/sbin/yorvm-shares\nRemainAfterExit=yes\n\n[Install]\nWantedBy=multi-user.target\n";

#[derive(Serialize)]
struct ShareEntry<'a> {
    name: &'a str,
    url: &'a str,
}

/// Maak (of ververs) de inhoud van het YorVM-station: script + actuele mappen.
pub fn write_tools_dir(dir: &Path, shares: &[(String, String)]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("yorvm-guest.ps1"), WINDOWS_GUEST_PS1.replace("\r\n", "\n").replace('\n', "\r\n"))?;
    std::fs::write(dir.join("YorVM drivers installeren.cmd"), WINDOWS_GUEST_CMD)?;
    // Oude naam (tot november 2026) opruimen, zodat er maar één knop staat.
    let _ = std::fs::remove_file(dir.join("Installeer YorVM.cmd"));
    let entries: Vec<ShareEntry> = shares.iter().map(|(n, u)| ShareEntry { name: n, url: u }).collect();
    std::fs::write(dir.join("shares.json"), serde_json::to_string_pretty(&serde_json::json!({ "shares": entries }))?)?;
    // Zelfde lijst voor Linux-guests (eenvoudig te lezen in een shell-script).
    let txt: String = shares.iter().map(|(n, u)| format!("{n} {u}\n")).collect();
    std::fs::write(dir.join("shares.txt"), txt)?;
    std::fs::write(dir.join("yorvm-seamless.sh"), LINUX_SEAMLESS_SH)?;
    std::fs::write(dir.join("installeer-linux.sh"), LINUX_INSTALL_SH)?;
    std::fs::write(dir.join("yorvm-check.sh"), LINUX_CHECK_SH)?;
    std::fs::write(dir.join("Controleer YorVM.cmd"), WINDOWS_CHECK_CMD)?;
    std::fs::write(
        dir.join("LEESMIJ.txt"),
        "Dit station hoort bij YorVM. Het installeert de drivers voor deze VM en koppelt je gedeelde mappen.\r\nWindows: dubbelklik op \"YorVM drivers installeren.cmd\" (als administrator) en daarna op \"Controleer YorVM.cmd\".\r\nLinux: sudo apt install x11-utils, dan sudo sh installeer-linux.sh vanaf dit station, afmelden en aanmelden in een X11-sessie (Ubuntu 25.10+: geen GNOME op Xorg meer, installeer xfce4 en kies Xfce Session). Controle: sh yorvm-check.sh. Staat het station niet onder /media, dan: sudo mount -o ro /dev/sda1 /mnt\r\nMeer uitleg: docs/LINUX-GUEST.md in YorVM.\r\n",
    )?;
    Ok(())
}

/// Opdracht voor FirstLogonCommands (automatische Windows-installatie).
pub fn windows_first_logon_command() -> String {
    format!(
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$v = Get-Volume -FileSystemLabel {TOOLS_LABEL} -ErrorAction SilentlyContinue | Select-Object -First 1; if ($v) {{ & ($v.DriveLetter + ':\\yorvm-guest.ps1') -Setup }}\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_dir_contents() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Installeer YorVM.cmd"), "oud").unwrap();
        write_tools_dir(d.path(), &[("docs".into(), "http://10.0.2.2:41000/abc/docs".into())]).unwrap();
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.path().join("shares.json")).unwrap()).unwrap();
        assert_eq!(j["shares"][0]["url"], "http://10.0.2.2:41000/abc/docs");
        assert_eq!(std::fs::read_to_string(d.path().join("shares.txt")).unwrap(), "docs http://10.0.2.2:41000/abc/docs\n");
        let ps = std::fs::read_to_string(d.path().join("yorvm-guest.ps1")).unwrap();
        assert!(ps.contains("\r\n") && ps.contains("virtio-win-guest-tools.exe"));
        assert!(ps.contains("timeBeginPeriod(1)") && ps.contains("[switch]$Timer"), "timer voor vloeiend beeld");
        assert!(ps.contains("[switch]$Seamless") && ps.contains("org.yorvm.seamless.0"), "seamless-agent");
        assert!(ps.contains("[switch]$Check"), "controle in de VM");
        assert!(d.path().join("YorVM drivers installeren.cmd").exists() && !d.path().join("Installeer YorVM.cmd").exists(), "duidelijke naam, oude weg");
        assert!(d.path().join("Controleer YorVM.cmd").exists() && d.path().join("yorvm-check.sh").exists());
        assert!(!ps.contains("\r\r"), "geen dubbele regeleinden (CR CR LF)");
        assert!(windows_first_logon_command().len() < 1024, "FirstLogonCommands-limiet");
        assert!(TOOLS_LABEL.len() <= 11);
    }

    /// De agent zet de schermindeling van YorVM om in xrandr- of gdctl-opdrachten
    /// (met nep-programma's, zodat het overal draait waar sh bestaat).
    #[cfg(unix)]
    #[test]
    fn linux_agent_applies_screen_layout() {
        use std::os::unix::fs::PermissionsExt;
        let run = |with_xrandr: bool, layout: &str| -> String {
            let d = tempfile::tempdir().unwrap();
            let bin = d.path().join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let log = d.path().join("log");
            if with_xrandr {
                std::fs::write(bin.join("xrandr"), "#!/bin/sh\nif [ \"$1\" = --query ]; then printf 'Screen 0\\nVirtual-1 connected primary\\nVirtual-2 connected\\nVirtual-3 connected\\nVirtual-4 connected\\n'; exit 0; fi\necho \"xrandr $*\" >> \"$LOG\"\n").unwrap();
            }
            std::fs::write(bin.join("gdctl"), "#!/bin/sh\nif [ \"$1\" = show ]; then printf 'Monitors:\\n  Monitor Virtual-1\\n  Monitor Virtual-2\\n  Monitor Virtual-3\\n'; exit 0; fi\necho \"gdctl $*\" >> \"$LOG\"\n").unwrap();
            for f in std::fs::read_dir(&bin).unwrap().flatten() {
                std::fs::set_permissions(f.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let port = d.path().join("port");
            std::fs::write(&port, format!("{layout}\n")).unwrap();
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
            let mut c = std::process::Command::new("sh");
            c.args(["-c", LINUX_SEAMLESS_SH]).env("PATH", path).env("LOG", &log).env("YORVM_SEAMLESS_PORT", &port).env("YORVM_SEAMLESS_ONCE", "1").env_remove("WAYLAND_DISPLAY");
            if with_xrandr { c.env("DISPLAY", ":0"); } else { c.env_remove("DISPLAY"); }
            assert!(c.status().unwrap().success());
            for _ in 0..40 {
                if log.exists() { break; }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            std::fs::read_to_string(&log).unwrap_or_default()
        };
        let x = run(true, r#"{"layout":["mirror","extend","off"]}"#);
        assert!(x.contains("--output Virtual-2 --auto --same-as Virtual-1"), "{x}");
        assert!(x.contains("--output Virtual-3 --auto --right-of Virtual-1"), "{x}");
        assert!(x.contains("--output Virtual-4 --off"), "{x}");
        let g = run(false, r#"{"layout":["mirror","extend"]}"#);
        assert!(g.contains("gdctl set --logical-monitor --primary --monitor Virtual-1 --monitor Virtual-2 --logical-monitor --monitor Virtual-3 --right-of Virtual-1"), "{g}");
    }

    /// Shell-controle van de Linux-scripts: alleen waar sh bestaat.
    #[cfg(unix)]
    #[test]
    fn linux_script_is_valid_shell() {
        for sh in [LINUX_SEAMLESS_SH, LINUX_INSTALL_SH, LINUX_CHECK_SH] {
            assert!(std::process::Command::new("sh").args(["-n", "-c", sh]).status().unwrap().success());
        }
        let st = std::process::Command::new("sh").args(["-n", "-c", LINUX_SHARES_SH]).status().unwrap();
        assert!(st.success());
    }

    #[test]
    fn download_rejects_non_iso() {
        // Lokale HTTP-server die geen cd teruggeeft.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b);
                let body = "geen cd";
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("x.iso");
        let (done, total) = (AtomicU64::new(0), AtomicU64::new(0));
        assert!(download(&format!("http://127.0.0.1:{port}/x.iso"), &dest, &done, &total).is_err());
        assert!(!dest.exists() && !dest.with_extension("part").exists());
        assert_eq!(total.load(Ordering::SeqCst), 7);
    }
}
