//! MAC translation for bridged networking over **wifi** (Linux).
//!
//! A wifi card in client mode may only send frames with its own MAC address;
//! the access point drops others. A normal Linux bridge therefore does not work
//! over wifi. VMware solves that with MAC translation, and YorVM does the same
//! (IPv4 only, like VMware):
//!
//! **Outgoing** (VM → wifi): the source MAC becomes the MAC of the wifi card; in
//! ARP too. DHCP requests get the broadcast flag, so the answer comes back via the
//! wifi card; the DHCP field `chaddr` stays the MAC of the VM, so every VM gets
//! its own address from your router.
//!
//! **Incoming** (wifi → VM): back to the right VM by IP address (learned
//! from outgoing traffic); DHCP answers by transaction id. IPv6 is not passed on
//! (the neighbour protocols contain MAC addresses; the VM uses IPv4).

use std::collections::HashMap;
use std::net::Ipv4Addr;

pub type Mac = [u8; 6];

const ETH_IPV4: u16 = 0x0800;
const ETH_ARP: u16 = 0x0806;

#[derive(Debug, Default)]
pub struct MacNat {
    pub host_mac: Mac,
    /// IP of a VM -> MAC of that VM
    ips: HashMap<Ipv4Addr, Mac>,
    /// DHCP transaction -> MAC of the VM that asked
    dhcp: HashMap<u32, Mac>,
}

fn ethertype(f: &[u8]) -> u16 {
    u16::from_be_bytes([f[12], f[13]])
}

fn is_unicast(m: &[u8]) -> bool {
    m[0] & 1 == 0
}

/// Position of the UDP header in an IPv4 frame, with (source port, destination port).
fn udp(f: &[u8]) -> Option<(usize, u16, u16)> {
    if f.len() < 14 + 20 || ethertype(f) != ETH_IPV4 || f[14 + 9] != 17 {
        return None;
    }
    let ihl = ((f[14] & 0x0f) as usize) * 4;
    let u = 14 + ihl;
    if f.len() < u + 8 {
        return None;
    }
    Some((u, u16::from_be_bytes([f[u], f[u + 1]]), u16::from_be_bytes([f[u + 2], f[u + 3]])))
}

impl MacNat {
    pub fn new(host_mac: Mac) -> Self {
        MacNat { host_mac, ..Default::default() }
    }

    /// Known VMs: IP -> MAC (for tests and display).
    pub fn known(&self) -> &HashMap<Ipv4Addr, Mac> {
        &self.ips
    }

    /// Frame from a VM to the wifi network. `false` = do not send.
    pub fn outgoing(&mut self, f: &mut [u8]) -> bool {
        if f.len() < 14 {
            return false;
        }
        let src: Mac = f[6..12].try_into().unwrap();
        if !is_unicast(&src) || src == self.host_mac {
            return false;
        }
        match ethertype(f) {
            ETH_ARP if f.len() >= 14 + 28 => {
                let a = &mut f[14..];
                let sender_ip = Ipv4Addr::new(a[14], a[15], a[16], a[17]);
                if !sender_ip.is_unspecified() {
                    self.ips.insert(sender_ip, src);
                }
                a[8..14].copy_from_slice(&self.host_mac);
            }
            ETH_IPV4 => {
                let ip_src = Ipv4Addr::new(f[26], f[27], f[28], f[29]);
                if !ip_src.is_unspecified() {
                    self.ips.insert(ip_src, src);
                }
                if let Some((u, 68, 67)) = udp(f) {
                    // DHCP: broadcast flag on (the answer then comes back as broadcast),
                    // UDP checksum 0 (= "none", allowed with IPv4).
                    let b = u + 8;
                    if f.len() >= b + 240 {
                        let xid = u32::from_be_bytes([f[b + 4], f[b + 5], f[b + 6], f[b + 7]]);
                        self.dhcp.insert(xid, src);
                        f[b + 10] |= 0x80;
                        f[u + 6] = 0;
                        f[u + 7] = 0;
                    }
                }
            }
            _ => return false, // no IPv6 or other protocols
        }
        f[6..12].copy_from_slice(&self.host_mac);
        true
    }

