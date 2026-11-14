//! "Terminal (SSH)": een terminal op de host met een SSH-sessie naar de VM.
//!
//! Plakken, het toetsenbord van de host en een groot venster werken dan
//! gewoon, ook in een VM zonder grafische omgeving (daar werkt het gedeelde
//! klembord niet). De VM moet een SSH-server hebben (automatische installatie
//! van YorVM zet die erbij) en een NAT-netwerkkaart; YorVM zet de port
//! forwarding naar poort 22 zelf op.
//!
//! Alle waarden die in de opdracht komen, worden vooraf gecontroleerd (cijfers,
//! een gewone gebruikersnaam, een id van letters en cijfers): er kan dus niets
//! extra in de opdrachtregel terechtkomen.

use std::process::Command;

use crate::host::HostOs;
use crate::{Error, Result};

/// Gewone Linux-gebruikersnaam: kleine letters, cijfers, `_` en `-`, niet met
/// een cijfer of `-` beginnend, hooguit 32 tekens.
pub fn valid_user(u: &str) -> bool {
    let mut c = u.chars();
    matches!(c.next(), Some(f) if f.is_ascii_lowercase() || f == '_')
        && u.len() <= 32
        && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Argumenten voor `ssh`. Per VM een eigen alias voor de host-sleutel: alle
/// VM's zijn 127.0.0.1, dus anders zou elke VM de sleutel van een andere "zijn".
pub fn ssh_args(port: u16, user: &str, vm_id: &str) -> Result<Vec<String>> {
    if !valid_user(user) {
        return Err(Error::Invalid("ongeldige gebruikersnaam (kleine letters, cijfers, _ en -)".into()));
    }
    let alias: String = vm_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    Ok(vec![
        "-p".into(),
        port.to_string(),
        "-o".into(),
        format!("HostKeyAlias=yorvm-{alias}"),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        format!("{user}@127.0.0.1"),
    ])
}

fn on_path(program: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&paths).any(|d| d.join(program).is_file())
}

/// Opent een terminalvenster op de host met `ssh <args>`.
pub fn open(os: HostOs, args: &[String], title: &str) -> Result<()> {
    let title: String = title.chars().filter(|c| c.is_ascii_alphanumeric() || " -_.".contains(*c)).take(60).collect();
    let spawned = match os {
        HostOs::Windows => {
            let wt = std::env::var_os("LOCALAPPDATA")
                .map(|d| std::path::Path::new(&d).join("Microsoft\\WindowsApps\\wt.exe"))
                .filter(|p| p.is_file());
            if let Some(wt) = wt {
                Command::new(wt).args(["new-tab", "--title", &title, "ssh"]).args(args).spawn()
            } else {
                // `start` opent een nieuw consolevenster met ssh erin.
                crate::qemu::background_cmd("cmd").args(["/c", "start", &title, "ssh"]).args(args).spawn()
            }
        }
        HostOs::MacOs => {
            let line = std::iter::once("ssh".to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
            Command::new("osascript")
                .args(["-e", &format!("tell application \"Terminal\" to do script \"{line}\""), "-e", "tell application \"Terminal\" to activate"])
                .spawn()
        }
        _ => {
            let candidates: [(&str, &[&str]); 5] = [
                ("x-terminal-emulator", &["-e"]),
                ("gnome-terminal", &["--"]),
                ("konsole", &["-e"]),
                ("xfce4-terminal", &["-x"]),
                ("xterm", &["-e"]),
            ];
            match candidates.iter().find(|(p, _)| on_path(p)) {
                Some((p, flag)) => Command::new(p).args(*flag).arg("ssh").args(args).spawn(),
                None => return Err(Error::Invalid("geen terminalprogramma gevonden (b.v. gnome-terminal of xterm)".into())),
            }
        }
    };
    spawned.map(|_| ()).map_err(|e| Error::Invalid(format!("terminal openen mislukt: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_and_args() {
        assert!(valid_user("yorben") && valid_user("_svc") && valid_user("a-b_1"));
        for bad in ["", "Root", "1abc", "-x", "a b", "a;rm", "a@b", &"a".repeat(33)] {
            assert!(!valid_user(bad), "{bad}");
        }
        let a = ssh_args(40022, "yorben", "debian-test").unwrap();
        assert_eq!(a, ["-p", "40022", "-o", "HostKeyAlias=yorvm-debian-test", "-o", "StrictHostKeyChecking=accept-new", "yorben@127.0.0.1"]);
        assert!(ssh_args(1, "x;y", "v").is_err());
        assert_eq!(ssh_args(1, "a", "x\"; rm -rf /").unwrap()[3], "HostKeyAlias=yorvm-xrm-rf");
    }
}
