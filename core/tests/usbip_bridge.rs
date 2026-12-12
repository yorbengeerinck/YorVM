//! USB/IP bridge (Windows ARM64 path) end-to-end: a simulated USB keyboard
//! behind a USB/IP server (like usbipd-win), the bridge of YorVM, and a real
//! QEMU with xHCI in which the firmware (SeaBIOS) enumerates the device,
//! configures it and keeps reading the keyboard.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use yorvm_core::usbip::{self, Bridge, BridgeOptions, UsbipDevice};

const DEVICE: [u8; 18] = [18, 1, 0x00, 0x02, 0, 0, 0, 64, 0xc0, 0x16, 0xdb, 0x27, 0x00, 0x01, 1, 2, 0, 1];
const CONFIG: [u8; 34] = [
    9, 2, 34, 0, 1, 1, 0, 0xa0, 50, //
    9, 4, 0, 0, 1, 3, 1, 1, 0, //
    9, 0x21, 0x11, 0x01, 0, 1, 0x22, 63, 0, //
    7, 5, 0x81, 3, 8, 0, 10,
];
const REPORT: [u8; 63] = [
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
    0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05,
    0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19,
    0x00, 0x29, 0x65, 0x81, 0x00, 0xc0,
];

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn string_desc(s: &str) -> Vec<u8> {
    let mut v = vec![0, 3];
    for c in s.encode_utf16() {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v[0] = v.len() as u8;
    v
}

#[derive(Default)]
struct Log {
    events: Vec<String>,
    interrupts: usize,
    unlinks: usize,
    closed: bool,
}

fn ret_submit(seq: u32, status: i32, data: &[u8], out_len: u32) -> Vec<u8> {
    let mut v = Vec::new();
    for x in [3u32, seq, 0, 0, 0] {
        v.extend_from_slice(&x.to_be_bytes());
    }
    v.extend_from_slice(&status.to_be_bytes());
    let actual = if data.is_empty() { out_len } else { data.len() as u32 };
    v.extend_from_slice(&actual.to_be_bytes());
    v.extend_from_slice(&[0u8; 20]);
    v.extend_from_slice(data);
    v
}

/// Kleine USB/IP-server met één toetsenbord op busid 1-1.
fn fake_server(log: Arc<Mutex<Log>>) -> u16 {
    fake_server_kind(log, false)
}

fn fake_server_kind(log: Arc<Mutex<Log>>, stick: bool) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let dev = UsbipDevice {
        busid: "1-1".into(), busnum: 1, devnum: 2, speed: if stick { 3 } else { 2 }, vendor_id: 0x16c0,
        product_id: if stick { 0x05dc } else { 0x27db }, bcd_device: 0x0100,
        class: 0, subclass: 0, protocol: 0, config_value: 0, num_configs: 1, num_interfaces: 1,
    };
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut h = [0u8; 8];
            if s.read_exact(&mut h).is_err() {
                continue;
            }
            let code = u16::from_be_bytes([h[2], h[3]]);
            if code == 0x8005 {
                let mut r = vec![0x01, 0x11, 0x00, 0x05, 0, 0, 0, 0, 0, 0, 0, 1];
                r.extend_from_slice(&dev.serialize());
                r.extend_from_slice(&[3, 1, 1, 0]);
                let _ = s.write_all(&r);
                continue;
            }
            let mut busid = [0u8; 32];
            s.read_exact(&mut busid).unwrap();
            let mut r = vec![0x01, 0x11, 0x00, 0x03, 0, 0, 0, 0];
            r.extend_from_slice(&dev.serialize());
            s.write_all(&r).unwrap();
            if stick {
                serve_stick(s, log.clone());
            } else {
                serve_urbs(s, log.clone());
            }
        }
    });
    port
}

