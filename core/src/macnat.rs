//! MAC-vertaling voor bridged netwerk via **wifi** (Linux).
//!
//! Een wifi-kaart in clientmodus mag alleen frames met haar eigen MAC-adres
//! versturen; het toegangspunt gooit andere weg. Een gewone Linux-brug werkt
//! daardoor niet over wifi. VMware lost dat op met MAC-vertaling, en YorVM doet
//! hetzelfde (alleen IPv4, net als VMware):
//!
//! **Uitgaand** (VM → wifi): afzender-MAC wordt het MAC van de wifi-kaart; in
//! ARP ook. DHCP-verzoeken krijgen de broadcast-vlag, zodat het antwoord via de
//! wifi-kaart terugkomt; het DHCP-veld `chaddr` blijft het MAC van de VM, dus
//! elke VM krijgt zijn eigen adres van je router.
//!
//! **Binnenkomend** (wifi → VM): op IP-adres terug naar de juiste VM (geleerd
//! uit uitgaand verkeer); DHCP-antwoorden op transactie-id. IPv6 wordt niet
//! doorgegeven (de buurprotocollen bevatten MAC-adressen; de VM gebruikt IPv4).

use std::collections::HashMap;
use std::net::Ipv4Addr;

pub type Mac = [u8; 6];

const ETH_IPV4: u16 = 0x0800;
const ETH_ARP: u16 = 0x0806;

#[derive(Debug, Default)]
pub struct MacNat {
    pub host_mac: Mac,
    /// IP van een VM -> MAC van die VM
    ips: HashMap<Ipv4Addr, Mac>,
    /// DHCP-transactie -> MAC van de VM die het vroeg
    dhcp: HashMap<u32, Mac>,
}

fn ethertype(f: &[u8]) -> u16 {
    u16::from_be_bytes([f[12], f[13]])
}

fn is_unicast(m: &[u8]) -> bool {
    m[0] & 1 == 0
}

/// Positie van de UDP-header in een IPv4-frame, met (bronpoort, doelpoort).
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

    /// Bekende VM's: IP -> MAC (voor tests en weergave).
    pub fn known(&self) -> &HashMap<Ipv4Addr, Mac> {
        &self.ips
    }

    /// Frame van een VM naar het wifi-netwerk. `false` = niet versturen.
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
                    // DHCP: broadcast-vlag aan (antwoord komt dan als broadcast terug),
                    // UDP-controlesom op 0 (= "geen", toegestaan bij IPv4).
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
            _ => return false, // IPv6 en andere protocollen niet
        }
        f[6..12].copy_from_slice(&self.host_mac);
        true
    }

    /// Frame van het wifi-netwerk. `true` = doorgeven aan de VM's (doel-MAC is
    /// dan al omgezet naar de juiste VM, of het is een broadcast).
    pub fn incoming(&mut self, f: &mut [u8]) -> bool {
        if f.len() < 14 {
            return false;
        }
        let dst: Mac = f[0..6].try_into().unwrap();
        // DHCP-antwoord (broadcast door onze vlag): alleen naar de VM die het vroeg.
        if let Some((u, 67, 68)) = udp(f) {
            let b = u + 8;
            if f.len() < b + 240 {
                return false;
            }
            let xid = u32::from_be_bytes([f[b + 4], f[b + 5], f[b + 6], f[b + 7]]);
            return match self.dhcp.get(&xid) {
                Some(vm) => {
                    let vm = *vm;
                    // Geleerd adres meteen onthouden (ACK: yiaddr).
                    let yi = Ipv4Addr::new(f[b + 16], f[b + 17], f[b + 18], f[b + 19]);
                    if !yi.is_unspecified() {
                        self.ips.insert(yi, vm);
                    }
                    f[0..6].copy_from_slice(&vm);
                    true
                }
                None => false, // DHCP voor de host zelf
            };
        }
        if !is_unicast(&dst) {
            return true; // ARP-vragen, mDNS, ... naar alle VM's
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
        assert_eq!(&req[6..12], &HOST, "afzender = wifi-kaart");
        assert_eq!(&req[14 + 20 + 8 + 28..14 + 20 + 8 + 34], &VM, "chaddr blijft de VM");
        assert_eq!(req[14 + 20 + 8 + 10] & 0x80, 0x80, "broadcast-vlag");
        assert_eq!(&req[14 + 20 + 6..14 + 20 + 8], &[0, 0], "UDP-controlesom uit");
        // Antwoord van de router (broadcast) gaat alleen naar die VM.
        let mut ack = dhcp(false, 0x1234, VM, [192, 168, 1, 50], [0xff; 6], ROUTER);
        assert!(n.incoming(&mut ack));
        assert_eq!(&ack[0..6], &VM);
        assert_eq!(n.known().get(&Ipv4Addr::new(192, 168, 1, 50)), Some(&VM));
        // DHCP van de host zelf (onbekende xid) niet naar de VM's.
        let mut other = dhcp(false, 0x9999, HOST, [192, 168, 1, 7], [0xff; 6], ROUTER);
        assert!(!n.incoming(&mut other));
    }

    #[test]
    fn arp_and_ip_are_translated_both_ways() {
        let mut n = MacNat::new(HOST);
        // VM vraagt wie de router is.
        let mut q = arp(1, VM, [192, 168, 1, 50], [0; 6], [192, 168, 1, 1], [0xff; 6], VM);
        assert!(n.outgoing(&mut q));
        assert_eq!(&q[6..12], &HOST);
        assert_eq!(&q[14 + 8..14 + 14], &HOST, "ARP-afzender = wifi-kaart");
        // Router antwoordt aan "de wifi-kaart" voor IP .50 -> naar de VM.
        let mut r = arp(2, ROUTER, [192, 168, 1, 1], HOST, [192, 168, 1, 50], HOST, ROUTER);
        assert!(n.incoming(&mut r));
        assert_eq!(&r[0..6], &VM);
        assert_eq!(&r[14 + 18..14 + 24], &VM);
        // IP-pakket voor .50 -> VM; voor het eigen IP van de host -> niet.
        let mut ip = dhcp(false, 1, [0; 6], [0; 4], HOST, ROUTER); // gewoon een IPv4-frame
        ip[14 + 9] = 6; // TCP: geen DHCP
        ip[30..34].copy_from_slice(&[192, 168, 1, 50]);
        assert!(n.incoming(&mut ip));
        assert_eq!(&ip[0..6], &VM);
        let mut mine = ip.clone();
        mine[0..6].copy_from_slice(&HOST);
        mine[30..34].copy_from_slice(&[192, 168, 1, 7]);
        assert!(!n.incoming(&mut mine));
        // Broadcasts gaan door; IPv6 niet naar buiten; unicast voor anderen niet.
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
