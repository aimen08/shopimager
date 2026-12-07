//! Everything the window shows, updated from server events.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use protocol::{InstallPlan, MachineInfo};
use server::apps::{AppStore, CachedApp, CatalogApp};
use server::images::WindowsImage;
use server::{BootFiles, Event, Level, Service};

use crate::theme::Tone;

const MAX_LOG_LINES: usize = 500;
/// A PC that asked to network-boot but never reported in is dropped after this long.
pub const BOOTING_EXPIRY: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Apps,
    Activity,
    Images,
    Settings,
}

#[derive(Clone)]
pub struct InstallState {
    pub step: u32,
    pub steps: u32,
    pub label: String,
    pub percent: Option<f32>,
    /// Set when the agent reports the end: (succeeded, message).
    pub done: Option<(bool, String)>,
}

pub struct Machine {
    pub conn: u64,
    pub label: String,
    pub ip: IpAddr,
    pub info: MachineInfo,
    pub status: Option<String>,
    pub online: bool,
    pub install: Option<InstallState>,
}

impl Machine {
    pub fn label_number(&self) -> u32 {
        self.label.trim_start_matches("PC ").parse().unwrap_or(u32::MAX)
    }

    pub fn installing(&self) -> bool {
        self.install.as_ref().is_some_and(|i| i.done.is_none())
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

#[derive(Clone, PartialEq)]
pub enum Download {
    Queued,
    Running(Option<f32>),
    Failed(String),
}

pub struct AppsState {
    pub store: AppStore,
    pub catalog: Vec<CatalogApp>,
    pub cached: BTreeMap<String, CachedApp>,
    pub selection: Vec<String>,
    pub downloads: HashMap<String, Download>,
}

impl AppsState {
    pub fn load(data_dir: &std::path::Path) -> Self {
        let store = AppStore::new(data_dir);
        Self {
            catalog: server::apps::catalog(),
            cached: store.cached(),
            selection: store.selection(),
            downloads: HashMap::new(),
            store,
        }
    }

    pub fn app(&self, id: &str) -> Option<&CatalogApp> {
        self.catalog.iter().find(|a| a.id == id)
    }

    pub fn downloading(&self) -> bool {
        self.downloads.values().any(|d| matches!(d, Download::Queued | Download::Running(_)))
    }

    /// Selected apps that still need downloading (or failed last time).
    pub fn missing(&self) -> Vec<String> {
        self.selection.iter().filter(|id| !self.cached.contains_key(*id)).cloned().collect()
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some(i) = self.selection.iter().position(|s| s == id) {
            self.selection.remove(i);
        } else {
            self.selection.push(id.to_string());
        }
        let _ = self.store.save_selection(&self.selection);
    }
}

/// The "Install Windows" window for one PC.
pub struct InstallDialog {
    pub conn: u64,
    pub disk: Option<u32>,
    /// Index into the Windows image's editions.
    pub edition: usize,
    pub apps: Vec<String>,
    pub confirmed: bool,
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
    pub apps: AppsState,
    pub dialog: Option<InstallDialog>,
}

impl State {
    pub fn new(data_dir: PathBuf, demo: bool) -> Self {
        Self {
            page: Page::Dashboard,
            demo,
            windows_image: WindowsImage::load(&data_dir),
            apps: AppsState::load(&data_dir),
            data_dir,
            startup_error: None,
            ip: None,
            link: None,
            boot_files: None,
            services: BTreeMap::new(),
            machines: Vec::new(),
            booting: Vec::new(),
            log: VecDeque::new(),
            dialog: None,
        }
    }

    pub fn push_log(&mut self, level: Level, text: String) {
        if level < Level::Info {
            return;
        }
        let tone = match level {
            Level::Error => Tone::Error,
            Level::Warn => Tone::Warn,
            _ if text.contains("asked to network-boot") || text.contains("installing") => Tone::Boot,
            _ if text.contains("disconnected") || text.starts_with("Store PC address") => Tone::Muted,
            _ => Tone::Good,
        };
        self.log.push_front(LogLine { time: crate::clock::now_hms(), tone, text });
        self.log.truncate(MAX_LOG_LINES);
    }

    pub fn machine(&self, conn: u64) -> Option<&Machine> {
        self.machines.iter().find(|m| m.conn == conn)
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
                // A PC that reconnects mid-install keeps its progress.
                let install = self.machines.iter().find(|m| m.info.id == info.id).and_then(|m| m.install.clone());
                self.machines.retain(|m| m.info.id != info.id);
                self.machines.push(Machine { conn, label, ip, info, status: None, online: true, install });
                self.machines.sort_by_key(Machine::label_number);
            }
            Event::MachineStatus { conn, text } => {
                let mut line = None;
                if let Some(m) = self.machines.iter_mut().find(|m| m.conn == conn) {
                    line = Some(if text == "Identified" { format!("{} identified", m.label) } else { format!("{}: {text}", m.label) });
                    m.status = Some(text);
                }
                if let Some(line) = line {
                    self.push_log(Level::Info, line);
                }
            }
            Event::MachineProgress { conn, step, steps, label, percent } => {
                if let Some(m) = self.machines.iter_mut().find(|m| m.conn == conn) {
                    m.install = Some(InstallState { step, steps, label, percent, done: None });
                }
            }
            Event::MachineInstallDone { conn, ok, message } => {
                if let Some(m) = self.machines.iter_mut().find(|m| m.conn == conn) {
                    let install = m.install.get_or_insert(InstallState { step: 0, steps: 0, label: String::new(), percent: None, done: None });
                    install.done = Some((ok, message));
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

    /// Why a PC can't be installed right now, if it can't.
    pub fn install_blocker(&self, m: &Machine) -> Option<&'static str> {
        if !m.online {
            Some("PC is offline")
        } else if m.installing() {
            Some("Already installing")
        } else if self.windows_image.is_none() {
            Some("Build the Windows image first")
        } else if !m.info.in_winpe && !self.demo {
            Some("Only PCs booted into WinPE")
        } else if m.info.disks.iter().all(|d| d.removable || d.bus == "USB") {
            Some("No internal disk found")
        } else {
            None
        }
    }

    pub fn open_install(&mut self, conn: u64) {
        let Some(m) = self.machine(conn) else { return };
        let fixed: Vec<u32> = m.info.disks.iter().filter(|d| !d.removable && d.bus != "USB").map(|d| d.number).collect();
        let editions = self.windows_image.as_ref().map(|i| i.editions.clone()).unwrap_or_default();
        self.dialog = Some(InstallDialog {
            conn,
            // Only pick for the technician when there's exactly one candidate.
            disk: if fixed.len() == 1 { fixed.first().copied() } else { None },
            edition: server::install::default_edition(&m.info, &editions),
            apps: self.apps.selection.iter().filter(|id| self.apps.cached.contains_key(*id)).cloned().collect(),
            confirmed: false,
        });
    }

    pub fn install_plan(&self, dialog: &InstallDialog) -> Option<InstallPlan> {
        let m = self.machine(dialog.conn)?;
        let image = self.windows_image.as_ref()?;
        server::install::build_plan(&m.info, dialog.disk?, dialog.edition, image, &self.apps.store, &dialog.apps).ok()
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

