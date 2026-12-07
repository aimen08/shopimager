//! Proxy DHCP for PXE boot.
//!
//! The shop router keeps handing out IP addresses. This only answers PCs that ask to network-boot
//! ("PXEClient" in option 60) and tells them which file to download from our TFTP server, the same way
//! Windows Deployment Services and dnsmasq's proxy mode do. Replies go out on port 67 (to the initial DISCOVER)
//! and port 4011 (to the follow-up REQUEST some UEFI firmware sends).

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};

use tokio::net::UdpSocket;

use crate::{Event, Events, Service};

pub const DISCOVER: u8 = 1;
pub const OFFER: u8 = 2;
pub const REQUEST: u8 = 3;
pub const ACK: u8 = 5;
pub const INFORM: u8 = 8;

const MAGIC_COOKIE: [u8; 4] = [99, 130, 83, 99];
const OPT_REQUESTED_IP: u8 = 50;
const OPT_MESSAGE_TYPE: u8 = 53;
const OPT_SERVER_ID: u8 = 54;
const OPT_CLASS_ID: u8 = 60;
const OPT_TFTP_SERVER: u8 = 66;
const OPT_BOOT_FILE: u8 = 67;
const OPT_VENDOR: u8 = 43;
const OPT_CLIENT_ARCH: u8 = 93;
const OPT_CLIENT_UUID: u8 = 97;

/// Microsoft's signed boot manager, so PCs boot with Secure Boot left on.
pub const BOOT_FILE_UEFI_X64: &str = "bootmgfw.efi";

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub op: u8,
    pub htype: u8,
    pub hlen: u8,
    pub hops: u8,
    pub xid: u32,
    pub secs: u16,
    pub flags: u16,
    pub ciaddr: Ipv4Addr,
    pub yiaddr: Ipv4Addr,
    pub siaddr: Ipv4Addr,
    pub giaddr: Ipv4Addr,
    pub chaddr: [u8; 16],
    pub sname: [u8; 64],
    pub file: [u8; 128],
    pub options: Vec<(u8, Vec<u8>)>,
}

fn ip_at(buf: &[u8], at: usize) -> Ipv4Addr {
    Ipv4Addr::new(buf[at], buf[at + 1], buf[at + 2], buf[at + 3])
}

impl Packet {
    pub fn parse(buf: &[u8]) -> Option<Packet> {
        if buf.len() < 240 || buf[236..240] != MAGIC_COOKIE {
            return None;
        }
        let mut options = Vec::new();
        let mut i = 240;
        while i < buf.len() {
            let code = buf[i];
            i += 1;
            match code {
                0 => continue,
                255 => break,
                _ => {}
            }
            let Some(&len) = buf.get(i) else { break };
            i += 1;
            let Some(value) = buf.get(i..i + len as usize) else { break };
            options.push((code, value.to_vec()));
            i += len as usize;
        }
        Some(Packet {
            op: buf[0],
            htype: buf[1],
            hlen: buf[2],
            hops: buf[3],
            xid: u32::from_be_bytes(buf[4..8].try_into().ok()?),
            secs: u16::from_be_bytes([buf[8], buf[9]]),
            flags: u16::from_be_bytes([buf[10], buf[11]]),
            ciaddr: ip_at(buf, 12),
            yiaddr: ip_at(buf, 16),
            siaddr: ip_at(buf, 20),
            giaddr: ip_at(buf, 24),
            chaddr: buf[28..44].try_into().ok()?,
            sname: buf[44..108].try_into().ok()?,
            file: buf[108..236].try_into().ok()?,
            options,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(400);
        out.extend_from_slice(&[self.op, self.htype, self.hlen, self.hops]);
        out.extend_from_slice(&self.xid.to_be_bytes());
        out.extend_from_slice(&self.secs.to_be_bytes());
        out.extend_from_slice(&self.flags.to_be_bytes());
        for ip in [self.ciaddr, self.yiaddr, self.siaddr, self.giaddr] {
            out.extend_from_slice(&ip.octets());
        }
        out.extend_from_slice(&self.chaddr);
        out.extend_from_slice(&self.sname);
        out.extend_from_slice(&self.file);
        out.extend_from_slice(&MAGIC_COOKIE);
        for (code, value) in &self.options {
            out.push(*code);
            out.push(value.len().min(255) as u8);
            out.extend_from_slice(&value[..value.len().min(255)]);
        }
        out.push(255);
        // Some PXE ROMs ignore replies shorter than the classic 300-byte BOOTP packet.
        if out.len() < 300 {
            out.resize(300, 0);
        }
        out
    }

    pub fn option(&self, code: u8) -> Option<&[u8]> {
        self.options.iter().find(|(c, _)| *c == code).map(|(_, v)| v.as_slice())
    }

    pub fn message_type(&self) -> Option<u8> {
        self.option(OPT_MESSAGE_TYPE).and_then(|v| v.first().copied())
    }

    pub fn is_pxe_client(&self) -> bool {
        self.option(OPT_CLASS_ID).is_some_and(|v| v.starts_with(b"PXEClient"))
    }

    /// RFC 4578 client system architecture (option 93).
    pub fn client_arch(&self) -> Option<u16> {
        self.option(OPT_CLIENT_ARCH).filter(|v| v.len() >= 2).map(|v| u16::from_be_bytes([v[0], v[1]]))
    }

    pub fn mac(&self) -> String {
        let len = (self.hlen as usize).clamp(1, 16);
        self.chaddr[..len].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
    }

    fn option_ip(&self, code: u8) -> Option<Ipv4Addr> {
        self.option(code).filter(|v| v.len() == 4).map(|v| ip_at(v, 0))
    }
}

pub fn arch_name(arch: u16) -> &'static str {
    match arch {
        0 => "legacy BIOS",
        6 => "UEFI 32-bit",
        7 | 9 => "UEFI x64",
        10 => "UEFI ARM 32-bit",
        11 => "UEFI ARM64",
        15 | 16 => "UEFI HTTP boot",
        _ => "unknown architecture",
    }
}

/// The boot file we serve for this architecture, if any. Only 64-bit UEFI for now: every PC that can run
/// Windows 11 boots that way.
pub fn boot_file_for(arch: u16) -> Option<&'static str> {
    match arch {
        7 | 9 => Some(BOOT_FILE_UEFI_X64),
        _ => None,
    }
}