fn serve_urbs(s: TcpStream, log: Arc<Mutex<Log>>) {
    let w = Arc::new(Mutex::new(s.try_clone().unwrap()));
    let open: Arc<Mutex<HashSet<u32>>> = Default::default();
    let mut s = s;
    loop {
        let mut h = [0u8; 48];
        if s.read_exact(&mut h).is_err() {
            log.lock().unwrap().closed = true;
            return;
        }
        let (cmd, seq, dir, ep) = (be32(&h[0..]), be32(&h[4..]), be32(&h[12..]), be32(&h[16..]));
        if cmd == 2 {
            let victim = be32(&h[20..]);
            let was = open.lock().unwrap().remove(&victim);
            log.lock().unwrap().unlinks += 1;
            let mut v = Vec::new();
            for x in [4u32, seq, 0, 0, 0] {
                v.extend_from_slice(&x.to_be_bytes());
            }
            v.extend_from_slice(&(if was { -104i32 } else { 0 }).to_be_bytes());
            v.resize(48, 0);
            w.lock().unwrap().write_all(&v).unwrap();
            continue;
        }
        let len = be32(&h[24..]);
        let setup = &h[40..48];
        let mut out = vec![0u8; if dir == 0 { len as usize } else { 0 }];
        s.read_exact(&mut out).unwrap();
        if ep == 1 && dir == 1 {
            // Keyboard: an (empty) report every 20 ms.
            open.lock().unwrap().insert(seq);
            let (w, open, log) = (w.clone(), open.clone(), log.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                if open.lock().unwrap().remove(&seq) {
                    log.lock().unwrap().interrupts += 1;
                    let _ = w.lock().unwrap().write_all(&ret_submit(seq, 0, &[0u8; 8], 0));
                }
            });
            continue;
        }
        let (rt, req) = (setup[0], setup[1]);
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        let wlen = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let reply: Result<Vec<u8>, i32> = match (rt, req) {
            (0x80, 6) => match value >> 8 {
                1 => Ok(DEVICE.to_vec()),
                2 => Ok(CONFIG.to_vec()),
                3 => Ok(match value & 0xff {
                    0 => vec![4, 3, 9, 4],
                    1 => string_desc("YorVM"),
                    _ => string_desc("YorVM Testtoetsenbord"),
                }),
                _ => Err(-32),
            },
            (0x81, 6) if value >> 8 == 0x22 => Ok(REPORT.to_vec()),
            (0x00, 9) => {
                log.lock().unwrap().events.push(format!("SET_CONFIGURATION {}", value & 0xff));
                Ok(vec![])
            }
            (0x21, 0x0a) => {
                log.lock().unwrap().events.push("SET_IDLE".into());
                Ok(vec![])
            }
            (0x21, 0x0b) => {
                log.lock().unwrap().events.push(format!("SET_PROTOCOL {value}"));
                Ok(vec![])
            }
            (0x21, 0x09) => Ok(vec![]), // SET_REPORT (leds)
            _ => Err(-32),
        };
        if rt == 0x80 && req == 6 {
            log.lock().unwrap().events.push(format!("GET_DESCRIPTOR {:#06x}", value));
        }
        let msg = match reply {
            Ok(mut d) => {
                d.truncate(wlen);
                ret_submit(seq, 0, &d, out.len() as u32)
            }
            Err(e) => ret_submit(seq, e, &[], 0),
        };
        w.lock().unwrap().write_all(&msg).unwrap();
    }
}

#[test]
fn devlist_and_import_against_server() {
    let log = Arc::new(Mutex::new(Log::default()));
    let port = fake_server(log);
    let list = usbip::list_devices(&format!("127.0.0.1:{port}")).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].busid.as_str(), list[0].vendor_id, list[0].product_id), ("1-1", 0x16c0, 0x27db));
}

