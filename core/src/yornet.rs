//! YorNet: eigen virtuele netwerken, zoals de vmnet-netwerken van VMware
//! Workstation Pro (Virtual Network Editor), maar zonder admin-rechten en op
//! elk besturingssysteem.
//!
//! Hoe het werkt:
//! - Elke YorNet is een virtuele **switch** in YorVM zelf: een TCP-poort op
//!   127.0.0.1 waar VM's (QEMU `-netdev stream`) op aansluiten. De switch leert
//!   MAC-adressen en stuurt ethernetframes door, net als een echte switch.
//! - Bij de types NAT en host-only hangt er ook een **router** aan de switch:
//!   een QEMU-proces zonder VM (`-machine none`) met alleen een user-netwerk.
//!   Die levert DHCP, DNS, NAT naar internet en port forwarding voor het hele
//!   netwerk. Zo delen alle VM's één subnet en zien ze elkaar.
//!
//! | Type      | VM's onderling | DHCP | Internet | Host → VM          |
//! |-----------|----------------|------|----------|--------------------|
//! | NAT       | ja             | ja   | ja       | via port forwarding|
//! | Host-only | ja             | ja   | nee      | via port forwarding|
//! | Segment   | ja             | nee  | nee      | nee (zoals een LAN-segment) |

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::host::HostInfo;
use crate::qemu::{background_cmd, QemuLocator};
use crate::vm::{Arch, Protocol};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum YorNetKind {
    /// VM's delen een subnet en kunnen samen naar internet (VMware: NAT / vmnet8).
    Nat,
    /// VM's delen een subnet met DHCP, maar zonder internet (VMware: host-only / vmnet1).
    HostOnly,
    /// Alleen een switch: geen DHCP, geen internet (VMware: LAN-segment).
    Segment,
}

/// Port forwarding op netwerkniveau: hostpoort -> IP:poort van een VM in de YorNet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YorNetForward {
    pub protocol: Protocol,
    pub host_port: u16,
    pub guest_ip: Ipv4Addr,
    pub guest_port: u16,
    #[serde(default)]
    pub expose_to_lan: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct YorNet {
    /// Vaste id, b.v. "yornet8". Wordt in de VM-config gebruikt.
    pub id: String,
    pub name: String,
    pub kind: YorNetKind,
    /// Netwerkadres, b.v. 10.77.8.0
    pub subnet: Ipv4Addr,
    /// Prefixlengte (16 t/m 28), b.v. 24 voor 255.255.255.0
    pub prefix: u8,
    #[serde(default)]
    pub forwards: Vec<YorNetForward>,
    /// Bandbreedte per VM in kbit/s (0 = onbeperkt). Om trage verbindingen te testen.
    #[serde(default)]
    pub bandwidth_kbps: u32,
    /// Percentage pakketten dat willekeurig verloren gaat (0-100).
    #[serde(default)]
    pub packet_loss_pct: f32,
}

