//! USB-doorgifte via USB/IP (Windows ARM64, en terugval op Windows x64).
//!
//! UsbDk bestaat alleen voor x64. Op Windows ARM64 gebruikt YorVM daarom
//! **usbipd-win** (Frans van Dorsselaer, GPL-3.0, ondertekende drivers, ook
//! voor ARM64): die dienst leent een apparaat uit via het USB/IP-protocol op
//! `127.0.0.1:3240` en geeft het terug aan Windows zodra de verbinding sluit.
//!
//! QEMU spreekt geen USB/IP, wel usbredir (`usb-redir`). Deze module is de
//! vertaler daartussen: hij gedraagt zich tegenover QEMU als usbredir-host
//! (zoals `usbredirect`) en tegenover usbipd-win als USB/IP-client (zoals
//! `vhci-hcd` van Linux).
//!
//! Protocollen:
//! - USB/IP v1.1.1: <https://docs.kernel.org/usb/usbip_protocol.html>
//!   (alles big-endian).
//! - usbredir 0.7 (`usbredirproto.h`, little-endian, gepakte structs).

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::{Error, Result};

/// Standaardpoort van usbipd-win.
pub const USBIPD_PORT: u16 = 3240;
const USBIP_VERSION: u16 = 0x0111;

// ---------------------------------------------------------------------------
// USB/IP
// ---------------------------------------------------------------------------

const OP_REQ_DEVLIST: u16 = 0x8005;
const OP_REP_DEVLIST: u16 = 0x0005;
const OP_REQ_IMPORT: u16 = 0x8003;
const OP_REP_IMPORT: u16 = 0x0003;
const CMD_SUBMIT: u32 = 1;
const CMD_UNLINK: u32 = 2;
const RET_SUBMIT: u32 = 3;
const RET_UNLINK: u32 = 4;
const DIR_OUT: u32 = 0;
const DIR_IN: u32 = 1;
const URB_ISO_ASAP: u32 = 0x0002;
const URB_DIR_IN: u32 = 0x0200;

/// Een geëxporteerd apparaat zoals de USB/IP-server het beschrijft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbipDevice {
    pub busid: String,
    pub busnum: u32,
    pub devnum: u32,
    /// Linux-snelheid: 1 low, 2 full, 3 high, 5 super, 6 super+.
    pub speed: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub bcd_device: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub config_value: u8,
    pub num_configs: u8,
    pub num_interfaces: u8,
}

impl UsbipDevice {
    /// Uit de 312 bytes van `usbip_usb_device`.
    fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 312 {
            return Err(Error::Invalid("USB/IP: apparaatbeschrijving te kort".into()));
        }
        let s = |r: std::ops::Range<usize>| {
            let raw = &b[r];
            let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).into_owned()
        };
        Ok(Self {
            busid: s(256..288),
            busnum: be32(&b[288..]),
            devnum: be32(&b[292..]),
            speed: be32(&b[296..]),
            vendor_id: be16(&b[300..]),
            product_id: be16(&b[302..]),
            bcd_device: be16(&b[304..]),
            class: b[306],
            subclass: b[307],
            protocol: b[308],
            config_value: b[309],
            num_configs: b[310],
            num_interfaces: b[311],
        })
    }

    fn devid(&self) -> u32 {
        (self.busnum << 16) | (self.devnum & 0xffff)
    }

    /// In het formaat van [`UsbipDevice::serialize`] voor testservers.
    pub fn serialize(&self) -> Vec<u8> {
        let mut b = vec![0u8; 312];
        let path = format!("/yorvm/{}", self.busid);
        b[..path.len().min(255)].copy_from_slice(&path.as_bytes()[..path.len().min(255)]);
        let id = self.busid.as_bytes();
        b[256..256 + id.len().min(31)].copy_from_slice(&id[..id.len().min(31)]);
        b[288..292].copy_from_slice(&self.busnum.to_be_bytes());
        b[292..296].copy_from_slice(&self.devnum.to_be_bytes());
        b[296..300].copy_from_slice(&self.speed.to_be_bytes());
        b[300..302].copy_from_slice(&self.vendor_id.to_be_bytes());
        b[302..304].copy_from_slice(&self.product_id.to_be_bytes());
        b[304..306].copy_from_slice(&self.bcd_device.to_be_bytes());
        b[306] = self.class;
        b[307] = self.subclass;
        b[308] = self.protocol;
        b[309] = self.config_value;
        b[310] = self.num_configs;
        b[311] = self.num_interfaces;
        b
    }
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn connect(addr: &str) -> Result<TcpStream> {
    let sa = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| Error::Invalid(format!("ongeldig adres {addr}")))?;
    let s = TcpStream::connect_timeout(&sa, Duration::from_secs(3)).map_err(|e| {
        Error::Invalid(format!("geen verbinding met de USB-dienst op {addr} ({e}). Is usbipd-win geïnstalleerd?"))
    })?;
    s.set_nodelay(true)?;
    Ok(s)
}

fn op_header(code: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(8);
    v.extend_from_slice(&USBIP_VERSION.to_be_bytes());
    v.extend_from_slice(&code.to_be_bytes());
    v.extend_from_slice(&0u32.to_be_bytes());
    v
}

/// Lijst van apparaten die de server wil uitlenen.
pub fn list_devices(addr: &str) -> Result<Vec<UsbipDevice>> {
    let mut s = connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.write_all(&op_header(OP_REQ_DEVLIST))?;
    let mut h = [0u8; 12];
    s.read_exact(&mut h)?;
    if be16(&h[2..]) != OP_REP_DEVLIST || be32(&h[4..]) != 0 {
        return Err(Error::Invalid("USB/IP: onverwacht antwoord op de apparatenlijst".into()));
    }
    let n = be32(&h[8..]);
    let mut out = Vec::new();
    for _ in 0..n.min(256) {
        let mut d = vec![0u8; 312];
        s.read_exact(&mut d)?;
        let dev = UsbipDevice::parse(&d)?;
        // Interfaces (4 bytes elk) overslaan.
        let mut skip = vec![0u8; dev.num_interfaces as usize * 4];
        s.read_exact(&mut skip)?;
        out.push(dev);
    }
    Ok(out)
}

/// Apparaat lenen. Daarna is de verbinding van het apparaat.
pub fn import(addr: &str, busid: &str) -> Result<(TcpStream, UsbipDevice)> {
    let mut s = connect(addr)?;
    s.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut req = op_header(OP_REQ_IMPORT);
    let mut id = [0u8; 32];
    let b = busid.as_bytes();
    id[..b.len().min(31)].copy_from_slice(&b[..b.len().min(31)]);
    req.extend_from_slice(&id);
    s.write_all(&req)?;
    let mut h = [0u8; 8];
    s.read_exact(&mut h)?;
    if be16(&h[2..]) != OP_REP_IMPORT {
        return Err(Error::Invalid("USB/IP: onverwacht antwoord bij het lenen".into()));
    }
    if be32(&h[4..]) != 0 {
        return Err(Error::Invalid(format!(
            "het apparaat {busid} kon niet uitgeleend worden (in gebruik, of niet gedeeld)"
        )));
    }
    let mut d = vec![0u8; 312];
    s.read_exact(&mut d)?;
    s.set_read_timeout(None)?;
    Ok((s, UsbipDevice::parse(&d)?))
}

/// Antwoord op een CMD_SUBMIT.
#[derive(Debug, Clone, Default)]
pub struct RetSubmit {
    pub status: i32,
    pub actual: u32,
    pub data: Vec<u8>,
    /// Per iso-pakket: (lengte, werkelijke lengte, status).
    pub iso: Vec<(u32, u32, i32)>,
}

