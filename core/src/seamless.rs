//! Seamless mode: loose windows of the VM between your own windows.
//!
//! An agent in the guest (Windows: PowerShell with user32, Linux/X11: a
//! shell script with xprop) writes one line of JSON every 100 ms to the
//! virtio port `org.yorvm.seamless.0`:
//!
//! `{"w":[{"id":123,"x":10,"y":20,"w":800,"h":600,"t":"Kladblok"}, ...]}`
//!
//! from top to bottom (z-order). QEMU passes that port on to a TCP socket on
//! 127.0.0.1; YorVM reads it here and the app shows, per guest window, its own
//! window with only that part of the screen.
//!
//! What comes from the guest is untrusted: lines are limited (64 KiB, 64
//! windows, titles 200 characters, coordinates within ±32768).

use std::io::{BufRead, BufReader, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Name of the virtio port in the guest.
pub const PORT_NAME: &str = "org.yorvm.seamless.0";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuestWindow {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default, rename = "t")]
    pub title: String,
    /// Main window this window belongs to (dialog, menu); 0 = a main window itself.
    #[serde(default, rename = "o")]
    pub owner: u64,
    /// 1 = not a normal program window (dialog, menu, taskbar): cannot be torn off.
    #[serde(default, rename = "p")]
    pub popup: u8,
}

#[derive(Deserialize)]
struct Line {
    w: Vec<GuestWindow>,
}

const MAX_WINDOWS: usize = 256;
const MAX_LINE: usize = 256 * 1024;

/// Check and clean a line from the agent.
pub fn parse_line(line: &str) -> Option<Vec<GuestWindow>> {
    if line.len() > MAX_LINE {
        return None;
    }
    let l: Line = serde_json::from_str(line.trim()).ok()?;
    let mut out: Vec<GuestWindow> = l
        .w
        .into_iter()
        .filter(|w| w.w >= 2 && w.h >= 2 && w.w <= 16384 && w.h <= 16384 && w.x.abs() <= 32768 && w.y.abs() <= 32768)
        .map(|mut w| {
            w.title = w.title.chars().filter(|c| !c.is_control()).take(200).collect();
            w
        })
        .collect();
    out.truncate(MAX_WINDOWS);
    let mut seen = std::collections::HashSet::new();
    out.retain(|w| seen.insert(w.id));
    Some(out)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct State {
    /// Agent found and the last line is recent (less than 3 s old).
    pub active: bool,
    pub windows: Vec<GuestWindow>,
}

/// Reads the seamless socket of one VM in the background. The same channel
/// also works the other way: YorVM sends the screen layout (extend,
/// duplicate, off) to the agent, at every (re)connect and on every change.
pub struct Watcher {
    shared: Arc<Mutex<(Option<Instant>, Vec<GuestWindow>)>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    out: Arc<Mutex<(Option<std::net::TcpStream>, Option<String>)>>,
}

impl Watcher {
    pub fn start(port: u16) -> Watcher {
        let shared = Arc::new(Mutex::new((None, Vec::new())));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let out: Arc<Mutex<(Option<std::net::TcpStream>, Option<String>)>> = Arc::new(Mutex::new((None, None)));
        let (sh, st, o) = (shared.clone(), stop.clone(), out.clone());
        let _ = std::thread::Builder::new().name(format!("yorvm-seamless-{port}")).spawn(move || {
            use std::sync::atomic::Ordering;
            while !st.load(Ordering::Relaxed) {
                let Ok(sock) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
                {
                    let mut g = o.lock().unwrap();
                    if let Ok(mut w) = sock.try_clone() {
                        if let Some(msg) = &g.1 {
                            let _ = std::io::Write::write_all(&mut w, format!("{msg}\n").as_bytes());
                        }
                        g.0 = Some(w);
                    }
                }
                let mut r = BufReader::new(sock);
                let mut line = String::new();
                while !st.load(Ordering::Relaxed) {
                    line.clear();
                    match (&mut r).take(MAX_LINE as u64 + 1).read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if let Some(ws) = parse_line(&line) {
                                *sh.lock().unwrap() = (Some(Instant::now()), ws);
                            }
                        }
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                        Err(_) => break,
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Watcher { shared, stop, out }
    }

    /// Send a line to the agent (and remember it for the next connection).
    pub fn send(&self, msg: &str) {
        let mut g = self.out.lock().unwrap();
        g.1 = Some(msg.to_string());
        if let Some(w) = g.0.as_mut() && std::io::Write::write_all(w, format!("{msg}\n").as_bytes()).is_err() {
            g.0 = None;
        }
    }

    pub fn state(&self) -> State {
        let g = self.shared.lock().unwrap();
        let active = g.0.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        State { active, windows: if active { g.1.clone() } else { Vec::new() } }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn keeps_owner_and_popup() {
        let ws = parse_line(r#"{"w":[{"id":5,"x":0,"y":0,"w":400,"h":300,"t":"Openen","o":4,"p":1},{"id":4,"x":0,"y":0,"w":800,"h":600,"t":"Kladblok"}]}"#).unwrap();
        assert_eq!((ws[0].owner, ws[0].popup), (4, 1));
        assert_eq!((ws[1].owner, ws[1].popup), (0, 0));
    }

    #[test]
    fn parses_and_cleans() {
        let ws = parse_line(r#"{"w":[{"id":1,"x":10,"y":20,"w":800,"h":600,"t":"Kladblok\u0007"},{"id":1,"x":0,"y":0,"w":5,"h":5},{"id":2,"x":0,"y":0,"w":1,"h":600},{"id":3,"x":99999,"y":0,"w":50,"h":50}]}"#).unwrap();
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].title, "Kladblok");
        assert!(parse_line("kapot").is_none());
        let many: Vec<String> = (0..300).map(|i| format!(r#"{{"id":{i},"x":0,"y":0,"w":10,"h":10}}"#)).collect();
        assert_eq!(parse_line(&format!(r#"{{"w":[{}]}}"#, many.join(","))).unwrap().len(), MAX_WINDOWS);
    }

    #[test]
    fn watcher_sends_layout_on_connect_and_change() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let w = Watcher::start(port);
        w.send(r#"{"layout":["extend"]}"#);
        let (s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), r#"{"layout":["extend"]}"#);
        std::thread::sleep(Duration::from_millis(200));
        w.send(r#"{"layout":["mirror"]}"#);
        line.clear();
        r.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), r#"{"layout":["mirror"]}"#);
    }

    #[test]
    fn watcher_reads_socket() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            for _ in 0..30 {
                let _ = s.write_all(b"{\"w\":[{\"id\":7,\"x\":1,\"y\":2,\"w\":300,\"h\":200,\"t\":\"a\"}]}\n");
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let w = Watcher::start(port);
        let t = Instant::now();
        while !w.state().active && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let st = w.state();
        assert!(st.active);
        assert_eq!(st.windows[0].id, 7);
    }
}