impl YorNet {
    fn host_part(&self, n: u32) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.subnet) + n)
    }

    fn hosts(&self) -> u32 {
        (1u32 << (32 - self.prefix as u32)) - 2
    }

    /// Router/gateway van het netwerk (zoals bij VMware: .2).
    pub fn gateway(&self) -> Ipv4Addr {
        self.host_part(2)
    }

    pub fn dns(&self) -> Ipv4Addr {
        self.host_part(3)
    }

    /// Eerste adres dat DHCP uitdeelt (de bovenste helft, zoals VMware).
    pub fn dhcp_start(&self) -> Ipv4Addr {
        self.host_part((self.hosts() / 2).max(16))
    }

    pub fn netmask(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::MAX << (32 - self.prefix as u32))
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        u32::from(ip) & u32::from(self.netmask()) == u32::from(self.subnet)
    }

    pub fn has_router(&self) -> bool {
        self.kind != YorNetKind::Segment
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("naam mag niet leeg zijn".into());
        }
        if !(16..=28).contains(&self.prefix) {
            return Err("subnetmasker moet tussen /16 en /28 liggen".into());
        }
        if u32::from(self.subnet) & !u32::from(self.netmask()) != 0 {
            return Err(format!("{} is geen netwerkadres voor /{} (b.v. 10.77.8.0)", self.subnet, self.prefix));
        }
        if !self.subnet.is_private() {
            return Err("gebruik een privé-adresbereik (10.x, 172.16-31.x of 192.168.x)".into());
        }
        if !(0.0..=100.0).contains(&self.packet_loss_pct) {
            return Err("pakketverlies moet tussen 0 en 100% liggen".into());
        }
        if !self.forwards.is_empty() && !self.has_router() {
            return Err("port forwarding kan niet op een segment (geen router)".into());
        }
        let mut seen = std::collections::HashSet::new();
        for f in &self.forwards {
            if f.host_port == 0 || f.guest_port == 0 {
                return Err("poortnummers moeten tussen 1 en 65535 liggen".into());
            }
            if !self.contains(f.guest_ip) {
                return Err(format!("{} ligt niet in {}/{}", f.guest_ip, self.subnet, self.prefix));
            }
            if !seen.insert((f.protocol, f.host_port)) {
                return Err(format!("hostpoort {} wordt dubbel gebruikt", f.host_port));
            }
        }
        Ok(())
    }

    /// Argumenten voor de router-QEMU (zonder VM). `switch_port` = poort van de switch.
    pub fn router_args(&self, switch_port: u16, data_dir: Option<&Path>) -> Vec<String> {
        let mut user = format!(
            "user,id=uplink,net={}/{},host={},dns={},dhcpstart={},restrict={}",
            self.subnet,
            self.prefix,
            self.gateway(),
            self.dns(),
            self.dhcp_start(),
            if self.kind == YorNetKind::HostOnly { "on" } else { "off" }
        );
        for f in &self.forwards {
            let proto = match f.protocol { Protocol::Tcp => "tcp", Protocol::Udp => "udp" };
            let bind = if f.expose_to_lan { "" } else { "127.0.0.1" };
            user.push_str(&format!(",hostfwd={proto}:{bind}:{}-{}:{}", f.host_port, f.guest_ip, f.guest_port));
        }
        let mut a: Vec<String> = Vec::new();
        if let Some(d) = data_dir {
            a.extend(["-L".into(), d.display().to_string()]);
        }
        a.extend(
            [
                "-name", &format!("YorNet {}", self.id),
                "-machine", "none", "-nodefaults", "-display", "none",
                "-netdev", &user,
                "-netdev", &format!("stream,id=switch,server=off,addr.type=inet,addr.host=127.0.0.1,addr.port={switch_port}"),
                "-netdev", "hubport,id=hp0,hubid=0,netdev=uplink",
                "-netdev", "hubport,id=hp1,hubid=0,netdev=switch",
            ]
            .map(String::from),
        );
        a
    }
}

/// Opslag van alle YorNets (`yornets.json` naast de VM's).
pub struct YorNetStore {
    file: PathBuf,
}

impl YorNetStore {
    pub fn at(dir: &Path) -> Self {
        YorNetStore { file: dir.join("yornets.json") }
    }

    /// Standaardnetwerken bij de eerste start, met dezelfde nummers als VMware.
    pub fn defaults() -> Vec<YorNet> {
        vec![
            YorNet {
                id: "yornet1".into(), name: "YorNet1 (host-only)".into(), kind: YorNetKind::HostOnly,
                subnet: Ipv4Addr::new(10, 77, 1, 0), prefix: 24, forwards: vec![], bandwidth_kbps: 0, packet_loss_pct: 0.0,
            },
            YorNet {
                id: "yornet8".into(), name: "YorNet8 (NAT)".into(), kind: YorNetKind::Nat,
                subnet: Ipv4Addr::new(10, 77, 8, 0), prefix: 24, forwards: vec![], bandwidth_kbps: 0, packet_loss_pct: 0.0,
            },
        ]
    }