/// Een CMD_SUBMIT samenstellen (48 bytes kop + uitgaande data + iso-tabel).
#[allow(clippy::too_many_arguments)]
fn cmd_submit(
    seq: u32,
    devid: u32,
    dir_in: bool,
    ep: u8,
    len: u32,
    interval: u32,
    setup: [u8; 8],
    out: &[u8],
    iso: &[u32],
) -> Vec<u8> {
    let mut v = Vec::with_capacity(48 + out.len() + iso.len() * 16);
    for x in [CMD_SUBMIT, seq, devid, if dir_in { DIR_IN } else { DIR_OUT }, (ep & 0x0f) as u32] {
        v.extend_from_slice(&x.to_be_bytes());
    }
    let mut flags = if dir_in { URB_DIR_IN } else { 0 };
    if !iso.is_empty() {
        flags |= URB_ISO_ASAP;
    }
    v.extend_from_slice(&flags.to_be_bytes());
    v.extend_from_slice(&len.to_be_bytes());
    v.extend_from_slice(&0u32.to_be_bytes()); // start_frame
    v.extend_from_slice(&(iso.len() as u32).to_be_bytes());
    v.extend_from_slice(&interval.to_be_bytes());
    v.extend_from_slice(&setup);
    if !dir_in {
        v.extend_from_slice(out);
    }
    let mut off = 0u32;
    for &l in iso {
        for x in [off, l, 0, 0] {
            v.extend_from_slice(&x.to_be_bytes());
        }
        off += l;
    }
    v
}

fn cmd_unlink(seq: u32, devid: u32, victim: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(48);
    for x in [CMD_UNLINK, seq, devid, DIR_OUT, 0, victim] {
        v.extend_from_slice(&x.to_be_bytes());
    }
    v.resize(48, 0);
    v
}

/// Gelezen bericht van de server.
enum UsbipMsg {
    Submit(u32, RetSubmit),
    Unlink(u32, i32),
}

/// Lees één RET_SUBMIT/RET_UNLINK. `lookup(seq)` geeft (in?, iso-pakketten)
/// van het verzoek zodat we weten hoeveel data er volgt.
fn read_ret(s: &mut impl Read, lookup: impl Fn(u32) -> bool) -> std::io::Result<UsbipMsg> {
    let mut h = [0u8; 48];
    s.read_exact(&mut h)?;
    let cmd = be32(&h[0..]);
    let seq = be32(&h[4..]);
    match cmd {
        RET_SUBMIT => {
            let status = be32(&h[20..]) as i32;
            let actual = be32(&h[24..]);
            let npk = be32(&h[32..]) as i32;
            let dir_in = lookup(seq);
            let mut r = RetSubmit { status, actual, ..Default::default() };
            if dir_in && actual > 0 {
                if actual > 64 * 1024 * 1024 {
                    return Err(std::io::Error::other("USB/IP: te grote overdracht"));
                }
                r.data = vec![0u8; actual as usize];
                s.read_exact(&mut r.data)?;
            }
            // Niet-iso: 0 of 0xffffffff (-1).
            let n = if npk > 0 { npk as usize } else { 0 };
            if n > 4096 {
                return Err(std::io::Error::other("USB/IP: te veel iso-pakketten"));
            }
            for _ in 0..n {
                let mut d = [0u8; 16];
                s.read_exact(&mut d)?;
                r.iso.push((be32(&d[4..]), be32(&d[8..]), be32(&d[12..]) as i32));
            }
            Ok(UsbipMsg::Submit(seq, r))
        }
        RET_UNLINK => Ok(UsbipMsg::Unlink(seq, be32(&h[20..]) as i32)),
        other => Err(std::io::Error::other(format!("USB/IP: onbekend bericht {other}"))),
    }
}

// ---------------------------------------------------------------------------
// usbredir
// ---------------------------------------------------------------------------

mod redir {
    pub const HELLO: u32 = 0;
    pub const DEVICE_CONNECT: u32 = 1;
    pub const DEVICE_DISCONNECT: u32 = 2;
    pub const RESET: u32 = 3;
    pub const INTERFACE_INFO: u32 = 4;
    pub const EP_INFO: u32 = 5;
    pub const SET_CONFIGURATION: u32 = 6;
    pub const GET_CONFIGURATION: u32 = 7;
    pub const CONFIGURATION_STATUS: u32 = 8;
    pub const SET_ALT_SETTING: u32 = 9;
    pub const GET_ALT_SETTING: u32 = 10;
    pub const ALT_SETTING_STATUS: u32 = 11;
    pub const START_ISO_STREAM: u32 = 12;
    pub const STOP_ISO_STREAM: u32 = 13;
    pub const ISO_STREAM_STATUS: u32 = 14;
    pub const START_INTERRUPT_RECEIVING: u32 = 15;
    pub const STOP_INTERRUPT_RECEIVING: u32 = 16;
    pub const INTERRUPT_RECEIVING_STATUS: u32 = 17;
    pub const ALLOC_BULK_STREAMS: u32 = 18;
    pub const FREE_BULK_STREAMS: u32 = 19;
    pub const BULK_STREAMS_STATUS: u32 = 20;
    pub const CANCEL_DATA_PACKET: u32 = 21;
    pub const FILTER_REJECT: u32 = 22;
    pub const FILTER_FILTER: u32 = 23;
    pub const DEVICE_DISCONNECT_ACK: u32 = 24;
    pub const START_BULK_RECEIVING: u32 = 25;
    pub const STOP_BULK_RECEIVING: u32 = 26;
    pub const BULK_RECEIVING_STATUS: u32 = 27;
    pub const CONTROL_PACKET: u32 = 100;
    pub const BULK_PACKET: u32 = 101;
    pub const ISO_PACKET: u32 = 102;
    pub const INTERRUPT_PACKET: u32 = 103;
    pub const BUFFERED_BULK_PACKET: u32 = 104;

    pub const CAP_CONNECT_DEVICE_VERSION: u32 = 1;
    pub const CAP_EP_INFO_MAX_PACKET_SIZE: u32 = 4;
    pub const CAP_64BITS_IDS: u32 = 5;
    pub const CAP_32BITS_BULK_LENGTH: u32 = 6;

    pub const ST_SUCCESS: u8 = 0;
    pub const ST_CANCELLED: u8 = 1;
    pub const ST_INVAL: u8 = 2;
    pub const ST_IOERROR: u8 = 3;
    pub const ST_STALL: u8 = 4;
    pub const ST_TIMEOUT: u8 = 5;
    pub const ST_BABBLE: u8 = 6;

    pub const TYPE_INVALID: u8 = 255;
}

/// Linux-foutcode (negatief) naar usbredir-status.
pub fn errno_to_status(e: i32) -> u8 {
    use redir::*;
    match -e {
        0 => ST_SUCCESS,
        2 | 104 => ST_CANCELLED,  // ENOENT, ECONNRESET
        32 => ST_STALL,           // EPIPE
        62 | 110 => ST_TIMEOUT,   // ETIME, ETIMEDOUT
        75 => ST_BABBLE,          // EOVERFLOW
        22 => ST_INVAL,           // EINVAL
        121 => ST_SUCCESS,        // EREMOTEIO: korte overdracht
        _ => ST_IOERROR,
    }
}

/// Linux-snelheid naar usbredir-snelheid.
fn redir_speed(linux: u32) -> u8 {
    match linux {
        1 => 0,
        2 => 1,
        3 => 2,
        5 | 6 => 3,
        _ => 255,
    }
}

