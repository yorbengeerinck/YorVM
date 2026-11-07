//! yorvm-wifibridge: bridged netwerk via wifi (Linux).
//!
//!   yorvm-wifibridge --iface wlan0 --switch 127.0.0.1:PORT
//!   yorvm-wifibridge --version
//!
//! Verbindt een virtuele switch van YorVM met een wifi-kaart, met
//! MAC-vertaling (zie yorvm_core::macnat). Heeft alleen CAP_NET_RAW nodig (geen
//! root): de systeeminstelling van YorVM geeft die eenmalig aan dit programma.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let (Some(iface), Some(switch)) = (opt("--iface"), opt("--switch")) else {
        eprintln!("gebruik: yorvm-wifibridge --iface <wifi-kaart> --switch <adres:poort>");
        std::process::exit(2);
    };
    if let Err(e) = run(&iface, &switch) {
        eprintln!("yorvm-wifibridge: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_iface: &str, _switch: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("alleen nodig op Linux"))
}

#[cfg(target_os = "linux")]
fn run(iface: &str, switch: &str) -> std::io::Result<()> {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};
    use yorvm_core::macnat::MacNat;

    let mac_text = std::fs::read_to_string(format!("/sys/class/net/{iface}/address"))?;
    let mut host_mac = [0u8; 6];
    for (i, part) in mac_text.trim().split(':').enumerate().take(6) {
        host_mac[i] = u8::from_str_radix(part, 16).map_err(std::io::Error::other)?;
    }
    let raw = raw::Socket::open(iface)?;
    let nat = Arc::new(Mutex::new(MacNat::new(host_mac)));
    let mut sw_in = std::net::TcpStream::connect(switch)?;
    let mut sw_out = sw_in.try_clone()?;
    let _ = sw_in.set_nodelay(true);

    // wifi -> switch
    let (raw2, nat2) = (raw.clone(), nat.clone());
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65_536];
        while let Ok(n) = raw2.recv(&mut buf) {
            let Some(n) = n else { continue }; // eigen (uitgaande) frames
            let f = &mut buf[..n];
            let ok = nat2.lock().unwrap().incoming(f);
            if std::env::var_os("YORVM_DEBUG").is_some() {
                eprintln!("in  {n:5} {:02x?} -> {ok}", &f[..14]);
            }
            if ok {
                let mut msg = (n as u32).to_be_bytes().to_vec();
                msg.extend_from_slice(f);
                if sw_out.write_all(&msg).is_err() {
                    break;
                }
            }
        }
        std::process::exit(0);
    });

    // switch -> wifi
    let mut len = [0u8; 4];
    let mut buf = vec![0u8; 65_536];
    while sw_in.read_exact(&mut len).is_ok() {
        let n = u32::from_be_bytes(len) as usize;
        if n > buf.len() {
            break;
        }
        sw_in.read_exact(&mut buf[..n])?;
        let f = &mut buf[..n];
        let ok = nat.lock().unwrap().outgoing(f);
        if std::env::var_os("YORVM_DEBUG").is_some() {
            eprintln!("out {n:5} {:02x?} -> {ok}", &f[..14]);
        }
        if ok {
            let _ = raw.send(f);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod raw {
    use std::io;
    use std::sync::Arc;

    /// AF_PACKET-socket op één netwerkkaart (alle protocollen).
    #[derive(Clone)]
    pub struct Socket {
        fd: Arc<Fd>,
        ifindex: i32,
    }

    struct Fd(i32);
    impl Drop for Fd {
        fn drop(&mut self) {
            unsafe { libc::close(self.0) };
        }
    }

    impl Socket {
        pub fn open(iface: &str) -> io::Result<Socket> {
            let name = std::ffi::CString::new(iface).map_err(io::Error::other)?;
            let ifindex = unsafe { libc::if_nametoindex(name.as_ptr()) } as i32;
            if ifindex == 0 {
                return Err(io::Error::other(format!("netwerkkaart {iface} niet gevonden")));
            }
            let proto = (libc::ETH_P_ALL as u16).to_be() as i32;
            let fd = unsafe { libc::socket(libc::AF_PACKET, libc::SOCK_RAW, proto) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = Fd(fd);
            let mut sll: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
            sll.sll_family = libc::AF_PACKET as u16;
            sll.sll_protocol = proto as u16;
            sll.sll_ifindex = ifindex;
            let r = unsafe {
                libc::bind(fd.0, &sll as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_ll>() as u32)
            };
            if r < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Socket { fd: Arc::new(fd), ifindex })
        }

        /// Ontvang een frame; `None` voor frames die deze computer zelf verstuurde.
        pub fn recv(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
            let mut sll: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of::<libc::sockaddr_ll>() as u32;
            let n = unsafe {
                libc::recvfrom(self.fd.0, buf.as_mut_ptr() as *mut _, buf.len(), 0, &mut sll as *mut _ as *mut libc::sockaddr, &mut len)
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok((sll.sll_pkttype != libc::PACKET_OUTGOING).then_some(n as usize))
        }

        pub fn send(&self, frame: &[u8]) -> io::Result<()> {
            let mut sll: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
            sll.sll_family = libc::AF_PACKET as u16;
            sll.sll_ifindex = self.ifindex;
            sll.sll_halen = 6;
            sll.sll_addr[..6].copy_from_slice(&frame[..6]);
            let n = unsafe {
                libc::sendto(
                    self.fd.0, frame.as_ptr() as *const _, frame.len(), 0,
                    &sll as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_ll>() as u32,
                )
            };
            if n < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
        }
    }
}