    pub fn list(&self) -> Result<Vec<YorNet>> {
        match std::fs::read_to_string(&self.file) {
            Ok(s) => Ok(serde_json::from_str(&s)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::defaults()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn get(&self, id: &str) -> Result<YorNet> {
        self.list()?.into_iter().find(|n| n.id == id).ok_or_else(|| Error::NotFound(format!("netwerk {id}")))
    }

    fn write(&self, nets: &[YorNet]) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for n in nets {
            n.validate().map_err(|e| Error::Invalid(format!("{}: {e}", n.name)))?;
            if !seen.insert(n.id.clone()) {
                return Err(Error::Invalid(format!("dubbele id {}", n.id)));
            }
        }
        for (i, a) in nets.iter().enumerate() {
            for b in &nets[i + 1..] {
                if a.contains(b.subnet) || b.contains(a.subnet) {
                    return Err(Error::Invalid(format!("{} en {} overlappen", a.name, b.name)));
                }
            }
        }
        std::fs::write(&self.file, serde_json::to_string_pretty(nets)?)?;
        Ok(())
    }

    /// Nieuw netwerk met het eerste vrije nummer (yornet0..yornet19), subnet 10.77.N.0/24.
    pub fn create(&self, kind: YorNetKind, name: Option<String>) -> Result<YorNet> {
        let mut nets = self.list()?;
        let n = (0..20u8)
            .find(|n| {
                let id = format!("yornet{n}");
                let sub = Ipv4Addr::new(10, 77, *n, 0);
                !nets.iter().any(|x| x.id == id || x.contains(sub))
            })
            .ok_or_else(|| Error::Invalid("maximaal 20 netwerken".into()))?;
        let label = match kind { YorNetKind::Nat => "NAT", YorNetKind::HostOnly => "host-only", YorNetKind::Segment => "segment" };
        let net = YorNet {
            id: format!("yornet{n}"),
            name: name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("YorNet{n} ({label})")),
            kind,
            subnet: Ipv4Addr::new(10, 77, n, 0),
            prefix: 24,
            forwards: vec![],
            bandwidth_kbps: 0,
            packet_loss_pct: 0.0,
        };
        nets.push(net.clone());
        self.write(&nets)?;
        Ok(net)
    }

    pub fn update(&self, net: &YorNet) -> Result<()> {
        let mut nets = self.list()?;
        let slot = nets.iter_mut().find(|n| n.id == net.id).ok_or_else(|| Error::NotFound(net.id.clone()))?;
        *slot = net.clone();
        self.write(&nets)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let mut nets = self.list()?;
        let before = nets.len();
        nets.retain(|n| n.id != id);
        if nets.len() == before {
            return Err(Error::NotFound(id.into()));
        }
        self.write(&nets)
    }

    /// Alles terug naar de standaard (zoals "Restore Defaults" bij VMware).
    pub fn reset(&self) -> Result<()> {
        self.write(&Self::defaults())
    }
}

// ---------------------------------------------------------------------------
// Virtuele switch
// ---------------------------------------------------------------------------

type Mac = [u8; 6];

/// Max. framegrootte (jumbo frames inbegrepen); groter = kapotte verbinding.
const MAX_FRAME: usize = 65_536;

#[derive(Default)]
struct SwitchState {
    ports: HashMap<u64, Arc<Mutex<TcpStream>>>,
    /// MAC -> poort (geleerd uit afzenders)
    macs: HashMap<Mac, u64>,
    /// MAC -> IPv4 (afgeluisterd uit DHCP en ARP), om in de app te tonen
    ips: HashMap<Mac, Ipv4Addr>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Shaping {
    bandwidth_kbps: u32,
    loss: f32,
}

/// Een draaiende virtuele switch.
pub struct Switch {
    port: u16,
    state: Arc<Mutex<SwitchState>>,
    shaping: Arc<Mutex<Shaping>>,
    stop: Arc<AtomicBool>,
}

impl Switch {
    pub fn start() -> Result<Switch> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let state = Arc::new(Mutex::new(SwitchState::default()));
        let shaping = Arc::new(Mutex::new(Shaping::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let next_id = Arc::new(AtomicU64::new(1));
        let (st, sh, sp) = (state.clone(), shaping.clone(), stop.clone());
        std::thread::Builder::new().name(format!("yornet-switch-{port}")).spawn(move || {
            for conn in listener.incoming() {
                if sp.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let _ = conn.set_nodelay(true);
                let id = next_id.fetch_add(1, Ordering::SeqCst);
                let Ok(writer) = conn.try_clone() else { continue };
                st.lock().unwrap().ports.insert(id, Arc::new(Mutex::new(writer)));
                let (st2, sh2) = (st.clone(), sh.clone());
                let _ = std::thread::Builder::new()
                    .name(format!("yornet-port-{id}"))
                    .spawn(move || port_loop(id, conn, st2, sh2));
            }
        })?;
        Ok(Switch { port, state, shaping, stop })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    fn set_shaping(&self, bandwidth_kbps: u32, loss_pct: f32) {
        *self.shaping.lock().unwrap() = Shaping { bandwidth_kbps, loss: loss_pct / 100.0 };
    }

    /// Aantal aangesloten poorten (VM's + router).
    pub fn connections(&self) -> usize {
        self.state.lock().unwrap().ports.len()
    }

    /// Bekende IP-adressen per MAC ("52:54:00:..").
    pub fn addresses(&self) -> HashMap<String, Ipv4Addr> {
        self.state.lock().unwrap().ips.iter().map(|(m, ip)| (fmt_mac(m), *ip)).collect()
    }
}

impl Drop for Switch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // accept() wakker maken
        for (_, p) in self.state.lock().unwrap().ports.drain() {
            let _ = p.lock().unwrap().shutdown(Shutdown::Both);
        }
    }
}

pub fn fmt_mac(m: &[u8]) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

fn read_frame(r: &mut impl Read, buf: &mut Vec<u8>) -> std::io::Result<()> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame te groot"));
    }
    buf.resize(n, 0);
    r.read_exact(buf)
}

