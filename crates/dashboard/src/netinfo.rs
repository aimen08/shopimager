//! Store PC network details for the sidebar ("1 Gbps Ethernet").

use std::net::Ipv4Addr;
use std::ptr::null;

use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_WIFI: u32 = 71;

/// Link speed and type of the network card that has `ip`, e.g. "1 Gbps Ethernet".
pub fn link_description(ip: Ipv4Addr) -> Option<String> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32 * 1024;
    let mut buf = vec![0u64; size as usize / 8];
    loop {
        let rc = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, null(), buf.as_mut_ptr().cast(), &mut size) };
        if rc == ERROR_BUFFER_OVERFLOW {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            continue;
        }
        if rc != ERROR_SUCCESS {
            return None;
        }
        break;
    }
    let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !adapter.is_null() {
        let a = unsafe { &*adapter };
        let mut unicast = a.FirstUnicastAddress;
        while !unicast.is_null() {
            let u = unsafe { &*unicast };
            let sockaddr = u.Address.lpSockaddr;
            if !sockaddr.is_null() && unsafe { (*sockaddr).sa_family } == AF_INET {
                let b = unsafe { (*(sockaddr as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b };
                if Ipv4Addr::new(b.s_b1, b.s_b2, b.s_b3, b.s_b4) == ip {
                    let kind = match a.IfType {
                        IF_TYPE_ETHERNET => "Ethernet",
                        IF_TYPE_WIFI => "Wi-Fi",
                        _ => "network",
                    };
                    return Some(format!("{} {kind}", speed(a.TransmitLinkSpeed)));
                }
            }
            unicast = u.Next;
        }
        adapter = a.Next;
    }
    None
}

fn speed(bits_per_second: u64) -> String {
    let mbps = bits_per_second / 1_000_000;
    match mbps {
        0 => "Unknown speed".into(),
        m if m >= 1000 && m % 1000 == 0 => format!("{} Gbps", m / 1000),
        m if m >= 1000 => format!("{:.1} Gbps", m as f64 / 1000.0),
        m => format!("{m} Mbps"),
    }
}