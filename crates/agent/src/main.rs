//! Runs on a client PC inside WinPE (started by startnet.cmd). Finds the store PC on the network, reports this
//! PC's hardware, shows its label in big letters, and carries out commands from the dashboard.
//!
//! Testing on a normal Windows PC: `set SHOPIMAGER_SERVER=192.168.1.2` skips discovery. Reboot and shutdown
//! are refused outside WinPE.

mod screen;
mod sysinfo;

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use protocol::{
    AgentMessage, CONTROL_PORT, DISCOVERY_PORT, DISCOVERY_REPLY_PREFIX, DISCOVERY_REQUEST, MachineInfo, ServerMessage,
};

fn main() {
    screen::init("ShopImager agent");
    println!("ShopImager agent {}", env!("CARGO_PKG_VERSION"));
    println!("Reading hardware details...");
    let info = sysinfo::collect();
    screen::print_summary(&info);

    loop {
        let server = find_server();
        match session(server, &info) {
            Ok(()) => println!("The store PC closed the connection. Reconnecting..."),
            Err(e) => println!("Lost the connection to the store PC ({e}). Reconnecting..."),
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// `SHOPIMAGER_SERVER` if set, else a broadcast on the shop network, else the address saved in server.txt when
/// WinPE was built (for networks that block broadcasts).
fn find_server() -> SocketAddr {
    if let Ok(value) = std::env::var("SHOPIMAGER_SERVER") {
        if let Ok(addr) = value.parse::<SocketAddr>() {
            return addr;
        }
        if let Ok(ip) = value.parse::<IpAddr>() {
            return SocketAddr::new(ip, CONTROL_PORT);
        }
        println!("Ignoring SHOPIMAGER_SERVER={value}: not an address.");
    }
    let saved: Option<IpAddr> = std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::read_to_string(exe.with_file_name("server.txt")).ok())
        .and_then(|text| text.trim().parse().ok());

    println!("Looking for the store PC on the network...");
    for attempt in 1u32.. {
        let started = Instant::now();
        if let Ok(Some(addr)) = discover(Duration::from_secs(2)) {
            println!("Found the store PC at {}.", addr.ip());
            return addr;
        }
        if let Some(ip) = saved.filter(|_| attempt >= 3) {
            let addr = SocketAddr::new(ip, CONTROL_PORT);
            if TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok() {
                println!("Found the store PC at {ip} (saved address).");
                return addr;
            }
        }
        if attempt == 10 {
            println!("Still looking. Check the network cable. If it's plugged in, WinPE may need a driver for this network card.");
        }
        // Broadcasts fail instantly while the network is still starting; don't spin.
        if let Some(rest) = Duration::from_secs(2).checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    unreachable!()
}

fn discover(wait: Duration) -> std::io::Result<Option<SocketAddr>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(wait))?;
    socket.send_to(DISCOVERY_REQUEST, (Ipv4Addr::BROADCAST, DISCOVERY_PORT))?;
    let deadline = Instant::now() + wait;
    let mut buf = [0u8; 256];
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                let port = std::str::from_utf8(&buf[..n])
                    .ok()
                    .and_then(|text| text.strip_prefix(DISCOVERY_REPLY_PREFIX))
                    .and_then(|port| port.trim().parse::<u16>().ok());
                if let Some(port) = port {
                    return Ok(Some(SocketAddr::new(from.ip(), port)));
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

fn session(server: SocketAddr, info: &MachineInfo) -> anyhow::Result<()> {
    let stream = TcpStream::connect_timeout(&server, Duration::from_secs(5))?;
    stream.set_nodelay(true)?;
    // The store PC pings every 10 seconds; silence for longer means it's gone.
    stream.set_read_timeout(Some(Duration::from_secs(40)))?;
    let mut writer = stream.try_clone()?;
    writer.write_all(&protocol::encode(&AgentMessage::Hello { info: info.clone() }))?;

    let mut label = String::from("PC");
    for line in BufReader::new(stream).lines() {
        match protocol::decode::<ServerMessage>(&line?) {
            Ok(ServerMessage::Welcome { label: assigned }) => {
                label = assigned;
                screen::show_label(&label, info, server.ip());
            }
            Ok(ServerMessage::Identify) => {
                screen::flash_label(&label, info, server.ip());
                send(&mut writer, AgentMessage::Status { text: "Identified".into() })?;
            }
            Ok(ServerMessage::Ping) => send(&mut writer, AgentMessage::Pong)?,
            Ok(ServerMessage::Reboot) => power(&mut writer, info, "reboot")?,
            Ok(ServerMessage::Shutdown) => power(&mut writer, info, "shutdown")?,
            Err(e) => println!("Unreadable message from the store PC: {e}"),
        }
    }
    Ok(())
}

fn send(writer: &mut TcpStream, message: AgentMessage) -> std::io::Result<()> {
    writer.write_all(&protocol::encode(&message))
}

fn power(writer: &mut TcpStream, info: &MachineInfo, action: &str) -> anyhow::Result<()> {
    if !info.in_winpe {
        println!("Refusing to {action}: this agent is not running in WinPE.");
        return Ok(send(writer, AgentMessage::Status { text: format!("Refused to {action}: not running in WinPE") })?);
    }
    let doing = if action == "reboot" { "Restarting" } else { "Shutting down" };
    println!("{doing}...");
    send(writer, AgentMessage::Status { text: format!("{doing}...") })?;
    match std::process::Command::new("wpeutil").arg(action).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Ok(send(writer, AgentMessage::Status { text: format!("wpeutil {action} failed ({status})") })?),
        Err(e) => Ok(send(writer, AgentMessage::Status { text: format!("wpeutil {action} failed: {e}") })?),
    }
}