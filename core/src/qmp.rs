//! Minimale QMP-client (QEMU Machine Protocol) over TCP.
//! Gebruikt voor live snapshots, netjes afsluiten, pauzeren en status.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{json, Value};

use crate::{Error, Result};

pub struct Qmp {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    broken: bool,
}

impl Qmp {
    pub fn connect(port: u16) -> Result<Self> {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        // De begroeting kan wachten tot een andere client (b.v. de opstart-
        // toetsen) klaar is: QEMU bedient er maar een tegelijk.
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        let writer = stream.try_clone()?;
        let mut qmp = Qmp { reader: BufReader::new(stream), writer, broken: false };
        // Begroeting lezen, dan capabilities onderhandelen.
        let greeting = qmp.read_message()?;
        if greeting.get("QMP").is_none() {
            return Err(Error::Qmp("geen QMP-begroeting ontvangen".into()));
        }
        qmp.execute("qmp_capabilities", None)?;
        qmp.reader.get_ref().set_read_timeout(Some(Duration::from_secs(30)))?;
        Ok(qmp)
    }

    /// True zodra de verbinding niet meer te vertrouwen is (I/O-fout, time-out of
    /// gesloten). Zo'n verbinding mag niet hergebruikt worden.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    fn read_message(&mut self) -> Result<Value> {
        let r = self.read_message_inner();
        if matches!(r, Err(Error::Io(_)) | Err(Error::Json(_))) || matches!(&r, Err(Error::Qmp(m)) if m == "verbinding gesloten") {
            self.broken = true;
        }
        r
    }

    fn read_message_inner(&mut self) -> Result<Value> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                return Err(Error::Qmp("verbinding gesloten".into()));
            }
            if !line.trim().is_empty() {
                return Ok(serde_json::from_str(&line)?);
            }
        }
    }

    /// Wacht op het volgende asynchrone event (b.v. SHUTDOWN). Blokkeert.
    pub fn next_event(&mut self) -> Result<Value> {
        self.reader.get_ref().set_read_timeout(None)?;
        loop {
            let msg = self.read_message()?;
            if msg.get("event").is_some() {
                return Ok(msg);
            }
        }
    }

    /// Voer een QMP-commando uit en geef `return` terug. Events worden overgeslagen.
    pub fn execute(&mut self, cmd: &str, args: Option<Value>) -> Result<Value> {
        let mut msg = json!({ "execute": cmd });
        if let Some(a) = args {
            msg["arguments"] = a;
        }
        let mut line = serde_json::to_string(&msg)?;
        line.push('\n');
        if let Err(e) = self.writer.write_all(line.as_bytes()) {
            self.broken = true;
            return Err(e.into());
        }
        loop {
            let resp = self.read_message()?;
            if let Some(r) = resp.get("return") {
                return Ok(r.clone());
            }
            if let Some(e) = resp.get("error") {
                return Err(Error::Qmp(e["desc"].as_str().unwrap_or("onbekende fout").into()));
            }
            // anders: een asynchroon event, negeren
        }
    }

    /// HMP-commando via QMP (voor savevm/loadvm, die geen stabiele QMP-variant hebben).
    pub fn hmp(&mut self, command_line: &str) -> Result<String> {
        let r = self.execute("human-monitor-command", Some(json!({ "command-line": command_line })))?;
        let out = r.as_str().unwrap_or_default().trim().to_string();
        // HMP meldt fouten als tekst in plaats van via een QMP-error.
        if out.to_lowercase().starts_with("error") {
            return Err(Error::Qmp(out));
        }
        Ok(out)
    }

    pub fn save_snapshot(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        self.hmp_around_vdagent(&format!("savevm {name}"))
    }

    /// Snapshot terwijl de VM draait. Met werkgeheugen (savevm) waar de
    /// hypervisor dat toelaat; kan dat niet (WHPX op Windows kent geen
    /// geheugenbewaking voor migratie, dus ook geen savevm), dan een snapshot
    /// van alleen de schijf, zoals een stroomonderbreking op dat moment.
    /// Geeft `true` als het werkgeheugen meekwam.
    pub fn save_snapshot_live(&mut self, name: &str) -> Result<bool> {
        match self.save_snapshot(name) {
            Ok(()) => Ok(true),
            Err(e) if is_state_blocked(&e) => {
                self.execute("blockdev-snapshot-internal-sync", Some(json!({ "device": "disk0", "name": name })))?;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Snapshot verwijderen terwijl de VM draait. Met UEFI weigert `delvm`
    /// ("Device 'pflash1' is writable but does not support snapshots"), net als
    /// bij WHPX; dan alleen de schijfsnapshot verwijderen (F61).
    pub fn delete_snapshot_live(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        match self.hmp(&format!("delvm {name}")) {
            Ok(_) => Ok(()),
            Err(e) if is_state_blocked(&e) => {
                self.execute("blockdev-snapshot-delete-internal-sync", Some(json!({ "device": "disk0", "name": name })))?;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub fn load_snapshot(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        self.hmp_around_vdagent(&format!("loadvm {name}"))?;
        // Terugzetten loopt asynchroon af; wacht tot de VM weer normaal draait.
        for _ in 0..250 {
            if self.status()? != "restore-vm" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(())
    }

    /// QEMU's klembordkanaal (qemu-vdagent) blokkeert savevm/loadvm. Het kanaal
    /// wordt daarom vooraf heel even losgekoppeld en daarna (ook bij een fout)
    /// weer aangesloten. De guest merkt alleen dat het klembord kort wegvalt.
    fn hmp_around_vdagent(&mut self, cmd: &str) -> Result<()> {
        let was_running = self.status()? == "running";
        let has_vdagent = self.execute("query-chardev", None)?.as_array()
            .is_some_and(|a| a.iter().any(|c| c["label"] == "vdagent"));
        if has_vdagent {
            self.execute("device_del", Some(json!({ "id": "yorvm-vdport" })))?;
            // device_del is asynchroon: wachten tot het kanaal vrij is.
            let mut removed = false;
            for _ in 0..100 {
                if self.execute("chardev-remove", Some(json!({ "id": "vdagent" }))).is_ok() {
                    removed = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if !removed {
                return Err(Error::Qmp("klembordkanaal kon niet tijdelijk losgekoppeld worden".into()));
            }
        }
        let result = self.hmp(cmd).map(|_| ());
        if has_vdagent {
            self.execute("chardev-add", Some(json!({ "id": "vdagent", "backend": { "type": "qemu-vdagent", "data": { "clipboard": true } } })))?;
            self.execute("device_add", Some(json!({
                "driver": "virtserialport", "chardev": "vdagent", "name": "com.redhat.spice.0",
                "id": "yorvm-vdport", "bus": "yorvm-vser.0"
            })))?;
        }
        result?;
        if was_running && self.status()? != "running" {
            self.resume()?;
        }
        Ok(())
    }

    pub fn status(&mut self) -> Result<String> {
        let r = self.execute("query-status", None)?;
        Ok(r["status"].as_str().unwrap_or("unknown").to_string())
    }

    pub fn powerdown(&mut self) -> Result<()> {
        self.execute("system_powerdown", None).map(|_| ())
    }

    pub fn quit(&mut self) -> Result<()> {
        // QEMU sluit de verbinding meteen; een fout daarna is verwacht.
        let _ = self.execute("quit", None);
        Ok(())
    }

    /// Zet de ISO achteraan in de opstartvolgorde. QEMU past dat pas toe bij de
    /// volgende (re)boot, dus de lopende start gaat nog wel vanaf de ISO.
    /// Zo start een installatie na de eerste reboot vanaf de geïnstalleerde schijf
    /// in plaats van opnieuw de installer.
    pub fn boot_iso_only_once(&mut self) -> Result<()> {
        self.execute(
            "qom-set",
            Some(json!({ "path": "/machine/peripheral/yorvm-cd", "property": "bootindex", "value": 2 })),
        )
        .map(|_| ())
    }

    /// Druk een toets in de VM (QEMU-qcode, b.v. "ret").
    pub fn send_key(&mut self, qcode: &str) -> Result<()> {
        self.execute("send-key", Some(json!({ "keys": [{ "type": "qcode", "data": qcode }] })))
            .map(|_| ())
    }

    pub fn set_vnc_password(&mut self, password: &str) -> Result<()> {
        self.execute("set_password", Some(json!({ "protocol": "vnc", "password": password })))
            .map(|_| ())
    }

    /// Wachtwoord van een extra VNC-server (`-vnc ...,id=<display>`).
    pub fn set_vnc_password_for(&mut self, display: &str, password: &str) -> Result<()> {
        self.execute("set_password", Some(json!({ "protocol": "vnc", "password": password, "display": display })))
            .map(|_| ())
    }

    /// Herstart de VM. Met `-action reboot=shutdown` sluit QEMU daarbij meteen
    /// af, dus een verbroken verbinding is hier verwacht en geen fout.
    pub fn reset(&mut self) -> Result<()> {
        match self.execute("system_reset", None) {
            Ok(_) | Err(Error::Io(_)) => Ok(()),
            Err(Error::Qmp(m)) if m.contains("gesloten") => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn pause(&mut self) -> Result<()> {
        self.execute("stop", None).map(|_| ())
    }

    /// Hervatten, ook uit de slaapstand van de guest (Windows of Linux die zelf
    /// in slaap viel: dan helpt `cont` niet, alleen `system_wakeup`). Wacht tot
    /// de VM echt draait en geeft anders de toestand terug als fout.
    pub fn resume(&mut self) -> Result<()> {
        let st = self.status()?;
        match st.as_str() {
            "running" => return Ok(()),
            "suspended" => {
                self.execute("system_wakeup", None)?;
            }
            _ => {
                self.execute("cont", None)?;
            }
        }
        for _ in 0..75 {
            if self.status()? == "running" {
                // Scherm van de guest wakker maken (anders blijft "Display output is not active").
                let _ = self.execute("input-send-event", Some(json!({ "events": [
                    { "type": "rel", "data": { "axis": "x", "value": 1 } },
                    { "type": "rel", "data": { "axis": "x", "value": -1 } }
                ]})));
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let now = self.status()?;
        Err(Error::Qmp(match now.as_str() {
            "io-error" => "de VM staat stil door een schijffout (schijf vol?). Maak ruimte vrij en probeer opnieuw".into(),
            "guest-panicked" => "het systeem in de VM is vastgelopen; herstart de VM".into(),
            other => format!("de VM hervat niet (toestand: {other})"),
        }))
    }
}

/// Snapshotnamen gaan als tekst naar HMP; alleen veilige tekens toelaten.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if ok { Ok(()) } else { Err(Error::Invalid("snapshotnaam: alleen letters, cijfers, - _ .".into())) }
}

/// QEMU weigert de toestand van de VM te bewaren (migratie geblokkeerd),
/// b.v. met WHPX: "State blocked due to missing dirty memory tracking support".
pub fn is_state_blocked(e: &Error) -> bool {
    let m = e.to_string().to_lowercase();
    m.contains("state blocked") || m.contains("does not support snapshots") || m.contains("dirty memory tracking") || m.contains("migration is disabled") || m.contains("blocked by")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    /// Nep-QEMU die het QMP-protocol nabootst.
    #[test]
    fn talks_qmp() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut r = BufReader::new(s);
            writeln!(w, r#"{{"QMP": {{"version": {{}}, "capabilities": []}}}}"#).unwrap();
            let mut line = String::new();
            let mut saw_savevm = false;
            loop {
                line.clear();
                // Windows meldt een gesloten verbinding soms als reset in plaats van EOF.
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let v: Value = serde_json::from_str(&line).unwrap();
                match v["execute"].as_str().unwrap() {
                    "qmp_capabilities" => writeln!(w, r#"{{"return": {{}}}}"#).unwrap(),
                    "query-status" => {
                        writeln!(w, r#"{{"event": "RESUME", "timestamp": {{}}}}"#).unwrap();
                        writeln!(w, r#"{{"return": {{"status": "running", "running": true}}}}"#).unwrap();
                    }
                    "query-chardev" => writeln!(w, r#"{{"return": []}}"#).unwrap(),
                    "human-monitor-command" => {
                        assert_eq!(v["arguments"]["command-line"], "savevm voor-update");
                        saw_savevm = true;
                        writeln!(w, r#"{{"return": ""}}"#).unwrap();
                    }
                    other => panic!("onverwacht {other}"),
                }
            }
            assert!(saw_savevm);
        });
        let mut q = Qmp::connect(port).unwrap();
        assert_eq!(q.status().unwrap(), "running");
        q.save_snapshot("voor-update").unwrap();
        drop(q);
        srv.join().unwrap();
    }

    /// Waar savevm geblokkeerd is (WHPX), wordt het een snapshot van alleen de schijf.
    #[test]
    fn live_snapshot_falls_back_to_disk_only_when_state_is_blocked() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut r = BufReader::new(s);
            writeln!(w, r#"{{"QMP": {{"version": {{}}, "capabilities": []}}}}"#).unwrap();
            let mut line = String::new();
            let mut disk_only = false;
            loop {
                line.clear();
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let v: Value = serde_json::from_str(&line).unwrap();
                match v["execute"].as_str().unwrap() {
                    "qmp_capabilities" => writeln!(w, r#"{{"return": {{}}}}"#).unwrap(),
                    "query-status" => writeln!(w, r#"{{"return": {{"status": "running", "running": true}}}}"#).unwrap(),
                    "query-chardev" => writeln!(w, r#"{{"return": []}}"#).unwrap(),
                    "human-monitor-command" => writeln!(w, r#"{{"return": "Error: State blocked due to missing dirty memory tracking support"}}"#).unwrap(),
                    "blockdev-snapshot-internal-sync" => {
                        assert_eq!(v["arguments"]["device"], "disk0");
                        assert_eq!(v["arguments"]["name"], "s1");
                        disk_only = true;
                        writeln!(w, r#"{{"return": {{}}}}"#).unwrap();
                    }
                    other => panic!("onverwacht {other}"),
                }
            }
            assert!(disk_only);
        });
        let mut q = Qmp::connect(port).unwrap();
        assert!(!q.save_snapshot_live("s1").unwrap(), "zonder werkgeheugen");
        drop(q);
        srv.join().unwrap();
        assert!(is_state_blocked(&Error::Qmp("Error: State blocked due to missing dirty memory tracking support".into())));
        assert!(is_state_blocked(&Error::Qmp("Error: Device 'pflash1' is writable but does not support snapshots".into())));
        assert!(!is_state_blocked(&Error::Qmp("Error: Device 'disk0' not found".into())));
    }

    /// Hervatten kiest cont of system_wakeup en wacht tot de VM echt draait.
    #[test]
    fn resume_wakes_a_sleeping_guest_and_waits_for_running() {
        for (start, expect_cmd) in [("paused", "cont"), ("suspended", "system_wakeup")] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let srv = thread::spawn(move || {
                let (s, _) = l.accept().unwrap();
                let mut w = s.try_clone().unwrap();
                let mut r = BufReader::new(s);
                writeln!(w, r#"{{"QMP": {{"version": {{}}, "capabilities": []}}}}"#).unwrap();
                let mut state = start.to_string();
                let mut seen = false;
                let mut line = String::new();
                loop {
                    line.clear();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let v: Value = serde_json::from_str(&line).unwrap();
                    let cmd = v["execute"].as_str().unwrap().to_string();
                    match cmd.as_str() {
                        "qmp_capabilities" | "input-send-event" => writeln!(w, r#"{{"return": {{}}}}"#).unwrap(),
                        "query-status" => writeln!(w, r#"{{"return": {{"status": "{state}", "running": false}}}}"#).unwrap(),
                        c if c == expect_cmd => {
                            seen = true;
                            state = "running".into();
                            writeln!(w, r#"{{"return": {{}}}}"#).unwrap();
                        }
                        other => panic!("onverwacht {other} bij {start}"),
                    }
                }
                assert!(seen, "{expect_cmd} niet gestuurd");
            });
            let mut q = Qmp::connect(port).unwrap();
            q.resume().unwrap();
            drop(q);
            srv.join().unwrap();
        }
    }

    #[test]
    fn rejects_unsafe_snapshot_names() {
        assert!(check_name("ok_1.2-x").is_ok());
        assert!(check_name("a; quit").is_err());
        assert!(check_name("").is_err());
    }

    /// Verwijderen bij UEFI/WHPX: delvm weigert, dan de schijfsnapshot verwijderen.
    #[test]
    fn delete_snapshot_falls_back_to_disk() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let srv = thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut r = std::io::BufReader::new(s);
            writeln!(w, r#"{{"QMP": {{"version": {{}}, "capabilities": []}}}}"#).unwrap();
            let mut line = String::new();
            let mut deleted = false;
            loop {
                line.clear();
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let v: Value = serde_json::from_str(&line).unwrap();
                match v["execute"].as_str().unwrap() {
                    "qmp_capabilities" => writeln!(w, r#"{{"return": {{}}}}"#).unwrap(),
                    "human-monitor-command" => writeln!(w, r#"{{"return": "Error: Device 'pflash1' is writable but does not support snapshots"}}"#).unwrap(),
                    "blockdev-snapshot-delete-internal-sync" => {
                        assert_eq!(v["arguments"]["device"], "disk0");
                        assert_eq!(v["arguments"]["name"], "apitest");
                        deleted = true;
                        writeln!(w, r#"{{"return": {{}}}}"#).unwrap();
                    }
                    other => panic!("onverwacht {other}"),
                }
            }
            assert!(deleted);
        });
        let mut q = Qmp::connect(port).unwrap();
        q.delete_snapshot_live("apitest").unwrap();
        drop(q);
        srv.join().unwrap();
    }
}
