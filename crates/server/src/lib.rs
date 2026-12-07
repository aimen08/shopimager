//! The store PC side: answers network-boot requests (proxy DHCP + TFTP), lets agents find it, and keeps a
//! control connection to every client PC that booted into WinPE.
//!
//! [`start`] runs everything on a background thread with its own Tokio runtime and talks to the UI through
//! two channels: [`Command`]s in, [`Event`]s out.

pub mod apps;
pub mod dhcp;
pub mod files;
pub mod images;
pub mod install;
pub mod paths;
pub mod tftp;

mod control;
mod discovery;
mod events;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use protocol::{InstallPlan, MachineInfo};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub use events::Level;
pub(crate) use events::Events;
pub use paths::BootFiles;

#[derive(Clone, Debug)]
pub struct Config {
    /// The store PC's address on the shop network. All services bind to it, so replies leave through the right
    /// network card even when VPNs or virtual adapters are present.
    pub bind_ip: Ipv4Addr,
    /// Holds `tftp\` (the network-boot files) and `logs\`.
    pub data_dir: PathBuf,
}

impl Config {
    pub fn tftp_root(&self) -> PathBuf {
        self.data_dir.join("tftp")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    ProxyDhcp,
    Tftp,
    Discovery,
    Control,
    Files,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::ProxyDhcp => "PXE boot replies (proxy DHCP)",
            Service::Tftp => "Boot file transfer (TFTP)",
            Service::Discovery => "Agent discovery",
            Service::Control => "Agent control",
            Service::Files => "Image and app transfer",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Started { ip: Ipv4Addr, boot_files: BootFiles },
    ServiceUp { service: Service, addr: SocketAddr },
    ServiceFailed { service: Service, error: String },
    Log { level: Level, text: String },
    /// A PC asked to network-boot. `supported` is false for legacy BIOS and other architectures we don't serve.
    BootRequest { mac: String, arch: String, supported: bool },
    /// Learned from the PC's DHCP request to the router, so boot-file transfers can be matched to a MAC.
    BootIp { mac: String, ip: Ipv4Addr },
    /// Progress of a large boot-file download (WinPE) to a client.
    BootProgress { ip: Ipv4Addr, file: String, sent: u64, total: u64 },
    MachineConnected { conn: u64, label: String, ip: IpAddr, info: MachineInfo },
    MachineStatus { conn: u64, text: String },
    /// Install progress from an agent.
    MachineProgress { conn: u64, step: u32, steps: u32, label: String, percent: Option<f32> },
    MachineInstallDone { conn: u64, ok: bool, message: String },
    MachineDisconnected { conn: u64 },
}

#[derive(Clone, Debug)]
pub enum Command {
    Identify { conn: u64 },
    Reboot { conn: u64 },
    Shutdown { conn: u64 },
    Install { conn: u64, plan: InstallPlan },
}

pub struct Handle {
    pub commands: UnboundedSender<Command>,
    pub events: UnboundedReceiver<Event>,
}

/// The address Windows would use to reach the internet, i.e. the shop network card. No packets are sent.
pub fn detect_lan_ip() -> anyhow::Result<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("8.8.8.8:53")?;
    match socket.local_addr()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Ok(ip),
        other => anyhow::bail!("could not find the shop network address (got {other}); pass it explicitly"),
    }
}

/// Starts all services on a background thread. Drop the [`Handle`] to stop sending commands; the services run
/// until the process exits.
pub fn start(config: Config) -> Handle {
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (event_tx, event_rx) = unbounded_channel();
    std::thread::Builder::new()
        .name("shopimager-server".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("failed to start the Tokio runtime");
            runtime.block_on(run(config, cmd_rx, event_tx));
        })
        .expect("failed to spawn the server thread");
    Handle { commands: cmd_tx, events: event_rx }
}

async fn run(config: Config, commands: UnboundedReceiver<Command>, tx: UnboundedSender<Event>) {
    let events = Events::new(tx, &config.data_dir.join("logs"));
    let ip = config.bind_ip;
    let tftp_root = config.tftp_root();
    let boot_files = paths::check_boot_files(&tftp_root);
    events.send(Event::Started { ip, boot_files });
    events.info(format!("Store PC address: {ip}. Boot files: {}", tftp_root.display()));

    // MAC ↔ IP pairs snooped from DHCP, used to attach boot-file progress to the right PC.
    let leases: Arc<Mutex<HashMap<Ipv4Addr, String>>> = Arc::default();

    tokio::spawn(dhcp::run(ip, events.clone(), leases.clone()));
    tokio::spawn(tftp::run(ip, tftp_root, events.clone()));
    tokio::spawn(discovery::run(ip, events.clone()));
    tokio::spawn(files::run(ip, config.data_dir.clone(), events.clone()));
    control::run(ip, events, commands).await;
}