//! Helper tools inside the VM, without the user having to do anything.
//!
//! **Windows guests** get two extra stations:
//! - the **virtio-win CD** from Red Hat/Fedora (drivers + SPICE agent + QEMU agent:
//!   clipboard, automatic resolution, network on ARM). YorVM downloads it once
//!   and attaches it to every Windows VM;
//! - a small, read-only **YorVM station** (label YORVMTOOLS) with a script
//!   and the current list of shared folders. With an automatic installation
//!   Windows registers that script; afterwards it installs the drivers itself and
//!   mounts the shared folders as network drives at every sign-in.
//!   With a normal installation one double-click on "Install YorVM drivers.cmd" is enough.
//!
//! **Linux guests** (automatic installation) get a systemd service that mounts
//! all shared folders (virtio-9p) under /mnt/<name> at every start.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::Arc;

use serde::Serialize;

use crate::{Error, Result};

/// Official, always-latest stable virtio-win CD (Fedora project).
pub const VIRTIO_WIN_URL: &str = "https://fedorapeople.org/groups/virt/virtio-win/direct-downloads/stable-virtio/virtio-win.iso";

/// Label of the YorVM station in the guest (FAT: at most 11 characters).
pub const TOOLS_LABEL: &str = "YORVMTOOLS";

pub fn virtio_win_path(data_root: &Path) -> PathBuf {
    data_root.join(".cache").join("virtio-win.iso")
}

/// The CD, if it was already downloaded.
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

/// Download progress (shared between threads).
#[derive(Default)]
pub struct Download {
    state: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    /// Unix time of the last attempt (after an error, retry only after a minute).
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