/// Eenvoudige snelle pseudo-random (xorshift), genoeg voor pakketverlies.
fn rand01(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

fn port_loop(id: u64, mut conn: TcpStream, state: Arc<Mutex<SwitchState>>, shaping: Arc<Mutex<Shaping>>) {
    let mut buf = Vec::with_capacity(2048);
    let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ id ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let mut budget_until = Instant::now();
    while read_frame(&mut conn, &mut buf).is_ok() {
        if buf.len() < 14 {
            continue;
        }
        let shape = *shaping.lock().unwrap();
        if shape.loss > 0.0 && rand01(&mut seed) < shape.loss {
            continue;
        }
        if shape.bandwidth_kbps > 0 {
            // Tokenbucket light: elke frame "kost" zijn verzendtijd bij deze snelheid.
            let cost = Duration::from_secs_f64(buf.len() as f64 * 8.0 / (shape.bandwidth_kbps as f64 * 1000.0));
            let now = Instant::now();
            budget_until = budget_until.max(now) + cost;
            if budget_until > now + Duration::from_millis(5) {
                std::thread::sleep(budget_until - now);
            }
        }
        let dst: Mac = buf[0..6].try_into().unwrap();
        let src: Mac = buf[6..12].try_into().unwrap();
        let targets: Vec<Arc<Mutex<TcpStream>>> = {
            let mut s = state.lock().unwrap();
            if src[0] & 1 == 0 {
                s.macs.insert(src, id);
            }
            snoop(&buf, &mut s.ips);
            let unicast = dst[0] & 1 == 0;
            match s.macs.get(&dst) {
                Some(p) if unicast => {
                    if *p == id { vec![] } else { s.ports.get(p).cloned().into_iter().collect() }
                }
                _ => s.ports.iter().filter(|(k, _)| **k != id).map(|(_, v)| v.clone()).collect(),
            }
        };
        let mut msg = Vec::with_capacity(buf.len() + 4);
        msg.extend_from_slice(&(buf.len() as u32).to_be_bytes());
        msg.extend_from_slice(&buf);
        for t in targets {
            // Een trage of hangende ontvanger mag de rest niet blokkeren.
            if let Ok(mut w) = t.try_lock() {
                let _ = w.set_write_timeout(Some(Duration::from_millis(200)));
                let _ = w.write_all(&msg);
            }
        }
    }
    let mut s = state.lock().unwrap();
    s.ports.remove(&id);
    s.macs.retain(|_, p| *p != id);
}

/// Leer IP-adressen uit verkeer: DHCP ACK (adres van de client) en ARP.
fn snoop(f: &[u8], ips: &mut HashMap<Mac, Ipv4Addr>) {
    let ethertype = u16::from_be_bytes([f[12], f[13]]);
    let p = &f[14..];
    match ethertype {
        0x0806 if p.len() >= 28 => {
            // ARP: afzender-MAC + afzender-IP
            let mac: Mac = p[8..14].try_into().unwrap();
            let ip = Ipv4Addr::new(p[14], p[15], p[16], p[17]);
            if !ip.is_unspecified() && mac[0] & 1 == 0 {
                ips.insert(mac, ip);
            }
        }
        0x0800 if p.len() >= 20 && p[9] == 17 => {
            let ihl = ((p[0] & 0x0f) as usize) * 4;
            let udp = &p[ihl.min(p.len())..];
            if udp.len() >= 8 + 240 && u16::from_be_bytes([udp[0], udp[1]]) == 67 && u16::from_be_bytes([udp[2], udp[3]]) == 68 {
                let b = &udp[8..];
                let yiaddr = Ipv4Addr::new(b[16], b[17], b[18], b[19]);
                let chaddr: Mac = b[28..34].try_into().unwrap();
                // Optie 53 = 5 (ACK)?
                let mut opts = &b[240..];
                let mut is_ack = false;
                while opts.len() >= 2 && opts[0] != 255 {
                    if opts[0] == 0 {
                        opts = &opts[1..];
                        continue;
                    }
                    let l = opts[1] as usize;
                    if opts[0] == 53 && l >= 1 && opts.len() > 2 {
                        is_ack = opts[2] == 5;
                    }
                    opts = &opts[(2 + l).min(opts.len())..];
                }
                if is_ack && !yiaddr.is_unspecified() {
                    ips.insert(chaddr, yiaddr);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Beheer van draaiende netwerken
// ---------------------------------------------------------------------------

struct RunningNet {
    config: YorNet,
    switch: Switch,
    router: Option<Child>,
}

impl Drop for RunningNet {
    fn drop(&mut self) {
        if let Some(r) = &mut self.router {
            let _ = r.kill();
            let _ = r.wait();
        }
    }
}

/// Houdt switches en routers bij zolang YorVM draait.
#[derive(Default)]
pub struct YorNetManager {
    nets: Mutex<HashMap<String, RunningNet>>,
    /// Bridged via wifi (Linux): per wifi-kaart een switch + wifi-bridge.
    wifi: Mutex<HashMap<String, (Switch, Child)>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct YorNetStatus {
    pub id: String,
    pub running: bool,
    pub router: bool,
    pub connections: usize,
    /// MAC -> IP van bekende apparaten op dit netwerk
    pub addresses: HashMap<String, Ipv4Addr>,
}

impl YorNetManager {
    /// Zorg dat het netwerk draait (en de router de huidige instellingen heeft).
    /// Geeft de poort van de switch terug.
    pub fn ensure(&self, net: &YorNet, loc: &QemuLocator, host: &HostInfo) -> Result<u16> {
        net.validate().map_err(Error::Invalid)?;
        let mut nets = self.nets.lock().unwrap();
        if let Some(r) = nets.get_mut(&net.id) {
            let router_alive = r.router.as_mut().is_none_or(|c| matches!(c.try_wait(), Ok(None)));
            if r.config == *net && router_alive {
                return Ok(r.switch.port());
            }
            // Instellingen gewijzigd of router gestopt: router opnieuw, switch blijft
            // (zo blijven draaiende VM's verbonden).
            if let Some(mut c) = r.router.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            r.switch.set_shaping(net.bandwidth_kbps, net.packet_loss_pct);
            r.router = if net.has_router() { Some(spawn_router(net, r.switch.port(), loc, host)?) } else { None };
            r.config = net.clone();
            return Ok(r.switch.port());
        }
        let switch = Switch::start()?;
        switch.set_shaping(net.bandwidth_kbps, net.packet_loss_pct);
        let router = if net.has_router() { Some(spawn_router(net, switch.port(), loc, host)?) } else { None };
        let port = switch.port();
        nets.insert(net.id.clone(), RunningNet { config: net.clone(), switch, router });
        Ok(port)
    }

    /// Pas instellingen toe op een draaiend netwerk (doet niets als het niet draait).
    pub fn apply(&self, net: &YorNet, loc: &QemuLocator, host: &HostInfo) -> Result<()> {
        let running = self.nets.lock().unwrap().contains_key(&net.id);
        if running {
            self.ensure(net, loc, host)?;
        }
        Ok(())
    }

    pub fn stop(&self, id: &str) {
        self.nets.lock().unwrap().remove(id);
    }

    pub fn stop_all(&self) {
        self.nets.lock().unwrap().clear();
        for (_, (_, mut c)) in self.wifi.lock().unwrap().drain() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Bridged via wifi (Linux): switch + yorvm-wifibridge voor deze wifi-kaart.
    /// Geeft de poort van de switch terug (de VM hangt daaraan, net als bij YorNet).
    pub fn ensure_wifi(&self, iface: &str) -> Result<u16> {
        let mut map = self.wifi.lock().unwrap();
        if let Some((sw, child)) = map.get_mut(iface)
            && matches!(child.try_wait(), Ok(None)) {
                return Ok(sw.port());
            }
        let sw = Switch::start()?;
        let mut child = background_cmd(crate::hostsetup::wifibridge_path())
            .args(["--iface", iface, "--switch", &format!("127.0.0.1:{}", sw.port())])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        crate::qemu::contain(&child);
        std::thread::sleep(Duration::from_millis(300));
        if let Ok(Some(st)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            return Err(Error::Qemu(format!("wifi-bridge stopte ({st}): {}", err.trim())));
        }
        if let Some(mut e) = child.stderr.take() {
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut e, &mut std::io::sink());
            });
        }
        let port = sw.port();
        map.insert(iface.to_string(), (sw, child));
        Ok(port)
    }

    pub fn status(&self, id: &str) -> YorNetStatus {
        let nets = self.nets.lock().unwrap();
        match nets.get(id) {
            Some(r) => YorNetStatus {
                id: id.into(),
                running: true,
                router: r.router.is_some(),
                connections: r.switch.connections(),
                addresses: r.switch.addresses(),
            },
            None => YorNetStatus { id: id.into(), running: false, router: false, connections: 0, addresses: HashMap::new() },
        }
    }
}

fn spawn_router(net: &YorNet, switch_port: u16, loc: &QemuLocator, host: &HostInfo) -> Result<Child> {
    // Elke QEMU-systeembinary kan router zijn; liefst die van de eigen architectuur.
    let mut arches = vec![Arch::X86_64, Arch::Aarch64, Arch::Riscv64];
    if let Some(a) = host.arch {
        arches.retain(|x| *x != a);
        arches.insert(0, a);
    }
    let bin = arches
        .into_iter()
        .find_map(|a| loc.system(a).ok())
        .ok_or_else(|| Error::QemuNotFound("qemu-system-*".into()))?;
    let args = net.router_args(switch_port, loc.data_dir().as_deref());
    let mut child = background_cmd(&bin)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    crate::qemu::contain(&child);
    // Even wachten: stopt de router meteen (b.v. hostpoort bezet), dan een duidelijke fout.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(400) {
        if let Ok(Some(st)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            return Err(Error::Qemu(format!("router van {} stopte ({st}): {}", net.name, err.trim())));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Uitvoer blijven lezen zodat de pipe nooit volloopt.
    if let Some(mut e) = child.stderr.take() {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        });
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(dst: Mac, src: Mac, payload: &[u8]) -> Vec<u8> {
        let mut f = dst.to_vec();
        f.extend_from_slice(&src);
        f.extend_from_slice(&[0x88, 0xb5]); // experimenteel ethertype
        f.extend_from_slice(payload);
        f
    }

    fn send(s: &mut TcpStream, f: &[u8]) {
        s.write_all(&(f.len() as u32).to_be_bytes()).unwrap();
        s.write_all(f).unwrap();
    }

    fn recv(s: &mut TcpStream) -> Option<Vec<u8>> {
        s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let mut b = Vec::new();
        read_frame(s, &mut b).ok().map(|_| b)
    }

    #[test]
    fn switch_floods_learns_and_forwards_unicast() {
        let sw = Switch::start().unwrap();
        let mut a = TcpStream::connect(("127.0.0.1", sw.port())).unwrap();
        let mut b = TcpStream::connect(("127.0.0.1", sw.port())).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", sw.port())).unwrap();
        let start = Instant::now();
        while sw.connections() < 3 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let (ma, mb) = ([0x52, 0x54, 0, 0, 0, 0xa], [0x52, 0x54, 0, 0, 0, 0xb]);
        // Broadcast van A komt bij B en C.
        send(&mut a, &frame([0xff; 6], ma, b"hallo"));
        assert!(recv(&mut b).unwrap().ends_with(b"hallo"));
        assert!(recv(&mut c).unwrap().ends_with(b"hallo"));
        // B antwoordt; de switch kent A nu, dus alleen A krijgt het.
        send(&mut b, &frame(ma, mb, b"terug"));
        assert!(recv(&mut a).unwrap().ends_with(b"terug"));
        assert!(recv(&mut c).is_none());
        // ARP van B: IP wordt geleerd.
        let mut arp = vec![0, 1, 8, 0, 6, 4, 0, 1];
        arp.extend_from_slice(&mb);
        arp.extend_from_slice(&[10, 77, 9, 50]);
        arp.extend_from_slice(&[0; 10]);
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&mb);
        f.extend_from_slice(&[0x08, 0x06]);
        f.extend_from_slice(&arp);
        send(&mut b, &f);
        recv(&mut a);
        assert_eq!(sw.addresses().get("52:54:00:00:00:0b"), Some(&Ipv4Addr::new(10, 77, 9, 50)));
    }

    #[test]
    fn packet_loss_drops_everything_at_100_percent() {
        let sw = Switch::start().unwrap();
        sw.set_shaping(0, 100.0);
        let mut a = TcpStream::connect(("127.0.0.1", sw.port())).unwrap();
        let mut b = TcpStream::connect(("127.0.0.1", sw.port())).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        send(&mut a, &frame([0xff; 6], [0x52, 0x54, 0, 0, 0, 1], b"x"));
        assert!(recv(&mut b).is_none());
    }

    #[test]
    fn validation_and_addresses() {
        let n = &YorNetStore::defaults()[1];
        assert_eq!(n.gateway(), Ipv4Addr::new(10, 77, 8, 2));
        assert_eq!(n.dhcp_start(), Ipv4Addr::new(10, 77, 8, 127));
        assert_eq!(n.netmask(), Ipv4Addr::new(255, 255, 255, 0));
        n.validate().unwrap();
        let mut bad = n.clone();
        bad.subnet = Ipv4Addr::new(10, 77, 8, 5);
        assert!(bad.validate().is_err());
        bad.subnet = Ipv4Addr::new(8, 8, 8, 0);
        assert!(bad.validate().is_err());
        let mut fw = n.clone();
        fw.forwards.push(YorNetForward { protocol: Protocol::Tcp, host_port: 8080, guest_ip: Ipv4Addr::new(10, 77, 8, 130), guest_port: 80, expose_to_lan: false });
        fw.validate().unwrap();
        let a = fw.router_args(4000, None).join(" ");
        assert!(a.contains("net=10.77.8.0/24,host=10.77.8.2"));
        assert!(a.contains("restrict=off,hostfwd=tcp:127.0.0.1:8080-10.77.8.130:80"));
        assert!(a.contains("addr.port=4000"));
    }

    #[test]
    fn store_create_update_delete() {
        let dir = tempfile::tempdir().unwrap();
        let st = YorNetStore::at(dir.path());
        assert_eq!(st.list().unwrap().len(), 2);
        let n = st.create(YorNetKind::Segment, None).unwrap();
        assert_eq!(n.id, "yornet0");
        let n2 = st.create(YorNetKind::Nat, Some("Lab".into())).unwrap();
        assert_eq!((n2.id.as_str(), n2.subnet), ("yornet2", Ipv4Addr::new(10, 77, 2, 0)));
        let mut overlap = n2.clone();
        overlap.subnet = Ipv4Addr::new(10, 77, 8, 0);
        assert!(st.update(&overlap).is_err());
        st.delete("yornet0").unwrap();
        assert_eq!(st.list().unwrap().len(), 3);
        st.reset().unwrap();
        assert_eq!(st.list().unwrap().len(), 2);
    }
}
