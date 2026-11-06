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
}

impl Qmp {
    pub fn connect(port: u16) -> Result<Self> {
        let stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let writer = stream.try_clone()?;
        let mut qmp = Qmp { reader: BufReader::new(stream), writer };
        // Begroeting lezen, dan capabilities onderhandelen.
        let greeting = qmp.read_message()?;
        if greeting.get("QMP").is_none() {
            return Err(Error::Qmp("geen QMP-begroeting ontvangen".into()));
        }
        qmp.execute("qmp_capabilities", None)?;
        Ok(qmp)
    }

    fn read_message(&mut self) -> Result<Value> {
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

    /// Voer een QMP-commando uit en geef `return` terug. Events worden overgeslagen.
    pub fn execute(&mut self, cmd: &str, args: Option<Value>) -> Result<Value> {
        let mut msg = json!({ "execute": cmd });
        if let Some(a) = args {
            msg["arguments"] = a;
        }
        let mut line = serde_json::to_string(&msg)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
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
        self.hmp(&format!("savevm {name}")).map(|_| ())
    }

    pub fn load_snapshot(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        self.hmp(&format!("loadvm {name}")).map(|_| ())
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

    pub fn set_vnc_password(&mut self, password: &str) -> Result<()> {
        self.execute("set_password", Some(json!({ "protocol": "vnc", "password": password })))
            .map(|_| ())
    }

    pub fn pause(&mut self) -> Result<()> {
        self.execute("stop", None).map(|_| ())
    }

    pub fn resume(&mut self) -> Result<()> {
        self.execute("cont", None).map(|_| ())
    }
}

/// Snapshotnamen gaan als tekst naar HMP; alleen veilige tekens toelaten.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if ok { Ok(()) } else { Err(Error::Invalid("snapshotnaam: alleen letters, cijfers, - _ .".into())) }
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
            for _ in 0..3 {
                line.clear();
                r.read_line(&mut line).unwrap();
                let v: Value = serde_json::from_str(&line).unwrap();
                match v["execute"].as_str().unwrap() {
                    "qmp_capabilities" => writeln!(w, r#"{{"return": {{}}}}"#).unwrap(),
                    "query-status" => {
                        writeln!(w, r#"{{"event": "RESUME", "timestamp": {{}}}}"#).unwrap();
                        writeln!(w, r#"{{"return": {{"status": "running", "running": true}}}}"#).unwrap();
                    }
                    "human-monitor-command" => {
                        assert_eq!(v["arguments"]["command-line"], "savevm voor-update");
                        writeln!(w, r#"{{"return": ""}}"#).unwrap();
                    }
                    other => panic!("onverwacht {other}"),
                }
            }
        });
        let mut q = Qmp::connect(port).unwrap();
        assert_eq!(q.status().unwrap(), "running");
        q.save_snapshot("voor-update").unwrap();
        srv.join().unwrap();
    }

    #[test]
    fn rejects_unsafe_snapshot_names() {
        assert!(check_name("ok_1.2-x").is_ok());
        assert!(check_name("a; quit").is_err());
        assert!(check_name("").is_err());
    }
}