    /// Start the download in the background (does nothing if it is already busy or done).
    pub fn ensure(self: &Arc<Self>, data_root: &Path) {
        if virtio_win(data_root).is_some() {
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if now.saturating_sub(self.last_try.load(Ordering::SeqCst)) < 60 {
            return;
        }
        let cur = self.state.load(Ordering::SeqCst);
        // 1 = busy; otherwise (never started or failed before) try again.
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

/// Download to `dest` (first to .part, renamed only on success).
pub fn download(url: &str, dest: &Path, done: &AtomicU64, total: &AtomicU64) -> Result<()> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = dest.with_extension("part");
    let mut resp = ureq::get(url).call().map_err(|e| Error::Invalid(format!("download failed: {e}")))?;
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
    // A CD image starts at sector 16 with "CD001": check against an error page.
    crate::unattend::Iso::open(&part).map_err(|_| {
        let _ = std::fs::remove_file(&part);
        Error::Invalid("downloaded file is not a valid CD".into())
    })?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// YorVM station for Windows
// ---------------------------------------------------------------------------

/// Script in the Windows guest. Modes:
/// - `-Setup`  (first sign-in, as administrator): copies itself, installs
///   drivers if the CD is there, and registers two tasks (drivers at startup,
///   folders at sign-in).
/// - `-Drivers` (at startup, as SYSTEM): install drivers as soon as the CD is there.
/// - `-Shares` (at every sign-in): mount the shared folders and start the timer task.
/// - `-Timer` (keeps running): sets the Windows timer to 1 ms for an even image.
pub const WINDOWS_GUEST_PS1: &str = include_str!("../scripts/guest-windows.ps1");

/// Double-click file for whoever installed Windows by hand.
const WINDOWS_GUEST_CMD: &str = "@echo off\r\nrem YorVM: set up drivers and shared folders in this VM (asks for administrator rights).\r\npowershell -NoProfile -ExecutionPolicy Bypass -Command \"Start-Process powershell -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','%~dp0yorvm-guest.ps1','-Setup'\"\r\n";

/// Linux: mount all virtio-9p folders under /mnt/<name>.
pub const LINUX_SHARES_SH: &str = include_str!("../scripts/guest-linux-shares.sh");

/// Linux: seamless agent (X11) and the install script for it.
pub const LINUX_SEAMLESS_SH: &str = include_str!("../scripts/guest-linux-seamless.sh");
pub const LINUX_INSTALL_SH: &str = include_str!("../scripts/guest-linux-install.sh");
/// Linux: check that everything of YorVM is in the VM and works.
pub const LINUX_CHECK_SH: &str = include_str!("../scripts/guest-linux-check.sh");

/// Windows: double-click file for the check (without administrator rights).
const WINDOWS_CHECK_CMD: &str = "@echo off\r\nrem YorVM: check that everything of YorVM is in this VM and works.\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0yorvm-guest.ps1\" -Check\r\npause\r\n";

pub const LINUX_SHARES_SERVICE: &str = "[Unit]\nDescription=YorVM: mount shared folders\nAfter=local-fs.target network-online.target\nWants=network-online.target\n\n[Service]\nType=oneshot\nExecStart=/usr/local/sbin/yorvm-shares\nRemainAfterExit=yes\n\n[Install]\nWantedBy=multi-user.target\n";

#[derive(Serialize)]
struct ShareEntry<'a> {
    name: &'a str,
    url: &'a str,
}

/// Create (or refresh) the contents of the YorVM station: script + current folders.
pub fn write_tools_dir(dir: &Path, shares: &[(String, String)]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("yorvm-guest.ps1"), WINDOWS_GUEST_PS1.replace("\r\n", "\n").replace('\n', "\r\n"))?;
    std::fs::write(dir.join("Install YorVM drivers.cmd"), WINDOWS_GUEST_CMD)?;
    // Clean up the old name (until November 2026), so there is only one button.
    let _ = std::fs::remove_file(dir.join("Installeer YorVM.cmd"));
    let entries: Vec<ShareEntry> = shares.iter().map(|(n, u)| ShareEntry { name: n, url: u }).collect();
    std::fs::write(dir.join("shares.json"), serde_json::to_string_pretty(&serde_json::json!({ "shares": entries }))?)?;
    // Same list for Linux guests (easy to read in a shell script).
    let txt: String = shares.iter().map(|(n, u)| format!("{n} {u}\n")).collect();
    std::fs::write(dir.join("shares.txt"), txt)?;
    std::fs::write(dir.join("yorvm-seamless.sh"), LINUX_SEAMLESS_SH)?;
    std::fs::write(dir.join("install-linux.sh"), LINUX_INSTALL_SH)?;
    std::fs::write(dir.join("yorvm-check.sh"), LINUX_CHECK_SH)?;
    std::fs::write(dir.join("Check YorVM.cmd"), WINDOWS_CHECK_CMD)?;
    std::fs::write(
        dir.join("LEESMIJ.txt"),
        "This station belongs to YorVM. It installs the drivers for this VM and mounts your shared folders.\r\nWindows: double-click \"Install YorVM drivers.cmd\" (as administrator) and then \"Check YorVM.cmd\".\r\nLinux: sudo apt install x11-utils, then sudo sh install-linux.sh from this station, log out and back in to an X11 session (Ubuntu 25.10+: no GNOME on Xorg anymore, install xfce4 and choose Xfce Session). Check: sh yorvm-check.sh. If the station is not under /media: sudo mount -o ro /dev/sda1 /mnt\r\nMore information: docs/LINUX-GUEST.md in YorVM.\r\n",
    )?;
    Ok(())
}

/// Command for FirstLogonCommands (automatic Windows installation).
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
        assert!(ps.contains("timeBeginPeriod(1)") && ps.contains("[switch]$Timer"), "timer for smooth image");
        assert!(ps.contains("[switch]$Seamless") && ps.contains("org.yorvm.seamless.0"), "seamless agent");
        assert!(ps.contains("[switch]$Check"), "check in the VM");
        assert!(d.path().join("Install YorVM drivers.cmd").exists() && !d.path().join("Installeer YorVM.cmd").exists(), "clear name, old name removed");
        assert!(d.path().join("Check YorVM.cmd").exists() && d.path().join("yorvm-check.sh").exists());
        assert!(!ps.contains("\r\r"), "no double line endings (CR CR LF)");
        assert!(windows_first_logon_command().len() < 1024, "FirstLogonCommands limit");
        assert!(TOOLS_LABEL.len() <= 11);
    }

    /// The agent turns the screen layout of YorVM into xrandr or gdctl commands
    /// (with fake programs, so it runs wherever sh exists).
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

    /// Shell check of the Linux scripts: only where sh exists.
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
        // Local HTTP server that returns no CD.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b);
                let body = "not iso";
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