    /// Frame from the wifi network. `true` = pass on to the VMs (the destination MAC is
    /// then already translated to the right VM, or it is a broadcast).
    pub fn incoming(&mut self, f: &mut [u8]) -> bool {
        if f.len() < 14 {
            return false;
        }
        let dst: Mac = f[0..6].try_into().unwrap();
        // DHCP answer (broadcast because of our flag): only to the VM that asked.
        if let Some((u, 67, 68)) = udp(f) {
            let b = u + 8;
            if f.len() < b + 240 {
                return false;
            }
            let xid = u32::from_be_bytes([f[b + 4], f[b + 5], f[b + 6], f[b + 7]]);
            return match self.dhcp.get(&xid) {
                Some(vm) => {
                    let vm = *vm;
                    // Remember the learned address right away (ACK: yiaddr).
                    let yi = Ipv4Addr::new(f[b + 16], f[b + 17], f[b + 18], f[b + 19]);
                    if !yi.is_unspecified() {
                        self.ips.insert(yi, vm);
                    }
                    f[0..6].copy_from_slice(&vm);
                    true
                }
                None => false, // DHCP for the host itself
            };
        }
        if !is_unicast(&dst) {
            return true; // ARP requests, mDNS, ... to all VMs
        }
        if dst != self.host_mac {
            return false;
        }
        let target = match ethertype(f) {
            ETH_IPV4 if f.len() >= 34 => Ipv4Addr::new(f[30], f[31], f[32], f[33]),
            ETH_ARP if f.len() >= 14 + 28 => Ipv4Addr::new(f[14 + 24], f[14 + 25], f[14 + 26], f[14 + 27]),
            _ => return false,
        };
        let Some(vm) = self.ips.get(&target).copied() else { return false };
        f[0..6].copy_from_slice(&vm);
        if ethertype(f) == ETH_ARP {
            f[14 + 18..14 + 24].copy_from_slice(&vm);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: Mac = [0x02, 0, 0, 0, 0, 0x01];
    const VM: Mac = [0x52, 0x54, 0, 0, 0, 0x0a];
    const ROUTER: Mac = [0x02, 0, 0, 0, 0, 0xfe];

    fn arp(op: u16, sha: Mac, spa: [u8; 4], tha: Mac, tpa: [u8; 4], dst: Mac, src: Mac) -> Vec<u8> {
        let mut f = dst.to_vec();
        f.extend_from_slice(&src);
        f.extend_from_slice(&[0x08, 0x06, 0, 1, 8, 0, 6, 4]);
        f.extend_from_slice(&op.to_be_bytes());
        f.extend_from_slice(&sha);
        f.extend_from_slice(&spa);
        f.extend_from_slice(&tha);
        f.extend_from_slice(&tpa);
        f
    }

    fn dhcp(from_client: bool, xid: u32, chaddr: Mac, yiaddr: [u8; 4], dst: Mac, src: Mac) -> Vec<u8> {
        let mut f = dst.to_vec();
        f.extend_from_slice(&src);
        f.extend_from_slice(&[0x08, 0x00]);
        let mut ip = vec![0x45, 0, 0, 0, 0, 0, 0, 0, 64, 17, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        let (sp, dp) = if from_client { (68u16, 67u16) } else { (67, 68) };
        let mut udp = sp.to_be_bytes().to_vec();
        udp.extend_from_slice(&dp.to_be_bytes());
        udp.extend_from_slice(&[0, 0, 0xab, 0xcd]); // lengte (n.v.t.) + controlesom
        let mut b = vec![0u8; 240];
        b[0] = if from_client { 1 } else { 2 };
        b[4..8].copy_from_slice(&xid.to_be_bytes());
        b[16..20].copy_from_slice(&yiaddr);
        b[28..34].copy_from_slice(&chaddr);
        ip.extend_from_slice(&udp);
        ip.extend_from_slice(&b);
        f.extend_from_slice(&ip);
        f
    }

    #[test]
    fn dhcp_roundtrip_gives_the_vm_its_own_address() {
        let mut n = MacNat::new(HOST);
        let mut req = dhcp(true, 0x1234, VM, [0; 4], [0xff; 6], VM);
        assert!(n.outgoing(&mut req));
        assert_eq!(&req[6..12], &HOST, "source = wifi card");
        assert_eq!(&req[14 + 20 + 8 + 28..14 + 20 + 8 + 34], &VM, "chaddr stays the VM");
        assert_eq!(req[14 + 20 + 8 + 10] & 0x80, 0x80, "broadcast flag");
        assert_eq!(&req[14 + 20 + 6..14 + 20 + 8], &[0, 0], "UDP checksum off");
        // Answer from the router (broadcast) goes only to that VM.
        let mut ack = dhcp(false, 0x1234, VM, [192, 168, 1, 50], [0xff; 6], ROUTER);
        assert!(n.incoming(&mut ack));
        assert_eq!(&ack[0..6], &VM);
        assert_eq!(n.known().get(&Ipv4Addr::new(192, 168, 1, 50)), Some(&VM));
        // DHCP of the host itself (unknown xid) not to the VMs.
        let mut other = dhcp(false, 0x9999, HOST, [192, 168, 1, 7], [0xff; 6], ROUTER);
        assert!(!n.incoming(&mut other));
    }

    #[test]
    fn arp_and_ip_are_translated_both_ways() {
        let mut n = MacNat::new(HOST);
        // VM asks who the router is.
        let mut q = arp(1, VM, [192, 168, 1, 50], [0; 6], [192, 168, 1, 1], [0xff; 6], VM);
        assert!(n.outgoing(&mut q));
        assert_eq!(&q[6..12], &HOST);
        assert_eq!(&q[14 + 8..14 + 14], &HOST, "ARP sender = wifi card");
        // Router answers "the wifi card" for IP .50 -> to the VM.
        let mut r = arp(2, ROUTER, [192, 168, 1, 1], HOST, [192, 168, 1, 50], HOST, ROUTER);
        assert!(n.incoming(&mut r));
        assert_eq!(&r[0..6], &VM);
        assert_eq!(&r[14 + 18..14 + 24], &VM);
        // IP packet for .50 -> VM; for the host own IP -> not.
        let mut ip = dhcp(false, 1, [0; 6], [0; 4], HOST, ROUTER); // just an IPv4 frame
        ip[14 + 9] = 6; // TCP: not DHCP
        ip[30..34].copy_from_slice(&[192, 168, 1, 50]);
        assert!(n.incoming(&mut ip));
        assert_eq!(&ip[0..6], &VM);
        let mut mine = ip.clone();
        mine[0..6].copy_from_slice(&HOST);
        mine[30..34].copy_from_slice(&[192, 168, 1, 7]);
        assert!(!n.incoming(&mut mine));
        // Broadcasts go through; IPv6 not outwards; unicast for others not.
        let mut bc = arp(1, ROUTER, [192, 168, 1, 1], [0; 6], [192, 168, 1, 99], [0xff; 6], ROUTER);
        assert!(n.incoming(&mut bc));
        let mut v6 = q.clone();
        v6[12..14].copy_from_slice(&[0x86, 0xdd]);
        v6[6..12].copy_from_slice(&VM);
        assert!(!n.outgoing(&mut v6));
        let mut elsewhere = r.clone();
        elsewhere[0..6].copy_from_slice(&[0x02, 9, 9, 9, 9, 9]);
        assert!(!n.incoming(&mut elsewhere));
    }
}