/// Endpointadres naar index in de usbredir-tabellen (0..15 uit, 16..31 in).
pub fn ep_index(ep: u8) -> usize {
    (((ep & 0x80) >> 3) | (ep & 0x0f)) as usize
}

// ---------------------------------------------------------------------------
// Descriptoren
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub address: u8,
    pub attributes: u8,
    pub max_packet_size: u16,
    pub interval: u8,
}

impl Endpoint {
    /// Bytes per (micro)frame, inclusief extra transacties (high speed).
    pub fn bytes_per_packet(&self) -> u32 {
        let base = (self.max_packet_size & 0x7ff) as u32;
        let mult = ((self.max_packet_size >> 11) & 3) as u32 + 1;
        base * mult
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AltSetting {
    pub number: u8,
    pub alt: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub value: u8,
    pub alts: Vec<AltSetting>,
}

impl Config {
    /// Ontleed een volledige configuratiedescriptor.
    pub fn parse(b: &[u8]) -> Result<Config> {
        if b.len() < 9 || b[1] != 2 {
            return Err(Error::Invalid("ongeldige configuratiedescriptor".into()));
        }
        let mut cfg = Config { value: b[5], alts: Vec::new() };
        let mut i = b[0] as usize;
        while i + 2 <= b.len() {
            let len = b[i] as usize;
            if len < 2 || i + len > b.len() {
                break;
            }
            let d = &b[i..i + len];
            match d[1] {
                4 if len >= 9 => cfg.alts.push(AltSetting {
                    number: d[2],
                    alt: d[3],
                    class: d[5],
                    subclass: d[6],
                    protocol: d[7],
                    endpoints: Vec::new(),
                }),
                5 if len >= 7 => {
                    if let Some(a) = cfg.alts.last_mut() {
                        a.endpoints.push(Endpoint {
                            address: d[2],
                            attributes: d[3],
                            max_packet_size: le16(&d[4..]),
                            interval: d[6],
                        });
                    }
                }
                _ => {}
            }
            i += len;
        }
        Ok(cfg)
    }

    /// Interfacenummers (uniek, in volgorde).
    pub fn interfaces(&self) -> Vec<u8> {
        let mut v: Vec<u8> = Vec::new();
        for a in &self.alts {
            if !v.contains(&a.number) {
                v.push(a.number);
            }
        }
        v
    }

    pub fn alt(&self, iface: u8, alt: u8) -> Option<&AltSetting> {
        self.alts.iter().find(|a| a.number == iface && a.alt == alt)
    }
}

// ---------------------------------------------------------------------------
// De brug
// ---------------------------------------------------------------------------

/// Wat er bij een lopend USB/IP-verzoek hoort.
enum Pending {
    Control { id: u64, dir_in: bool, setup: [u8; 8] },
    Bulk { id: u64, ep: u8, dir_in: bool },
    Interrupt { id: u64, ep: u8, dir_in: bool },
    IntRecv { ep: u8 },
    IsoIn { ep: u8 },
    IsoOut,
    Internal(mpsc::Sender<RetSubmit>, bool),
}

impl Pending {
    fn dir_in(&self) -> bool {
        match self {
            Pending::Control { dir_in, .. } | Pending::Bulk { dir_in, .. } | Pending::Interrupt { dir_in, .. } => *dir_in,
            Pending::IntRecv { .. } | Pending::IsoIn { .. } => true,
            Pending::IsoOut => false,
            Pending::Internal(_, d) => *d,
        }
    }
}

#[derive(Default)]
struct State {
    pending: HashMap<u32, Pending>,
    /// usbredir-id -> USB/IP-volgnummer (voor annuleren).
    by_id: HashMap<u64, u32>,
    /// Volgnummer van een UNLINK -> volgnummer van het geannuleerde verzoek.
    unlinks: HashMap<u32, u32>,
    configs: Vec<Config>,
    config: u8,
    alts: HashMap<u8, u8>,
    int_recv: HashSet<u8>,
    iso: HashMap<u8, u8>,
    peer_caps: u32,
    have_peer: bool,
    /// Grootte van endpoint 0 (uit de devicedescriptor).
    max_packet0: u16,
}

/// Tellers (voor tests en de logboeken).
#[derive(Debug, Default)]
pub struct Stats {
    pub controls: AtomicU64,
    pub bulks: AtomicU64,
    pub interrupts_in: AtomicU64,
    pub iso_packets: AtomicU64,
    pub set_configs: AtomicU64,
}

struct Shared {
    dev: UsbipDevice,
    devid: u32,
    interrupt_urbs: usize,
    usbip: Mutex<TcpStream>,
    qemu: Mutex<TcpStream>,
    seq: AtomicU32,
    next_int_id: AtomicU64,
    state: Mutex<State>,
    stop: AtomicBool,
    stats: Stats,
    port_reset: bool,
}

/// Instellingen van de brug.
#[derive(Debug, Clone)]
pub struct BridgeOptions {
    /// Een reset doorsturen als hub-verzoek (zoals Linux' vhci-hcd).
    /// usbipd-win kent dat niet; daar laten we het apparaat zelf herstarten
    /// via SET_CONFIGURATION.
    pub port_reset: bool,
    /// Uitstaande verzoeken per interrupt-endpoint.
    pub interrupt_urbs: usize,
}

impl Default for BridgeOptions {
    fn default() -> Self {
        Self { port_reset: false, interrupt_urbs: 2 }
    }
}

/// Een uitgeleend apparaat dat met QEMU verbonden is.
pub struct Bridge {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Bridge {
    /// Leen `busid` bij de server op `usbip_addr` en verbind met QEMU's
    /// usb-redir-socket op `qemu_addr` (QEMU luistert; we proberen enkele
    /// seconden tot QEMU klaar is).
    pub fn start(usbip_addr: &str, busid: &str, qemu_addr: &str, opts: BridgeOptions) -> Result<Bridge> {
        let (usbip, dev) = import(usbip_addr, busid)?;
        let qemu = connect_retry(qemu_addr, Duration::from_secs(20))?;
        let shared = Arc::new(Shared {
            devid: dev.devid(),
            dev,
            interrupt_urbs: opts.interrupt_urbs.max(1),
            usbip: Mutex::new(usbip.try_clone()?),
            qemu: Mutex::new(qemu.try_clone()?),
            seq: AtomicU32::new(1),
            next_int_id: AtomicU64::new(1),
            state: Mutex::new(State::default()),
            stop: AtomicBool::new(false),
            stats: Stats::default(),
            port_reset: opts.port_reset,
        });
        let mut threads = Vec::new();
        {
            let sh = shared.clone();
            let mut rd = usbip;
            threads.push(std::thread::spawn(move || usbip_reader(&sh, &mut rd)));
        }
        // Descriptoren ophalen voor we QEMU iets laten zien.
        if let Err(e) = init_device(&shared) {
            shutdown(&shared);
            return Err(e);
        }
        {
            let sh = shared.clone();
            let mut rd = qemu;
            threads.push(std::thread::spawn(move || qemu_reader(&sh, &mut rd)));
        }
        Ok(Bridge { shared, threads })
    }

    pub fn device(&self) -> &UsbipDevice {
        &self.shared.dev
    }

    pub fn stats(&self) -> &Stats {
        &self.shared.stats
    }

    /// Nog verbonden met beide kanten?
    pub fn alive(&self) -> bool {
        !self.shared.stop.load(Ordering::SeqCst)
    }

    /// Apparaat teruggeven (verbindingen sluiten).
    pub fn stop(&mut self) {
        shutdown(&self.shared);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop();
    }
}

fn shutdown(sh: &Shared) {
    sh.stop.store(true, Ordering::SeqCst);
    if let Ok(s) = sh.usbip.lock() {
        let _ = s.shutdown(Shutdown::Both);
    }
    if let Ok(s) = sh.qemu.lock() {
        let _ = s.shutdown(Shutdown::Both);
    }
    // Wachtende interne verzoeken loslaten.
    if let Ok(mut st) = sh.state.lock() {
        st.pending.clear();
    }
}

fn connect_retry(addr: &str, total: Duration) -> Result<TcpStream> {
    let t0 = std::time::Instant::now();
    loop {
        match connect(addr) {
            Ok(s) => return Ok(s),
            Err(e) if t0.elapsed() > total => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Device- en configuratiedescriptoren ophalen.
fn init_device(sh: &Shared) -> Result<()> {
    let dd = control_sync(sh, [0x80, 6, 0, 1, 0, 0, 18, 0], &[], 18)?;
    if dd.data.len() < 18 {
        return Err(Error::Invalid("USB/IP: devicedescriptor onvolledig".into()));
    }
    let mp0 = if sh.dev.speed >= 5 { 1u16 << dd.data[7].min(15) } else { dd.data[7] as u16 };
    let ncfg = dd.data[17].max(1);
    let mut configs = Vec::new();
    for idx in 0..ncfg {
        let head = control_sync(sh, [0x80, 6, idx, 2, 0, 0, 9, 0], &[], 9)?;
        if head.data.len() < 9 {
            continue;
        }
        let total = le16(&head.data[2..]).max(9);
        let [lo, hi] = total.to_le_bytes();
        let full = control_sync(sh, [0x80, 6, idx, 2, 0, 0, lo, hi], &[], total as u32)?;
        if let Ok(c) = Config::parse(&full.data) {
            configs.push(c);
        }
    }
    {
        let mut st = sh.state.lock().unwrap();
        st.configs = configs;
        st.config = sh.dev.config_value;
        st.max_packet0 = mp0;
    }
    Ok(())
}

fn next_seq(sh: &Shared) -> u32 {
    sh.seq.fetch_add(1, Ordering::SeqCst)
}

fn send_usbip(sh: &Shared, bytes: &[u8]) -> Result<()> {
    let mut s = sh.usbip.lock().unwrap();
    s.write_all(bytes)?;
    Ok(())
}

/// Stuur een verzoek naar de server en onthoud wat het was.
#[allow(clippy::too_many_arguments)]
fn submit(
    sh: &Shared,
    p: Pending,
    id: Option<u64>,
    dir_in: bool,
    ep: u8,
    len: u32,
    interval: u32,
    setup: [u8; 8],
    out: &[u8],
    iso: &[u32],
) -> Result<u32> {
    let seq = next_seq(sh);
    {
        let mut st = sh.state.lock().unwrap();
        st.pending.insert(seq, p);
        if let Some(id) = id {
            st.by_id.insert(id, seq);
        }
    }
    let msg = cmd_submit(seq, sh.devid, dir_in, ep, len, interval, setup, out, iso);
    if let Err(e) = send_usbip(sh, &msg) {
        sh.state.lock().unwrap().pending.remove(&seq);
        return Err(e);
    }
    Ok(seq)
}

/// Een control-overdracht en wacht op het antwoord.
fn control_sync(sh: &Shared, setup: [u8; 8], out: &[u8], len_in: u32) -> Result<RetSubmit> {
    let (tx, rx) = mpsc::channel();
    let dir_in = setup[0] & 0x80 != 0;
    let len = if dir_in { len_in } else { out.len() as u32 };
    submit(sh, Pending::Internal(tx, dir_in), None, dir_in, 0, len, 0, setup, out, &[])?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| Error::Invalid("USB/IP: het apparaat antwoordt niet".into()))
}

/// Draad die antwoorden van de server leest.
fn usbip_reader(sh: &Shared, rd: &mut TcpStream) {
    loop {
        if sh.stop.load(Ordering::SeqCst) {
            break;
        }
        let msg = read_ret(rd, |seq| {
            let st = sh.state.lock().unwrap();
            st.pending.get(&seq).map(Pending::dir_in).unwrap_or(true)
        });
        match msg {
            Ok(UsbipMsg::Submit(seq, r)) => on_ret_submit(sh, seq, r),
            Ok(UsbipMsg::Unlink(seq, status)) => on_ret_unlink(sh, seq, status),
            Err(_) => break,
        }
    }
    // Apparaat weg of server gestopt: QEMU laten weten.
    if !sh.stop.swap(true, Ordering::SeqCst) {
        let _ = send_redir(sh, redir::DEVICE_DISCONNECT, 0, &[], &[]);
    }
    shutdown(sh);
}

fn on_ret_submit(sh: &Shared, seq: u32, r: RetSubmit) {
    let p = {
        let mut st = sh.state.lock().unwrap();
        let p = st.pending.remove(&seq);
        if let Some(Pending::Control { id, .. } | Pending::Bulk { id, .. } | Pending::Interrupt { id, .. }) = &p {
            st.by_id.remove(id);
        }
        p
    };
    let Some(p) = p else { return };
    let status = errno_to_status(r.status);
    match p {
        Pending::Internal(tx, _) => {
            let _ = tx.send(r);
        }
        Pending::Control { id, dir_in, setup } => {
            sh.stats.controls.fetch_add(1, Ordering::Relaxed);
            let mut h = [0u8; 10];
            h[0] = if dir_in { 0x80 } else { 0 };
            h[1] = setup[1];
            h[2] = setup[0];
            h[3] = status;
            h[4..6].copy_from_slice(&setup[2..4]);
            h[6..8].copy_from_slice(&setup[4..6]);
            let n = if dir_in { r.data.len() } else { r.actual as usize };
            h[8..10].copy_from_slice(&(n as u16).to_le_bytes());
            let _ = send_redir(sh, redir::CONTROL_PACKET, id, &h, if dir_in { &r.data } else { &[] });
        }
        Pending::Bulk { id, ep, dir_in } => {
            sh.stats.bulks.fetch_add(1, Ordering::Relaxed);
            let n = if dir_in { r.data.len() as u32 } else { r.actual };
            let h = bulk_header(sh, ep, status, n);
            let _ = send_redir(sh, redir::BULK_PACKET, id, &h, if dir_in { &r.data } else { &[] });
        }
        Pending::Interrupt { id, ep, dir_in } => {
            let n = if dir_in { r.data.len() } else { r.actual as usize };
            let mut h = [ep, status, 0, 0];
            h[2..4].copy_from_slice(&(n as u16).to_le_bytes());
            let _ = send_redir(sh, redir::INTERRUPT_PACKET, id, &h, if dir_in { &r.data } else { &[] });
        }
        Pending::IntRecv { ep } => {
            let active = sh.state.lock().unwrap().int_recv.contains(&ep);
            if !active || status == redir::ST_CANCELLED {
                return;
            }
            if status == redir::ST_SUCCESS {
                sh.stats.interrupts_in.fetch_add(1, Ordering::Relaxed);
                let id = sh.next_int_id.fetch_add(1, Ordering::Relaxed);
                let mut h = [ep, status, 0, 0];
                h[2..4].copy_from_slice(&(r.data.len() as u16).to_le_bytes());
                let _ = send_redir(sh, redir::INTERRUPT_PACKET, id, &h, &r.data);
                let _ = submit_int_recv(sh, ep);
            } else {
                // Fout: stoppen en QEMU inlichten (zoals usbredirhost).
                sh.state.lock().unwrap().int_recv.remove(&ep);
                let _ = send_redir(sh, redir::INTERRUPT_RECEIVING_STATUS, 0, &[status, ep], &[]);
            }
        }
        Pending::IsoIn { ep } => {
            let active = sh.state.lock().unwrap().iso.contains_key(&ep);
            if !active || status == redir::ST_CANCELLED {
                return;
            }
            let mut off = 0usize;
            for (_, actual, st) in &r.iso {
                let n = (*actual as usize).min(r.data.len().saturating_sub(off));
                let mut h = [ep, errno_to_status(*st), 0, 0];
                h[2..4].copy_from_slice(&(n as u16).to_le_bytes());
                let id = sh.next_int_id.fetch_add(1, Ordering::Relaxed);
                let _ = send_redir(sh, redir::ISO_PACKET, id, &h, &r.data[off..off + n]);
                sh.stats.iso_packets.fetch_add(1, Ordering::Relaxed);
                off += n;
            }
            let _ = submit_iso_in(sh, ep);
        }
        Pending::IsoOut => {}
    }
}

fn on_ret_unlink(sh: &Shared, seq: u32, status: i32) {
    let victim = {
        let mut st = sh.state.lock().unwrap();
        let Some(v) = st.unlinks.remove(&seq) else { return };
        // Alleen als het geannuleerde verzoek nog openstaat (anders kwam het
        // antwoord al binnen).
        if status == 0 {
            return;
        }
        let p = st.pending.remove(&v);
        if let Some(Pending::Control { id, .. } | Pending::Bulk { id, .. } | Pending::Interrupt { id, .. }) = &p {
            st.by_id.remove(id);
        }
        p
    };
    // QEMU wacht op een antwoord met status "geannuleerd".
    let c = redir::ST_CANCELLED;
    match victim {
        Some(Pending::Control { id, dir_in, setup }) => {
            let mut h = [0u8; 10];
            h[0] = if dir_in { 0x80 } else { 0 };
            h[1] = setup[1];
            h[2] = setup[0];
            h[3] = c;
            h[4..8].copy_from_slice(&setup[2..6]);
            let _ = send_redir(sh, redir::CONTROL_PACKET, id, &h, &[]);
        }
        Some(Pending::Bulk { id, ep, .. }) => {
            let h = bulk_header(sh, ep, c, 0);
            let _ = send_redir(sh, redir::BULK_PACKET, id, &h, &[]);
        }
        Some(Pending::Interrupt { id, ep, .. }) => {
            let _ = send_redir(sh, redir::INTERRUPT_PACKET, id, &[ep, c, 0, 0], &[]);
        }
        Some(Pending::Internal(tx, _)) => {
            let _ = tx.send(RetSubmit { status: -104, ..Default::default() });
        }
        _ => {}
    }
}

fn peer_has(sh: &Shared, cap: u32) -> bool {
    let st = sh.state.lock().unwrap();
    st.peer_caps & (1 << cap) != 0
}

fn use64(sh: &Shared) -> bool {
    peer_has(sh, redir::CAP_64BITS_IDS)
}

fn bulk_header(sh: &Shared, ep: u8, status: u8, len: u32) -> Vec<u8> {
    let mut h = vec![ep, status];
    h.extend_from_slice(&((len & 0xffff) as u16).to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    if peer_has(sh, redir::CAP_32BITS_BULK_LENGTH) {
        h.extend_from_slice(&((len >> 16) as u16).to_le_bytes());
    }
    h
}

/// Een usbredir-pakket naar QEMU.
fn send_redir(sh: &Shared, ty: u32, id: u64, hdr: &[u8], data: &[u8]) -> Result<()> {
    let wide = ty != redir::HELLO && use64(sh);
    let mut v = Vec::with_capacity(16 + hdr.len() + data.len());
    v.extend_from_slice(&ty.to_le_bytes());
    v.extend_from_slice(&((hdr.len() + data.len()) as u32).to_le_bytes());
    if wide {
        v.extend_from_slice(&id.to_le_bytes());
    } else {
        v.extend_from_slice(&(id as u32).to_le_bytes());
    }
    v.extend_from_slice(hdr);
    v.extend_from_slice(data);
    let mut s = sh.qemu.lock().unwrap();
    s.write_all(&v)?;
    Ok(())
}

/// Eigen capabilities.
fn our_caps() -> u32 {
    use redir::*;
    (1 << CAP_CONNECT_DEVICE_VERSION) | (1 << CAP_EP_INFO_MAX_PACKET_SIZE) | (1 << CAP_64BITS_IDS) | (1 << CAP_32BITS_BULK_LENGTH)
}

/// Lengte van de soortspecifieke kop van een pakket van QEMU.
fn type_header_len(sh: &Shared, ty: u32) -> Option<usize> {
    use redir::*;
    Some(match ty {
        HELLO => 64,
        RESET | GET_CONFIGURATION | CANCEL_DATA_PACKET | FILTER_REJECT | FILTER_FILTER | DEVICE_DISCONNECT_ACK => 0,
        SET_CONFIGURATION | GET_ALT_SETTING | STOP_ISO_STREAM | START_INTERRUPT_RECEIVING | STOP_INTERRUPT_RECEIVING => 1,
        SET_ALT_SETTING => 2,
        START_ISO_STREAM => 3,
        ALLOC_BULK_STREAMS => 8,
        FREE_BULK_STREAMS => 4,
        START_BULK_RECEIVING => 10,
        STOP_BULK_RECEIVING => 5,
        CONTROL_PACKET => 10,
        BULK_PACKET => if peer_has(sh, CAP_32BITS_BULK_LENGTH) { 10 } else { 8 },
        ISO_PACKET | INTERRUPT_PACKET => 4,
        BUFFERED_BULK_PACKET => 10,
        // Alleen van host naar guest; van QEMU nooit verwacht.
        DEVICE_CONNECT | DEVICE_DISCONNECT | INTERFACE_INFO | EP_INFO | CONFIGURATION_STATUS | ALT_SETTING_STATUS
        | ISO_STREAM_STATUS | INTERRUPT_RECEIVING_STATUS | BULK_STREAMS_STATUS | BULK_RECEIVING_STATUS => return None,
        _ => return None,
    })
}

/// Draad die pakketten van QEMU leest en uitvoert.
fn qemu_reader(sh: &Shared, rd: &mut TcpStream) {
    // Hallo zeggen (32-bit-id: de caps van QEMU kennen we nog niet).
    let mut hello = [0u8; 64];
    let ver = b"YorVM usbip-brug 1";
    hello[..ver.len()].copy_from_slice(ver);
    let _ = send_redir(sh, redir::HELLO, 0, &hello, &our_caps().to_le_bytes());
    loop {
        if sh.stop.load(Ordering::SeqCst) {
            break;
        }
        let wide = sh.state.lock().unwrap().have_peer && use64(sh);
        let mut h = [0u8; 16];
        let hl = if wide { 16 } else { 12 };
        if rd.read_exact(&mut h[..hl]).is_err() {
            break;
        }
        let ty = le32(&h[0..]);
        let len = le32(&h[4..]) as usize;
        let id = if wide { u64::from_le_bytes(h[8..16].try_into().unwrap()) } else { le32(&h[8..]) as u64 };
        if len > 64 * 1024 * 1024 {
            break;
        }
        let mut body = vec![0u8; len];
        if rd.read_exact(&mut body).is_err() {
            break;
        }
        let Some(thl) = type_header_len(sh, ty) else { continue };
        if thl > body.len() {
            break;
        }
        let (th, data) = body.split_at(thl);
        if handle_qemu(sh, ty, id, th, data).is_err() {
            break;
        }
    }
    // QEMU weg (VM gestopt of apparaat losgekoppeld): apparaat teruggeven.
    shutdown(sh);
}

fn send_device_info(sh: &Shared) -> Result<()> {
    let (cfg, alts, mp0) = {
        let st = sh.state.lock().unwrap();
        (st.configs.iter().find(|c| c.value == st.config).cloned(), st.alts.clone(), st.max_packet0)
    };
    // interface_info
    let mut ii = vec![0u8; 4 + 128];
    let mut ep = EpInfo::new(if mp0 == 0 { 64 } else { mp0 });
    if let Some(cfg) = &cfg {
        let ifs = cfg.interfaces();
        ii[0..4].copy_from_slice(&(ifs.len().min(32) as u32).to_le_bytes());
        for (k, n) in ifs.iter().take(32).enumerate() {
            let a = alts.get(n).copied().unwrap_or(0);
            if let Some(alt) = cfg.alt(*n, a).or_else(|| cfg.alt(*n, 0)) {
                ii[4 + k] = alt.number;
                ii[36 + k] = alt.class;
                ii[68 + k] = alt.subclass;
                ii[100 + k] = alt.protocol;
                for e in &alt.endpoints {
                    ep.set(e, alt.number);
                }
            }
        }
    }
    send_redir(sh, redir::INTERFACE_INFO, 0, &ii, &[])?;
    send_redir(sh, redir::EP_INFO, 0, &ep.bytes(peer_has(sh, redir::CAP_EP_INFO_MAX_PACKET_SIZE)), &[])
}

struct EpInfo {
    ty: [u8; 32],
    interval: [u8; 32],
    iface: [u8; 32],
    mps: [u16; 32],
}

impl EpInfo {
    fn new(mp0: u16) -> Self {
        let mut e = EpInfo { ty: [redir::TYPE_INVALID; 32], interval: [0; 32], iface: [0; 32], mps: [0; 32] };
        for i in [0usize, 16] {
            e.ty[i] = 0;
            e.mps[i] = mp0;
        }
        e
    }
    fn set(&mut self, ep: &Endpoint, iface: u8) {
        let i = ep_index(ep.address);
        self.ty[i] = ep.attributes & 3;
        self.interval[i] = ep.interval;
        self.iface[i] = iface;
        self.mps[i] = ep.max_packet_size;
    }
    fn bytes(&self, with_mps: bool) -> Vec<u8> {
        let mut v = Vec::with_capacity(160);
        v.extend_from_slice(&self.ty);
        v.extend_from_slice(&self.interval);
        v.extend_from_slice(&self.iface);
        if with_mps {
            for m in self.mps {
                v.extend_from_slice(&m.to_le_bytes());
            }
        }
        v
    }
}

/// Endpoint in de huidige configuratie/alt-instelling.
fn find_ep(sh: &Shared, addr: u8) -> Option<Endpoint> {
    let st = sh.state.lock().unwrap();
    let cfg = st.configs.iter().find(|c| c.value == st.config)?;
    for n in cfg.interfaces() {
        let a = st.alts.get(&n).copied().unwrap_or(0);
        if let Some(alt) = cfg.alt(n, a)
            && let Some(e) = alt.endpoints.iter().find(|e| e.address == addr)
        {
            return Some(e.clone());
        }
    }
    None
}

fn submit_int_recv(sh: &Shared, ep: u8) -> Result<u32> {
    let e = find_ep(sh, ep).ok_or_else(|| Error::Invalid("onbekend endpoint".into()))?;
    submit(sh, Pending::IntRecv { ep }, None, true, ep, e.bytes_per_packet(), e.interval.max(1) as u32, [0; 8], &[], &[])
}

fn submit_iso_in(sh: &Shared, ep: u8) -> Result<u32> {
    let pkts = *sh.state.lock().unwrap().iso.get(&ep).ok_or_else(|| Error::Invalid("geen iso-stroom".into()))?;
    let e = find_ep(sh, ep).ok_or_else(|| Error::Invalid("onbekend endpoint".into()))?;
    let per = e.bytes_per_packet();
    let lens = vec![per; pkts.max(1) as usize];
    submit(sh, Pending::IsoIn { ep }, None, true, ep, per * lens.len() as u32, e.interval.max(1) as u32, [0; 8], &[], &lens)
}

/// Lopende stromen (interrupt/iso) stoppen: alle, of alleen die van één
/// interface (bij een andere alt-instelling).
fn stop_streams(sh: &Shared, iface: Option<u8>) {
    let victims: Vec<u32> = {
        let mut st = sh.state.lock().unwrap();
        let eps: Option<HashSet<u8>> = iface.map(|n| {
            st.configs
                .iter()
                .filter(|c| c.value == st.config)
                .flat_map(|c| c.alts.iter().filter(|a| a.number == n).flat_map(|a| a.endpoints.iter().map(|e| e.address)))
                .collect()
        });
        let hit = |ep: u8| eps.as_ref().is_none_or(|s| s.contains(&ep));
        st.int_recv.retain(|e| !hit(*e));
        st.iso.retain(|e, _| !hit(*e));
        st.pending
            .iter()
            .filter(|(_, p)| match p {
                Pending::IntRecv { ep } | Pending::IsoIn { ep } => hit(*ep),
                _ => false,
            })
            .map(|(s, _)| *s)
            .collect()
    };
    for v in victims {
        let _ = unlink(sh, v);
    }
}

fn unlink(sh: &Shared, victim: u32) -> Result<()> {
    let seq = next_seq(sh);
    sh.state.lock().unwrap().unlinks.insert(seq, victim);
    send_usbip(sh, &cmd_unlink(seq, sh.devid, victim))
}

fn handle_qemu(sh: &Shared, ty: u32, id: u64, th: &[u8], data: &[u8]) -> Result<()> {
    use redir::*;
    match ty {
        HELLO => {
            let caps = if data.len() >= 4 { le32(data) } else { 0 };
            {
                let mut st = sh.state.lock().unwrap();
                st.peer_caps = caps & our_caps();
                st.have_peer = true;
            }
            // Apparaat aanbieden.
            send_device_info(sh)?;
            let d = &sh.dev;
            let mut c = vec![redir_speed(d.speed), d.class, d.subclass, d.protocol];
            c.extend_from_slice(&d.vendor_id.to_le_bytes());
            c.extend_from_slice(&d.product_id.to_le_bytes());
            if peer_has(sh, CAP_CONNECT_DEVICE_VERSION) {
                c.extend_from_slice(&d.bcd_device.to_le_bytes());
            }
            send_redir(sh, DEVICE_CONNECT, 0, &c, &[])?;
        }
        RESET => {
            stop_streams(sh, None);
            if sh.port_reset {
                // SET_FEATURE(PORT_RESET) zoals vhci-hcd; de Linux-server
                // reset dan het echte apparaat.
                let _ = control_sync(sh, [0x23, 3, 4, 0, 0, 0, 0, 0], &[], 0);
            }
            sh.state.lock().unwrap().alts.clear();
        }
        SET_CONFIGURATION => {
            let cfg = th[0];
            stop_streams(sh, None);
            sh.stats.set_configs.fetch_add(1, Ordering::Relaxed);
            let r = control_sync(sh, [0x00, 9, cfg, 0, 0, 0, 0, 0], &[], 0)?;
            let status = errno_to_status(r.status);
            if status == ST_SUCCESS {
                let mut st = sh.state.lock().unwrap();
                st.config = cfg;
                st.alts.clear();
            }
            send_device_info(sh)?;
            let cur = sh.state.lock().unwrap().config;
            send_redir(sh, CONFIGURATION_STATUS, id, &[status, cur], &[])?;
        }
        GET_CONFIGURATION => {
            let cur = sh.state.lock().unwrap().config;
            send_redir(sh, CONFIGURATION_STATUS, id, &[ST_SUCCESS, cur], &[])?;
        }
        SET_ALT_SETTING => {
            let (iface, alt) = (th[0], th[1]);
            // Stromen van deze interface stoppen.
            stop_streams(sh, Some(iface));
            let r = control_sync(sh, [0x01, 11, alt, 0, iface, 0, 0, 0], &[], 0)?;
            let status = errno_to_status(r.status);
            if status == ST_SUCCESS {
                sh.state.lock().unwrap().alts.insert(iface, alt);
            }
            send_device_info(sh)?;
            let cur = sh.state.lock().unwrap().alts.get(&iface).copied().unwrap_or(0);
            send_redir(sh, ALT_SETTING_STATUS, id, &[status, iface, cur], &[])?;
        }
        GET_ALT_SETTING => {
            let iface = th[0];
            let cur = sh.state.lock().unwrap().alts.get(&iface).copied().unwrap_or(0);
            send_redir(sh, ALT_SETTING_STATUS, id, &[ST_SUCCESS, iface, cur], &[])?;
        }
        START_INTERRUPT_RECEIVING => {
            let ep = th[0];
            let ok = find_ep(sh, ep).is_some_and(|e| e.attributes & 3 == 3) && ep & 0x80 != 0;
            if ok {
                sh.state.lock().unwrap().int_recv.insert(ep);
                for _ in 0..sh.interrupt_urbs {
                    submit_int_recv(sh, ep)?;
                }
            }
            send_redir(sh, INTERRUPT_RECEIVING_STATUS, id, &[if ok { ST_SUCCESS } else { ST_INVAL }, ep], &[])?;
        }
        STOP_INTERRUPT_RECEIVING => {
            let ep = th[0];
            let victims: Vec<u32> = {
                let mut st = sh.state.lock().unwrap();
                st.int_recv.remove(&ep);
                st.pending.iter().filter(|(_, p)| matches!(p, Pending::IntRecv { ep: e } if *e == ep)).map(|(s, _)| *s).collect()
            };
            for v in victims {
                unlink(sh, v)?;
            }
            send_redir(sh, INTERRUPT_RECEIVING_STATUS, id, &[ST_SUCCESS, ep], &[])?;
        }
        START_ISO_STREAM => {
            let (ep, pkts, urbs) = (th[0], th[1].max(1), th[2].max(1));
            let ok = find_ep(sh, ep).is_some_and(|e| e.attributes & 3 == 1);
            if ok {
                sh.state.lock().unwrap().iso.insert(ep, pkts);
                if ep & 0x80 != 0 {
                    for _ in 0..urbs {
                        submit_iso_in(sh, ep)?;
                    }
                }
            }
            send_redir(sh, ISO_STREAM_STATUS, id, &[if ok { ST_SUCCESS } else { ST_INVAL }, ep], &[])?;
        }
        STOP_ISO_STREAM => {
            let ep = th[0];
            let victims: Vec<u32> = {
                let mut st = sh.state.lock().unwrap();
                st.iso.remove(&ep);
                st.pending.iter().filter(|(_, p)| matches!(p, Pending::IsoIn { ep: e } if *e == ep)).map(|(s, _)| *s).collect()
            };
            for v in victims {
                unlink(sh, v)?;
            }
            send_redir(sh, ISO_STREAM_STATUS, id, &[ST_SUCCESS, ep], &[])?;
        }
        ALLOC_BULK_STREAMS | FREE_BULK_STREAMS => {
            // Niet aangeboden (geen cap); netjes weigeren.
            let mut h = th[..4.min(th.len())].to_vec();
            h.resize(8, 0);
            h.push(ST_INVAL);
            send_redir(sh, BULK_STREAMS_STATUS, id, &h, &[])?;
        }
        CANCEL_DATA_PACKET => {
            let seq = sh.state.lock().unwrap().by_id.get(&id).copied();
            if let Some(seq) = seq {
                unlink(sh, seq)?;
            }
        }
        CONTROL_PACKET => {
            let (ep, request, reqtype, value, index, length) =
                (th[0], th[1], th[2], le16(&th[4..]), le16(&th[6..]), le16(&th[8..]));
            let dir_in = ep & 0x80 != 0;
            let setup = {
                let mut s = [reqtype, request, 0, 0, 0, 0, 0, 0];
                s[2..4].copy_from_slice(&value.to_le_bytes());
                s[4..6].copy_from_slice(&index.to_le_bytes());
                s[6..8].copy_from_slice(&length.to_le_bytes());
                s
            };
            let len = if dir_in { length as u32 } else { data.len() as u32 };
            submit(sh, Pending::Control { id, dir_in, setup }, Some(id), dir_in, 0, len, 0, setup, data, &[])?;
        }
        BULK_PACKET => {
            let ep = th[0];
            let mut len = le16(&th[2..]) as u32;
            if th.len() >= 10 {
                len |= (le16(&th[8..]) as u32) << 16;
            }
            let dir_in = ep & 0x80 != 0;
            let n = if dir_in { len } else { data.len() as u32 };
            submit(sh, Pending::Bulk { id, ep, dir_in }, Some(id), dir_in, ep, n, 0, [0; 8], data, &[])?;
        }
        INTERRUPT_PACKET => {
            let ep = th[0];
            let dir_in = ep & 0x80 != 0;
            let e = find_ep(sh, ep);
            let interval = e.as_ref().map(|e| e.interval.max(1)).unwrap_or(1) as u32;
            let n = if dir_in { e.map(|e| e.bytes_per_packet()).unwrap_or(64) } else { data.len() as u32 };
            submit(sh, Pending::Interrupt { id, ep, dir_in }, Some(id), dir_in, ep, n, interval, [0; 8], data, &[])?;
        }
        ISO_PACKET => {
            let ep = th[0];
            if ep & 0x80 == 0 && !data.is_empty() {
                let interval = find_ep(sh, ep).map(|e| e.interval.max(1)).unwrap_or(1) as u32;
                submit(sh, Pending::IsoOut, None, false, ep, data.len() as u32, interval, [0; 8], data, &[data.len() as u32])?;
            }
        }
        START_BULK_RECEIVING | STOP_BULK_RECEIVING => {
            // Niet aangeboden (geen cap).
            let mut h = th[..4.min(th.len())].to_vec();
            h.resize(4, 0);
            h.push(th.get(4).copied().unwrap_or(0));
            h.push(ST_INVAL);
            send_redir(sh, BULK_RECEIVING_STATUS, id, &h, &[])?;
        }
        FILTER_REJECT | FILTER_FILTER | DEVICE_DISCONNECT_ACK | BUFFERED_BULK_PACKET => {}
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// usbipd-win (Windows)
// ---------------------------------------------------------------------------

/// Een apparaat zoals `usbipd state` het meldt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbipdEntry {
    pub busid: Option<String>,
    pub vendor_id: u16,
    pub product_id: u16,
    pub description: String,
    /// Gedeeld (`usbipd bind`).
    pub shared: bool,
    /// Nu uitgeleend aan een client.
    pub attached: bool,
}

/// Uitvoer van `usbipd state` (JSON) ontleden.
pub fn parse_state(json: &str) -> Vec<UsbipdEntry> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let mut out = Vec::new();
    for d in v["Devices"].as_array().into_iter().flatten() {
        let inst = d["InstanceId"].as_str().unwrap_or_default().to_ascii_uppercase();
        let hex = |key: &str| {
            inst.find(key)
                .and_then(|i| inst.get(i + key.len()..i + key.len() + 4))
                .and_then(|h| u16::from_str_radix(h, 16).ok())
        };
        let (Some(vid), Some(pid)) = (hex("VID_"), hex("PID_")) else { continue };
        out.push(UsbipdEntry {
            busid: d["BusId"].as_str().map(str::to_string),
            vendor_id: vid,
            product_id: pid,
            description: d["Description"].as_str().unwrap_or_default().to_string(),
            shared: !d["PersistedGuid"].is_null(),
            attached: !d["ClientIPAddress"].is_null(),
        });
    }
    out
}

/// Pad van usbipd.exe (installatie van usbipd-win).
pub fn usbipd_exe() -> std::path::PathBuf {
    let pf = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Program Files".into());
    pf.join("usbipd-win").join("usbipd.exe")
}

pub fn usbipd_installed() -> bool {
    usbipd_exe().exists()
}

/// Draait de dienst (luistert hij op 3240)?
pub fn usbipd_running() -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], USBIPD_PORT).into(), Duration::from_millis(300)).is_ok()
}

/// Huidige toestand van alle apparaten volgens usbipd-win.
pub fn usbipd_state() -> Vec<UsbipdEntry> {
    let out = crate::qemu::background_cmd(usbipd_exe()).arg("state").output();
    match out {
        Ok(o) if o.status.success() => parse_state(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

/// Script (met beheerdersrechten) dat een apparaat mag laten uitlenen zonder
/// het vooraf te delen: een AutoBind-regel per VID:PID (blijft bewaard, één
/// keer toestemming per soort apparaat).
pub const ALLOW_SCRIPT: &str = r#"param([string]$Usbipd, [string]$HardwareId)
$ErrorActionPreference = 'Stop'
& $Usbipd policy add --effect Allow --operation AutoBind --hardware-id $HardwareId 2>&1 | Out-Null
exit 0
"#;

/// Busid van een apparaat dat uitgeleend kan worden; vraagt eenmalig
/// toestemming als het apparaat nog niet mag.
pub fn prepare_windows(dev: &crate::vm::UsbDevice) -> Result<String> {
    let addr = format!("127.0.0.1:{USBIPD_PORT}");
    let find = || -> Option<String> {
        list_devices(&addr).ok()?.into_iter().find(|d| d.vendor_id == dev.vendor_id && d.product_id == dev.product_id).map(|d| d.busid)
    };
    if let Some(b) = find() {
        return Ok(b);
    }
    if !usbipd_installed() {
        return Err(Error::Invalid("de USB-dienst (usbipd-win) is niet geïnstalleerd. Kies Instellingen > Computer klaarzetten.".into()));
    }
    let present = usbipd_state().into_iter().any(|e| e.vendor_id == dev.vendor_id && e.product_id == dev.product_id && e.busid.is_some());
    if !present {
        return Err(Error::Invalid(format!("{} is niet aangesloten", dev.name)));
    }
    let hwid = format!("{:04x}:{:04x}", dev.vendor_id, dev.product_id);
    crate::hostsetup::run_script_elevated(
        crate::host::HostOs::Windows,
        "yorvm-usb.ps1",
        ALLOW_SCRIPT,
        &["-Usbipd".into(), usbipd_exe().display().to_string(), "-HardwareId".into(), hwid],
    )?;
    find().ok_or_else(|| Error::Invalid(format!("{} kon niet gedeeld worden", dev.name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_roundtrip() {
        let d = UsbipDevice {
            busid: "1-4".into(), busnum: 1, devnum: 4, speed: 3, vendor_id: 0x046d, product_id: 0xc52b,
            bcd_device: 0x1201, class: 0, subclass: 0, protocol: 0, config_value: 1, num_configs: 1, num_interfaces: 2,
        };
        assert_eq!(UsbipDevice::parse(&d.serialize()).unwrap(), d);
        assert_eq!(d.devid(), 0x0001_0004);
    }

    #[test]
    fn submit_layout() {
        let m = cmd_submit(7, 0x10004, true, 0x81, 8, 10, [0; 8], &[], &[]);
        assert_eq!(m.len(), 48);
        assert_eq!(be32(&m[0..]), CMD_SUBMIT);
        assert_eq!(be32(&m[12..]), DIR_IN);
        assert_eq!(be32(&m[16..]), 1, "endpointnummer zonder richtingsbit");
        assert_eq!(be32(&m[20..]), URB_DIR_IN);
        assert_eq!(be32(&m[36..]), 10, "interval > 0: usbipd-win ziet dit als interrupt");
        let o = cmd_submit(8, 1, false, 0x02, 3, 0, [0; 8], b"abc", &[]);
        assert_eq!(o.len(), 51);
        assert_eq!(&o[48..], b"abc");
        let iso = cmd_submit(9, 1, true, 0x83, 384, 1, [0; 8], &[], &[192, 192]);
        assert_eq!(iso.len(), 48 + 32);
        assert_eq!(be32(&iso[32..]), 2);
        assert_eq!(be32(&iso[48 + 16..]), 192, "offset tweede pakket");
        assert_eq!(cmd_unlink(3, 1, 2).len(), 48);
    }

    #[test]
    fn errno_mapping() {
        assert_eq!(errno_to_status(0), redir::ST_SUCCESS);
        assert_eq!(errno_to_status(-32), redir::ST_STALL);
        assert_eq!(errno_to_status(-104), redir::ST_CANCELLED);
        assert_eq!(errno_to_status(-110), redir::ST_TIMEOUT);
        assert_eq!(errno_to_status(-71), redir::ST_IOERROR);
    }

    #[test]
    fn config_parse() {
        // Configuratie met 1 HID-interface (int-in 0x81) en alt 1 met iso 0x83.
        let cfg = [
            9, 2, 41, 0, 2, 1, 0, 0xa0, 50, // config
            9, 4, 0, 0, 1, 3, 1, 1, 0, // interface 0 alt 0 (HID)
            9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0, // HID-descriptor
            7, 5, 0x81, 3, 8, 0, 10, // ep 0x81 int
            9, 4, 1, 1, 1, 1, 2, 0, 0, // interface 1 alt 1 (audio)
            7, 5, 0x83, 1, 0xc0, 0x08, 1, // ep 0x83 iso, mps 192 + 1 extra
        ];
        let c = Config::parse(&cfg).unwrap();
        assert_eq!(c.value, 1);
        assert_eq!(c.interfaces(), vec![0, 1]);
        assert_eq!(c.alt(0, 0).unwrap().endpoints[0].address, 0x81);
        let iso = &c.alt(1, 1).unwrap().endpoints[0];
        assert_eq!(iso.bytes_per_packet(), 384);
        assert_eq!(ep_index(0x81), 17);
        assert_eq!(ep_index(0x02), 2);
    }

    #[test]
    fn state_json() {
        let j = r#"{"Devices":[
            {"BusId":"2-1","ClientIPAddress":null,"Description":"USB-invoerapparaat","InstanceId":"USB\\VID_046D&PID_C52B\\5&2B","IsForced":false,"PersistedGuid":null,"StubInstanceId":null},
            {"BusId":null,"ClientIPAddress":"127.0.0.1","Description":"Stick","InstanceId":"USB\\VID_0781&PID_5581\\4C53","IsForced":false,"PersistedGuid":"5f0f0b39-5c6b-4a6e-9d4c-1a9a1d1c2b3a","StubInstanceId":null}
        ]}"#;
        let s = parse_state(j);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].vendor_id, s[0].product_id, s[0].shared, s[0].busid.as_deref()), (0x046d, 0xc52b, false, Some("2-1")));
        assert!(s[1].shared && s[1].attached && s[1].busid.is_none());
    }
}