/// Builds the proxy DHCP reply: no IP address (the router gives that), just where to get the boot file.
pub fn pxe_reply(request: &Packet, message_type: u8, server_ip: Ipv4Addr, boot_file: &str) -> Packet {
    let mut file = [0u8; 128];
    file[..boot_file.len().min(127)].copy_from_slice(&boot_file.as_bytes()[..boot_file.len().min(127)]);
    let server_name = server_ip.to_string();
    let mut sname = [0u8; 64];
    sname[..server_name.len()].copy_from_slice(server_name.as_bytes());

    let mut options = vec![
        (OPT_MESSAGE_TYPE, vec![message_type]),
        (OPT_SERVER_ID, server_ip.octets().to_vec()),
        (OPT_CLASS_ID, b"PXEClient".to_vec()),
        (OPT_TFTP_SERVER, server_name.into_bytes()),
        (OPT_BOOT_FILE, boot_file.as_bytes().to_vec()),
        // PXE vendor options: PXE_DISCOVERY_CONTROL (6) = 8 → "download the boot file named in this offer,
        // no boot server discovery or menu".
        (OPT_VENDOR, vec![6, 1, 8, 255]),
    ];
    if let Some(uuid) = request.option(OPT_CLIENT_UUID) {
        options.push((OPT_CLIENT_UUID, uuid.to_vec()));
    }
    Packet {
        op: 2,
        htype: request.htype,
        hlen: request.hlen,
        hops: 0,
        xid: request.xid,
        secs: 0,
        flags: request.flags,
        ciaddr: if message_type == ACK { request.ciaddr } else { Ipv4Addr::UNSPECIFIED },
        yiaddr: Ipv4Addr::UNSPECIFIED,
        siaddr: server_ip,
        giaddr: request.giaddr,
        chaddr: request.chaddr,
        sname,
        file,
        options,
    }
}

#[derive(Debug, PartialEq)]
pub enum Note {
    BootRequest { mac: String, arch: u16 },
    LearnedIp { mac: String, ip: Ipv4Addr },
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub reply: Option<(Packet, SocketAddr)>,
    pub notes: Vec<Note>,
}

const BROADCAST_68: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::BROADCAST, 68));

