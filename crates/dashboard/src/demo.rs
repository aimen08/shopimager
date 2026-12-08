//! `shopimager --demo`: sample data for screenshots and UI work. Starts no network services.

use std::net::Ipv4Addr;
use std::time::Instant;

use protocol::{DiskInfo, Firmware, MachineInfo, NicInfo};
use server::BootFiles;

use server::apps::CachedApp;
use server::images::WindowsImage;

use crate::state::{BootingPc, Download, InstallState, LogLine, Machine, State};
use crate::theme::Tone;

fn machine(conn: u64, manufacturer: &str, model: &str, serial: &str, ip_last: u8, key: &str, disk: &str) -> Machine {
    let mac = format!("3c:52:82:4f:1a:{ip_last:02x}");
    Machine {
        conn,
        label: format!("PC {conn}"),
        ip: Ipv4Addr::new(192, 168, 1, ip_last).into(),
        info: MachineInfo {
            id: format!("demo-{conn}"),
            manufacturer: manufacturer.into(),
            model: model.into(),
            serial: serial.into(),
            cpu: "Intel Core i5-1145G7".into(),
            ram_bytes: 16 * 1024 * 1024 * 1024,
            firmware: Firmware::Uefi,
            secure_boot: Some(true),
            firmware_key_last5: Some(key.into()),
            disks: vec![DiskInfo {
                number: 0,
                model: disk.into(),
                serial: "S4EVNF0N123456".into(),
                size_bytes: 512_110_190_592,
                bus: "NVMe".into(),
                removable: false,
            }],
            nics: vec![NicInfo { name: "Intel Ethernet I219-LM".into(), mac, ipv4: vec![format!("192.168.1.{ip_last}")] }],
            in_winpe: true,
            agent_version: env!("CARGO_PKG_VERSION").into(),
        },
        status: None,
        online: true,
        install: None,
    }
}

pub fn populate(state: &mut State) {
    // Generic paths, so screenshots never show the real user folder.
    state.data_dir = std::path::PathBuf::from(r"C:\ShopImager\data");
    state.ip = Some(Ipv4Addr::new(192, 168, 1, 2));
    state.link = Some("1 Gbps Ethernet".into());
    state.boot_files = Some(BootFiles { missing: Vec::new(), wim_bytes: 412_000_000, wim_modified: Some(std::time::SystemTime::now()) });
    state.windows_image = Some(WindowsImage {
        name: "Windows 11".into(),
        display_version: "26H2".into(),
        build: "26300.9974".into(),
        editions: vec!["Windows 11 Home".into(), "Windows 11 Pro".into()],
        language: "en-US".into(),
        path: r"D:\ShopImager\images\install.wim".into(),
        bytes: 5_870_000_000,
        built: "2026-12-07".into(),
        updates: vec!["KB5132061".into()],
    });
    for service in [server::Service::ProxyDhcp, server::Service::Tftp, server::Service::Discovery, server::Service::Control] {
        state.services.insert(service.name(), Ok("192.168.1.2".into()));
    }
    state.machines = vec![
        machine(1, "Dell", "Latitude 5420", "7XK2LM3", 41, "8HVX9", "Samsung PM991"),
        machine(2, "Dell", "Latitude 5420", "5R9D2N7", 42, "4K7M2", "Samsung PM991"),
        machine(3, "HP", "EliteBook 840 G8", "CND4257", 43, "Z9M4F", "KIOXIA KXG60ZNV"),
    ];
    // PC 2 also has a USB stick plugged in (the install window won't let you pick it).
    state.machines[1].info.disks.push(DiskInfo {
        number: 1,
        model: "SanDisk Cruzer".into(),
        serial: "4C530001".into(),
        size_bytes: 32_000_000_000,
        bus: "USB".into(),
        removable: true,
    });
    // PC 3 is mid-install in the demo.
    state.machines[2].install = Some(InstallState {
        step: 4,
        steps: 7,
        label: "Installing Windows 11 Pro".into(),
        percent: Some(47.0),
        done: None,
    });
    state.apps.selection = ["chrome", "7zip", "notepadplusplus", "vlc", "qbittorrent"].map(String::from).to_vec();
    let cached = |id: &str, version: &str, file: &str, bytes: u64| CachedApp {
        id: id.into(),
        version: version.into(),
        file: file.into(),
        bytes,
        installer_type: "wix".into(),
        command: "msiexec /i \"{file}\" /qn".into(),
    };
    state.apps.cached = [
        cached("chrome", "158.0.8127.108", "chrome.msi", 128_400_000),
        cached("7zip", "26.06", "7z.msi", 2_003_456),
        cached("notepadplusplus", "8.9.9.1", "npp.msi", 6_120_000),
    ]
    .into_iter()
    .map(|c| (c.id.clone(), c))
    .collect();
    state.apps.downloads.insert("vlc".into(), Download::Running(Some(45.0)));
    // Setup page: two steps done, the Windows image building.
    state.setup.tools_ready = true;
    state.setup.iso = Some(r"C:\Users\Shop\Downloads\Win11_26H2_English_x64.iso".into());
    state.setup.running = Some((crate::setup::Step::Image, Instant::now() - std::time::Duration::from_secs(1754)));
    state.setup.lines = [
        "Editions in the ISO: Windows 11 Home, Windows 11 Home N, Windows 11 Pro, Windows 11 Pro N, ...",
        "Exporting Windows 11 Home...",
        "Exporting Windows 11 Pro...",
        "Windows 11 26H2, build 26300.9457",
        "Latest update: 2026-11 Cumulative Update for Windows 11, version 26H2 for x64-based Systems (KB5132061)",
        "Adding KB5132061 to edition 1 of 2 (this takes a while)...",
    ]
    .map(String::from)
    .to_vec();
    state.booting = vec![BootingPc {
        mac: "a4:bb:6d:12:9f:03".into(),
        arch: "UEFI x64".into(),
        supported: true,
        ip: Some(Ipv4Addr::new(192, 168, 1, 57)),
        progress: Some((268_000_000, 412_000_000)),
        since: Instant::now(),
    }];
    let log = [
        ("14:32:07", Tone::Good, "PC 3 connected: HP EliteBook 840 G8"),
        ("14:31:54", Tone::Boot, "a4:bb:6d:12:9f:03 asked to network-boot (UEFI x64)"),
        ("14:31:44", Tone::Good, "Sent boot.wim (412 MB) to 192.168.1.57 in 9.8s"),
        ("14:30:21", Tone::Good, "PC 2 identified"),
        ("14:29:02", Tone::Good, "PC 2 connected: Dell Latitude 5420"),
        ("14:27:40", Tone::Good, "PC 1 connected: Dell Latitude 5420"),
        ("14:25:13", Tone::Muted, "Store PC address: 192.168.1.2"),
    ];
    state.log = log.into_iter().map(|(time, tone, text)| LogLine { time: time.into(), tone, text: text.into() }).collect();
}