#[test]
fn qemu_enumerates_keyboard_through_usbip_bridge() {
    let Ok(qemu) = which("qemu-system-x86_64") else {
        eprintln!("QEMU not found, test skipped");
        return;
    };
    let log = Arc::new(Mutex::new(Log::default()));
    let server = fake_server(log.clone());
    let redir_port = yorvm_core::qemu::free_port().unwrap();
    let qmp_port = yorvm_core::qemu::free_port().unwrap();
    let mut child = std::process::Command::new(qemu)
        .args(["-machine", "q35", "-accel", "tcg", "-m", "128", "-display", "none", "-nodefaults", "-boot", "menu=on,splash-time=30000"])
        .args(["-device", "qemu-xhci,id=xhci"])
        .arg("-chardev")
        .arg(format!("socket,id=kb,host=127.0.0.1,port={redir_port},server=on,wait=on"))
        .args(["-device", "usb-redir,chardev=kb,id=kbd,bus=xhci.0"])
        .arg("-qmp")
        .arg(format!("tcp:127.0.0.1:{qmp_port},server=on,wait=off"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let mut bridge = Bridge::start(
        &format!("127.0.0.1:{server}"),
        "1-1",
        &format!("127.0.0.1:{redir_port}"),
        BridgeOptions::default(),
    )
    .expect("brug start");

    // Wait until the firmware configured and read the device.
    let t0 = Instant::now();
    loop {
        let (cfg, ints) = {
            let l = log.lock().unwrap();
            (l.events.iter().any(|e| e == "SET_CONFIGURATION 1"), l.interrupts)
        };
        if cfg && ints >= 10 && bridge.stats().interrupts_in.load(std::sync::atomic::Ordering::Relaxed) >= 10 {
            break;
        }
        if t0.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let mut err = String::new();
            let _ = child.stderr.take().unwrap().read_to_string(&mut err);
            panic!("firmware did not see the keyboard: {:?} / qemu: {err}", log.lock().unwrap().events);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let events = log.lock().unwrap().events.clone();
    eprintln!("verkeer: {events:?}, interrupts={}", log.lock().unwrap().interrupts);
    assert!(events.iter().any(|e| e == "GET_DESCRIPTOR 0x0100"), "{events:?}");
    assert!(events.iter().any(|e| e.starts_with("SET_PROTOCOL")), "boot-protocol gezet: {events:?}");

    // QEMU knows the device at the right speed.
    let mut q = yorvm_core::qmp::Qmp::connect(qmp_port).unwrap();
    let usb = q.hmp("info usb").unwrap();
    assert!(usb.contains("12 Mb/s"), "full speed: {usb}");
    drop(q);

    // Detach: the server sees the connection close (device back to the host).
    bridge.stop();
    let t1 = Instant::now();
    while !log.lock().unwrap().closed && t1.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(log.lock().unwrap().closed, "apparaat teruggegeven");
    let _ = child.kill();
    let _ = child.wait();
}

fn which(bin: &str) -> Result<std::path::PathBuf, ()> {
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(bin)).find(|p| p.exists()))
        .ok_or(())
}

// ---------------------------------------------------------------------------
// USB stick (mass storage, bulk-only + SCSI) with a bootable sector
// ---------------------------------------------------------------------------

const STICK_DEVICE: [u8; 18] = [18, 1, 0x00, 0x02, 0, 0, 0, 64, 0xc0, 0x16, 0xdc, 0x05, 0x00, 0x01, 1, 2, 0, 1];
const STICK_CONFIG: [u8; 32] = [
    9, 2, 32, 0, 1, 1, 0, 0x80, 50, //
    9, 4, 0, 0, 2, 8, 6, 0x50, 0, //
    7, 5, 0x81, 2, 0x00, 0x02, 0, //
    7, 5, 0x02, 2, 0x00, 0x02, 0,
];
const SECTORS: u32 = 2048;

/// Boot sector: writes YORVM-USB-OK to COM1 and stops.
fn boot_sector() -> Vec<u8> {
    let mut b = vec![
        0x31, 0xc0, 0x8e, 0xd8, 0xfc, 0xbe, 0x17, 0x7c, 0xac, 0x84, 0xc0, 0x74, 0x06, 0xba, 0xf8, 0x03, 0xee, 0xeb,
        0xf5, 0xfa, 0xf4, 0xeb, 0xfc,
    ];
    b.extend_from_slice(b"YORVM-USB-OK\r\n\0");
    b.resize(512, 0);
    b[510] = 0x55;
    b[511] = 0xaa;
    b
}

fn serve_stick(s: TcpStream, log: Arc<Mutex<Log>>) {
    use std::collections::VecDeque;
    let mut w = s.try_clone().unwrap();
    let mut s = s;
    let mut queue: VecDeque<Vec<u8>> = VecDeque::new();
    let mut waiting: VecDeque<(u32, u32)> = VecDeque::new();
    let disk0 = boot_sector();
    loop {
        let mut h = [0u8; 48];
        if s.read_exact(&mut h).is_err() {
            log.lock().unwrap().closed = true;
            return;
        }
        let (cmd, seq, dir, ep) = (be32(&h[0..]), be32(&h[4..]), be32(&h[12..]), be32(&h[16..]));
        if cmd == 2 {
            let victim = be32(&h[20..]);
            let was = waiting.iter().position(|(q, _)| *q == victim).map(|i| waiting.remove(i)).is_some();
            let mut v = Vec::new();
            for x in [4u32, seq, 0, 0, 0] {
                v.extend_from_slice(&x.to_be_bytes());
            }
            v.extend_from_slice(&(if was { -104i32 } else { 0 }).to_be_bytes());
            v.resize(48, 0);
            w.write_all(&v).unwrap();
            continue;
        }
        let len = be32(&h[24..]);
        let setup = [h[40], h[41], h[42], h[43], h[44], h[45], h[46], h[47]];
        let mut out = vec![0u8; if dir == 0 { len as usize } else { 0 }];
        s.read_exact(&mut out).unwrap();
        match (ep, dir) {
            (0, _) => {
                let (rt, req) = (setup[0], setup[1]);
                let value = u16::from_le_bytes([setup[2], setup[3]]);
                let wlen = u16::from_le_bytes([setup[6], setup[7]]) as usize;
                let r: Result<Vec<u8>, i32> = match (rt, req) {
                    (0x80, 6) => match value >> 8 {
                        1 => Ok(STICK_DEVICE.to_vec()),
                        2 => Ok(STICK_CONFIG.to_vec()),
                        3 => Ok(if value & 0xff == 0 { vec![4, 3, 9, 4] } else { string_desc("YorVM Teststick") }),
                        _ => Err(-32),
                    },
                    (0x00, 9) => {
                        log.lock().unwrap().events.push(format!("SET_CONFIGURATION {}", value & 0xff));
                        Ok(vec![])
                    }
                    (0xa1, 0xfe) => Ok(vec![0]),
                    (0x21, 0xff) => Ok(vec![]),
                    (0x02, 1) => Ok(vec![]), // CLEAR_FEATURE(halt)
                    _ => Err(-32),
                };
                let msg = match r {
                    Ok(mut d) => {
                        d.truncate(wlen);
                        ret_submit(seq, 0, &d, out.len() as u32)
                    }
                    Err(e) => ret_submit(seq, e, &[], 0),
                };
                w.write_all(&msg).unwrap();
            }
            (2, 0) => {
                // CBW
                w.write_all(&ret_submit(seq, 0, &[], out.len() as u32)).unwrap();
                if out.len() < 31 || &out[0..4] != b"USBC" {
                    continue;
                }
                let tag = [out[4], out[5], out[6], out[7]];
                let xfer = u32::from_le_bytes([out[8], out[9], out[10], out[11]]);
                let cb = &out[15..31];
                let mut ok = true;
                let data: Vec<u8> = match cb[0] {
                    0x00 => vec![],
                    0x03 => {
                        let mut d = vec![0u8; 18];
                        d[0] = 0x70;
                        d[7] = 10;
                        d
                    }
                    0x12 => {
                        let mut d = vec![0u8; 36];
                        d[1] = 0x80; // verwisselbaar
                        d[2] = 4;
                        d[3] = 2;
                        d[4] = 31;
                        d[8..16].copy_from_slice(b"YorVM   ");
                        d[16..32].copy_from_slice(b"Teststick       ");
                        d[32..36].copy_from_slice(b"1.0 ");
                        d
                    }
                    0x25 => {
                        let mut d = (SECTORS - 1).to_be_bytes().to_vec();
                        d.extend_from_slice(&512u32.to_be_bytes());
                        d
                    }
                    0x1a => vec![3, 0, 0, 0],
                    0x28 => {
                        let lba = u32::from_be_bytes([cb[2], cb[3], cb[4], cb[5]]);
                        let n = u16::from_be_bytes([cb[7], cb[8]]) as u32;
                        log.lock().unwrap().events.push(format!("READ {lba}+{n}"));
                        let mut d = Vec::new();
                        for k in 0..n {
                            if lba + k == 0 { d.extend_from_slice(&disk0) } else { d.extend_from_slice(&[0u8; 512]) }
                        }
                        d
                    }
                    _ => {
                        ok = false;
                        vec![]
                    }
                };
                let mut data = data;
                data.truncate(xfer as usize);
                let residue = xfer - data.len() as u32;
                if !data.is_empty() {
                    queue.push_back(data);
                }
                let mut csw = b"USBS".to_vec();
                csw.extend_from_slice(&tag);
                csw.extend_from_slice(&residue.to_le_bytes());
                csw.push(if ok { 0 } else { 1 });
                queue.push_back(csw);
                while let (Some(_), Some(_)) = (queue.front(), waiting.front()) {
                    let (q, l) = waiting.pop_front().unwrap();
                    let mut d = queue.pop_front().unwrap();
                    d.truncate(l as usize);
                    w.write_all(&ret_submit(q, 0, &d, 0)).unwrap();
                }
            }
            (1, 1) => {
                if let Some(mut d) = queue.pop_front() {
                    d.truncate(len as usize);
                    w.write_all(&ret_submit(seq, 0, &d, 0)).unwrap();
                } else {
                    waiting.push_back((seq, len));
                }
            }
            _ => w.write_all(&ret_submit(seq, -32, &[], 0)).unwrap(),
        }
    }
}

#[test]
fn qemu_boots_from_usb_stick_through_usbip_bridge() {
    let Ok(qemu) = which("qemu-system-x86_64") else {
        eprintln!("QEMU not found, test skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let serial = dir.path().join("serial.txt");
    let log = Arc::new(Mutex::new(Log::default()));
    let server = fake_server_kind(log.clone(), true);
    let redir_port = yorvm_core::qemu::free_port().unwrap();
    let mut child = std::process::Command::new(qemu)
        .args(["-machine", "q35", "-accel", "tcg", "-m", "128", "-display", "none", "-nodefaults"])
        .args(["-device", "qemu-xhci,id=xhci"])
        .arg("-chardev")
        .arg(format!("socket,id=st,host=127.0.0.1,port={redir_port},server=on,wait=on"))
        .args(["-device", "usb-redir,chardev=st,id=stick,bus=xhci.0,bootindex=0"])
        // The redirected stick can attach after the firmware has scanned USB: reboot and look again.
        .args(["-boot", "reboot-timeout=2000"])
        .arg("-serial")
        .arg(format!("file:{}", serial.display()))
        .spawn()
        .unwrap();
    let mut bridge = Bridge::start(&format!("127.0.0.1:{server}"), "1-1", &format!("127.0.0.1:{redir_port}"), BridgeOptions::default())
        .expect("bridge starts");
    let t0 = Instant::now();
    let mut out = String::new();
    while t0.elapsed() < Duration::from_secs(60) {
        out = std::fs::read_to_string(&serial).unwrap_or_default();
        if out.contains("YORVM-USB-OK") {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let events = log.lock().unwrap().events.clone();
    eprintln!("stick traffic: {events:?}, bulk={}", bridge.stats().bulks.load(std::sync::atomic::Ordering::Relaxed));
    bridge.stop();
    let _ = child.kill();
    let _ = child.wait();
    assert!(out.contains("YORVM-USB-OK"), "firmware booted from the stick via the bridge: {events:?} / {out}");
    assert!(events.iter().any(|e| e == "READ 0+1"), "{events:?}");
}