/// Decides what to do with one packet received on `port` (67 or 4011). Pure, so it can be unit tested.
pub fn handle(request: &Packet, port: u16, from: SocketAddr, server_ip: Ipv4Addr) -> Outcome {
    let mut outcome = Outcome::default();
    if request.op != 1 || !request.is_pxe_client() {
        return outcome;
    }
    let mac = request.mac();
    let arch = request.client_arch().unwrap_or(0);
    let boot_file = boot_file_for(arch);

    match (port, request.message_type()) {
        (67, Some(DISCOVER)) => {
            outcome.notes.push(Note::BootRequest { mac, arch });
            if let Some(file) = boot_file {
                outcome.reply = Some((pxe_reply(request, OFFER, server_ip, file), BROADCAST_68));
            }
        }
        (67, Some(REQUEST)) => {
            let server_id = request.option_ip(OPT_SERVER_ID);
            if server_id == Some(server_ip) {
                // Rare: the PC picked our proxy offer as if it were the lease. Confirm the boot info.
                if let Some(file) = boot_file {
                    outcome.reply = Some((pxe_reply(request, ACK, server_ip, file), BROADCAST_68));
                }
            } else if let Some(ip) = request
                .option_ip(OPT_REQUESTED_IP)
                .or(Some(request.ciaddr).filter(|ip| !ip.is_unspecified()))
            {
                // The PC asking the router for its address: remember it for matching TFTP transfers.
                outcome.notes.push(Note::LearnedIp { mac, ip });
            }
        }
        (4011, Some(REQUEST | INFORM)) => {
            if !request.ciaddr.is_unspecified() {
                outcome.notes.push(Note::LearnedIp { mac: mac.clone(), ip: request.ciaddr });
            }
            if let Some(file) = boot_file {
                let to = match from {
                    SocketAddr::V4(v4) if !v4.ip().is_unspecified() => from,
                    _ => BROADCAST_68,
                };
                outcome.reply = Some((pxe_reply(request, ACK, server_ip, file), to));
            }
        }
        _ => {}
    }
    outcome
}

