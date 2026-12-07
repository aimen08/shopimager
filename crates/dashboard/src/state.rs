//! Everything the window shows, updated from server events.

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use protocol::MachineInfo;
use serde::Deserialize;
use server::{BootFiles, Event, Level, Service};

use crate::theme::Tone;

const MAX_LOG_LINES: usize = 500;
/// A PC that asked to network-boot but never reported in is dropped after this long.
pub const BOOTING_EXPIRY: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Activity,
    Images,
    Settings,
}

pub struct Machine {
    pub conn: u64,
    pub label: String,
    pub ip: IpAddr,
    pub info: MachineInfo,
    pub status: Option<String>,
    pub online: bool,
}

impl Machine {
    pub fn label_number(&self) -> u32 {
        self.label.trim_start_matches("PC ").parse().unwrap_or(u32::MAX)
    }
}

/// A PC that asked to network-boot and hasn't reported in from WinPE yet.
pub struct BootingPc {
    pub mac: String,
    pub arch: String,
    pub supported: bool,
    pub ip: Option<Ipv4Addr>,
    pub progress: Option<(u64, u64)>,
    pub since: Instant,
}

pub struct LogLine {
    pub time: String,
    pub tone: Tone,
    pub text: String,
}

/// Written by scripts\build-windows-image.ps1 to data\windows-image.json.
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WindowsImage {
    pub name: String,
    #[serde(default)]
    pub display_version: String,
    #[serde(default)]
    pub build: String,
    pub editions: Vec<String>,
    #[serde(default)]
    pub language: String,
    pub path: String,
    pub bytes: u64,
    pub built: String,
    #[serde(default)]
    pub updates: Vec<String>,
}

impl WindowsImage {
    pub fn load(data_dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(data_dir.join("windows-image.json")).ok()?;
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
    }

    /// "Windows 11 25H2 · Home, Pro"
    pub fn short(&self) -> String {
        let editions: Vec<&str> =
            self.editions.iter().map(|e| e.trim_start_matches("Windows 11 ").trim_start_matches("Windows 10 ")).collect();
        let name = if self.display_version.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.display_version)
        };
        format!("{name} · {}", editions.join(", "))
    }
}

pub struct State {
    pub page: Page,
    pub demo: bool,
    pub data_dir: PathBuf,
    pub startup_error: Option<String>,
    pub ip: Option<Ipv4Addr>,
    pub link: Option<String>,
    pub boot_files: Option<BootFiles>,
    pub windows_image: Option<WindowsImage>,
    pub services: BTreeMap<&'static str, Result<String, String>>,
    pub machines: Vec<Machine>,
    pub booting: Vec<BootingPc>,
    pub log: VecDeque<LogLine>,
}

impl State {
    pub fn new(data_dir: PathBuf, demo: bool) -> Self {
        Self {
            page: Page::Dashboard,
            demo,
            windows_image: WindowsImage::load(&data_dir),
            data_dir,
            startup_error: None,
            ip: None,
            link: None,
            boot_files: None,
            services: BTreeMap::new(),
            machines: Vec::new(),
            booting: Vec::new(),
            log: VecDeque::new(),
        }
    }

    pub fn push_log(&mut self, level: Level, text: String) {
        if level < Level::Info {
            return;
        }
        let tone = match level {
            Level::Error => Tone::Error,
            Level::Warn => Tone::Warn,
            _ if text.contains("asked to network-boot") => Tone::Boot,
            _ if text.contains("disconnected") || text.starts_with("Store PC address") => Tone::Muted,
            _ => Tone::Good,
        };
        self.log.push_front(LogLine { time: crate::clock::now_hms(), tone, text });
        self.log.truncate(MAX_LOG_LINES);
    }

    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Started { ip, boot_files } => {
                self.ip = Some(ip);
                self.link = crate::netinfo::link_description(ip);
                self.boot_files = Some(boot_files);
            }
            Event::ServiceUp { service, addr } => {
                self.services.insert(service.name(), Ok(addr.to_string()));
            }
            Event::ServiceFailed { service, error } => {
                self.push_log(Level::Error, format!("{}: {error}", service.name()));
                self.services.insert(service.name(), Err(error));
            }
            Event::Log { level, text } => self.push_log(level, text),
            Event::BootRequest { mac, arch, supported } => {
                self.booting.retain(|b| b.mac != mac);
                self.booting.push(BootingPc { mac, arch, supported, ip: None, progress: None, since: Instant::now() });
            }
            Event::BootIp { mac, ip } => {
                if let Some(b) = self.booting.iter_mut().find(|b| b.mac == mac) {
                    b.ip = Some(ip);
                }
            }
            Event::BootProgress { ip, sent, total, .. } => match self.booting.iter_mut().find(|b| b.ip == Some(ip)) {
                Some(b) => b.progress = Some((sent, total)),
                None => self.booting.push(BootingPc {
                    mac: String::new(),
                    arch: "UEFI x64".into(),
                    supported: true,
                    ip: Some(ip),
                    progress: Some((sent, total)),
                    since: Instant::now(),
                }),
            },
            Event::MachineConnected { conn, label, ip, info } => {
                let macs: Vec<&str> = info.nics.iter().map(|n| n.mac.as_str()).collect();
                self.booting.retain(|b| {
                    !macs.contains(&b.mac.as_str()) && !(b.mac.is_empty() && b.ip.map(IpAddr::V4) == Some(ip))
                });
                self.machines.retain(|m| m.info.id != info.id);
                self.machines.push(Machine { conn, label, ip, info, status: None, online: true });
                self.machines.sort_by_key(Machine::label_number);
            }
            Event::MachineStatus { conn, text } => {
                if let Some(m) = self.machines.iter_mut().find(|m| m.conn == conn) {
                    let line = if text == "Identified" { format!("{} identified", m.label) } else { format!("{}: {text}", m.label) };
                    m.status = Some(text);
                    self.push_log(Level::Info, line);
                }
            }
            Event::MachineDisconnected { conn } => {
                if let Some(m) = self.machines.iter_mut().find(|m| m.conn == conn) {
                    m.online = false;
                    m.status = None;
                }
            }
        }
    }

    pub fn service_up(&self, service: Service) -> bool {
        matches!(self.services.get(service.name()), Some(Ok(_)))
    }

    pub fn boot_server_ready(&self) -> bool {
        self.service_up(Service::ProxyDhcp)
            && self.service_up(Service::Tftp)
            && self.boot_files.as_ref().is_some_and(BootFiles::ready)
    }

    pub fn online(&self) -> usize {
        self.machines.iter().filter(|m| m.online).count()
    }

    pub fn disks_found(&self) -> usize {
        self.machines.iter().filter(|m| m.online).map(|m| m.info.disks.len()).sum()
    }

    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(error) = &self.startup_error {
            problems.push(format!(
                "Couldn't start: {error}. Start ShopImager with --ip followed by this PC's address on the shop network."
            ));
        }
        for (service, state) in &self.services {
            if let Err(error) = state {
                problems.push(format!("{service}: {error}"));
            }
        }
        if let Some(files) = &self.boot_files {
            if !files.ready() {
                problems.push(format!(
                    "WinPE isn't built yet, so PCs can't network-boot. Run scripts\\build-winpe.ps1 (missing: {}).",
                    files.missing.join(", ")
                ));
            }
        }
        problems
    }
}