pub(crate) async fn run(ip: Ipv4Addr, events: Events, leases: Arc<Mutex<HashMap<Ipv4Addr, String>>>) {
    let mut sockets = Vec::new();
    for port in [67u16, 4011] {
        match UdpSocket::bind((ip, port)).await.and_then(|s| s.set_broadcast(true).map(|_| s)) {
            Ok(socket) => sockets.push((port, Arc::new(socket))),
            Err(e) => {
                events.send(Event::ServiceFailed {
                    service: Service::ProxyDhcp,
                    error: format!("can't listen on UDP {ip}:{port}: {e}. Another DHCP/PXE server may be running."),
                });
                return;
            }
        }
    }
    events.send(Event::ServiceUp { service: Service::ProxyDhcp, addr: SocketAddr::new(ip.into(), 67) });

    let mut tasks = Vec::new();
    for (port, socket) in sockets {
        let events = events.clone();
        let leases = leases.clone();
        tasks.push(tokio::spawn(async move {
            let mut buf = vec![0u8; 1500];
            loop {
                let (len, from) = match socket.recv_from(&mut buf).await {
                    Ok(v) => v,
                    Err(e) => {
                        // Windows reports ICMP "port unreachable" from earlier sends as recv errors; keep going.
                        events.debug(format!("proxy DHCP :{port} receive error: {e}"));
                        continue;
                    }
                };
                let Some(packet) = Packet::parse(&buf[..len]) else { continue };
                let outcome = handle(&packet, port, from, ip);
                for note in outcome.notes {
                    match note {
                        Note::BootRequest { mac, arch } => {
                            let supported = boot_file_for(arch).is_some();
                            if supported {
                                events.info(format!("{mac} asked to network-boot ({})", arch_name(arch)));
                            } else {
                                events.warn(format!(
                                    "{mac} asked to network-boot in {} mode, which isn't supported. Switch it to UEFI in the BIOS.",
                                    arch_name(arch)
                                ));
                            }
                            events.send(Event::BootRequest { mac, arch: arch_name(arch).into(), supported });
                        }
                        Note::LearnedIp { mac, ip } => {
                            leases.lock().unwrap().insert(ip, mac.clone());
                            events.send(Event::BootIp { mac, ip });
                        }
                    }
                }
                if let Some((reply, to)) = outcome.reply {
                    let kind = if reply.message_type() == Some(OFFER) { "offer" } else { "ack" };
                    match socket.send_to(&reply.encode(), to).await {
                        Ok(_) => events.debug(format!("sent PXE {kind} to {} via {to}", packet.mac())),
                        Err(e) => events.error(format!("couldn't send PXE {kind} to {}: {e}", packet.mac())),
                    }
                }
            }
        }));
    }
    for task in tasks {
        let _ = task.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 2);

    fn pxe_discover(arch: u16) -> Packet {
        let mut chaddr = [0u8; 16];
        chaddr[..6].copy_from_slice(&[0x00, 0x15, 0x5d, 0x01, 0x02, 0x03]);
        Packet {
            op: 1,
            htype: 1,
            hlen: 6,
            hops: 0,
            xid: 0xdeadbeef,
            secs: 4,
            flags: 0x8000,
            ciaddr: Ipv4Addr::UNSPECIFIED,
            yiaddr: Ipv4Addr::UNSPECIFIED,
            siaddr: Ipv4Addr::UNSPECIFIED,
            giaddr: Ipv4Addr::UNSPECIFIED,
            chaddr,
            sname: [0; 64],
            file: [0; 128],
            options: vec![
                (OPT_MESSAGE_TYPE, vec![DISCOVER]),
                (OPT_CLASS_ID, format!("PXEClient:Arch:{arch:05}:UNDI:003016").into_bytes()),
                (OPT_CLIENT_ARCH, arch.to_be_bytes().to_vec()),
                (OPT_CLIENT_UUID, vec![0; 17]),
            ],
        }
    }

    #[test]
    fn packet_round_trips() {
        let p = pxe_discover(7);
        let parsed = Packet::parse(&p.encode()).unwrap();
        assert_eq!(parsed, p);
        assert_eq!(parsed.mac(), "00:15:5d:01:02:03");
        assert_eq!(parsed.client_arch(), Some(7));
        assert!(parsed.is_pxe_client());
    }

    #[test]
    fn uefi_discover_gets_a_proxy_offer() {
        let from = "0.0.0.0:68".parse().unwrap();
        let outcome = handle(&pxe_discover(7), 67, from, SERVER);
        let (reply, to) = outcome.reply.expect("an offer");
        assert_eq!(to, BROADCAST_68);
        let reply = Packet::parse(&reply.encode()).unwrap();
        assert_eq!(reply.op, 2);
        assert_eq!(reply.xid, 0xdeadbeef);
        assert_eq!(reply.message_type(), Some(OFFER));
        assert_eq!(reply.yiaddr, Ipv4Addr::UNSPECIFIED, "proxy DHCP never hands out addresses");
        assert_eq!(reply.siaddr, SERVER);
        assert_eq!(reply.option(OPT_SERVER_ID), Some(&SERVER.octets()[..]));
        assert_eq!(reply.option(OPT_CLASS_ID), Some(&b"PXEClient"[..]));
        assert_eq!(reply.option(OPT_BOOT_FILE), Some(BOOT_FILE_UEFI_X64.as_bytes()));
        assert_eq!(reply.option(OPT_CLIENT_UUID), Some(&[0u8; 17][..]));
        assert!(reply.file.starts_with(b"bootmgfw.efi\0"));
        assert_eq!(reply.chaddr, pxe_discover(7).chaddr);
        assert_eq!(outcome.notes, vec![Note::BootRequest { mac: "00:15:5d:01:02:03".into(), arch: 7 }]);
    }

    #[test]
    fn legacy_bios_is_noted_but_not_answered() {
        let outcome = handle(&pxe_discover(0), 67, "0.0.0.0:68".parse().unwrap(), SERVER);
        assert!(outcome.reply.is_none());
        assert_eq!(outcome.notes.len(), 1);
    }

    #[test]
    fn ignores_normal_dhcp_traffic() {
        let mut p = pxe_discover(7);
        p.options.retain(|(c, _)| *c != OPT_CLASS_ID);
        assert_eq!(handle(&p, 67, "0.0.0.0:68".parse().unwrap(), SERVER), Outcome::default());
    }

    #[test]
    fn learns_the_ip_the_router_hands_out() {
        let mut p = pxe_discover(7);
        p.options[0].1 = vec![REQUEST];
        p.options.push((OPT_SERVER_ID, vec![192, 168, 1, 1]));
        p.options.push((OPT_REQUESTED_IP, vec![192, 168, 1, 77]));
        let outcome = handle(&p, 67, "0.0.0.0:68".parse().unwrap(), SERVER);
        assert!(outcome.reply.is_none());
        assert_eq!(
            outcome.notes,
            vec![Note::LearnedIp { mac: "00:15:5d:01:02:03".into(), ip: Ipv4Addr::new(192, 168, 1, 77) }]
        );
    }

    #[test]
    fn answers_port_4011_requests_directly() {
        let mut p = pxe_discover(9);
        p.options[0].1 = vec![REQUEST];
        p.ciaddr = Ipv4Addr::new(192, 168, 1, 77);
        let from: SocketAddr = "192.168.1.77:4011".parse().unwrap();
        let (reply, to) = handle(&p, 4011, from, SERVER).reply.unwrap();
        assert_eq!(to, from);
        assert_eq!(reply.message_type(), Some(ACK));
        assert_eq!(reply.ciaddr, p.ciaddr);
    }
}