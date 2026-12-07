//! The store PC services without the window, printing every event. Useful for testing and troubleshooting.
//!
//!   shopimager-server [--ip 192.168.1.2] [--data C:\path\to\data]
//!
//! Commands (type them while it runs; N is the connection number printed when a PC connects):
//!   identify N | reboot N | shutdown N
//!   apps                      list the app catalog, what's selected and what's downloaded
//!   download [id ...]         download apps (default: the selected ones that aren't downloaded)
//!   install N DISK [EDITION]  erase DISK on PC N and install Windows (EDITION: 1 = first in the image)

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, bail};
use protocol::MachineInfo;
use server::apps::{AppStore, catalog};
use server::images::WindowsImage;
use server::{Command, Event};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut ip, mut data) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ip" => ip = Some(args.next().context("--ip needs an address")?.parse().context("bad --ip")?),
            "--data" => data = Some(PathBuf::from(args.next().context("--data needs a folder")?)),
            "-h" | "--help" => {
                println!("usage: shopimager-server [--ip <store PC address>] [--data <data folder>]");
                return Ok(());
            }
            other => bail!("unknown argument {other} (try --help)"),
        }
    }
    let bind_ip = match ip {
        Some(ip) => ip,
        None => server::detect_lan_ip()?,
    };
    let data_dir = data.unwrap_or_else(server::paths::find_data_dir);
    let mut handle = server::start(server::Config { bind_ip, data_dir: data_dir.clone() });
    let machines: Arc<Mutex<HashMap<u64, MachineInfo>>> = Arc::default();

    let commands = handle.commands.clone();
    let known = machines.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Err(e) = run_command(&line, &commands, &known, &data_dir) {
                eprintln!("{e:#}");
            }
        }
    });

    while let Some(event) = handle.events.blocking_recv() {
        match event {
            Event::Log { level, text } => println!("[{}] {text}", level.label()),
            Event::BootProgress { ip, file, sent, total } => {
                println!("[progress] {ip} {file} {}%", sent * 100 / total.max(1))
            }
            Event::MachineConnected { conn, label, ip, info } => {
                println!("[connected] connection {conn} = {label} at {ip}: {} {}", info.manufacturer, info.model);
                for disk in &info.disks {
                    println!("    disk {}: {} {} {}", disk.number, disk.model, protocol::format_bytes(disk.size_bytes), disk.bus);
                }
                machines.lock().unwrap().insert(conn, info);
            }
            Event::MachineProgress { conn, step, steps, label, percent } => match percent {
                Some(p) => println!("[install {conn}] {step}/{steps} {label} {p:.0}%"),
                None => println!("[install {conn}] {step}/{steps} {label}"),
            },
            Event::MachineInstallDone { conn, ok, message } => {
                println!("[install {conn}] {}: {message}", if ok { "DONE" } else { "FAILED" })
            }
            other => println!("[event] {other:?}"),
        }
    }
    Ok(())
}

fn run_command(
    line: &str,
    commands: &tokio::sync::mpsc::UnboundedSender<Command>,
    machines: &Mutex<HashMap<u64, MachineInfo>>,
    data_dir: &std::path::Path,
) -> anyhow::Result<()> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let number = |i: usize| -> anyhow::Result<u64> { words.get(i).context("missing number")?.parse().context("not a number") };
    let store = AppStore::new(data_dir);
    match words.first().copied() {
        Some("identify") => commands.send(Command::Identify { conn: number(1)? })?,
        Some("reboot") => commands.send(Command::Reboot { conn: number(1)? })?,
        Some("shutdown") => commands.send(Command::Shutdown { conn: number(1)? })?,
        Some("apps") => {
            let (cached, selection) = (store.cached(), store.selection());
            for app in catalog() {
                let mark = if selection.contains(&app.id) { "[x]" } else { "[ ]" };
                let state = cached.get(&app.id).map(|c| format!("{} {} ({})", c.version, protocol::format_bytes(c.bytes), c.installer_type));
                println!("{mark} {:<16} {:<28} {}", app.id, app.name, state.unwrap_or_else(|| "not downloaded".into()));
            }
        }
        Some("download") => {
            let ids: Vec<String> = if words.len() > 1 {
                words[1..].iter().map(|s| s.to_string()).collect()
            } else {
                let cached = store.cached();
                store.selection().into_iter().filter(|id| !cached.contains_key(id)).collect()
            };
            for id in ids {
                let app = catalog().into_iter().find(|a| a.id == id).with_context(|| format!("no app {id}"))?;
                println!("downloading {}...", app.name);
                match store.download(&app, |_| {}) {
                    Ok(c) => println!("  {} {} {} -> {}", app.name, c.version, protocol::format_bytes(c.bytes), c.command),
                    Err(e) => println!("  {} failed: {e:#}", app.name),
                }
            }
        }
        Some("install") => {
            let conn = number(1)?;
            let disk = number(2)? as u32;
            let info = machines.lock().unwrap().get(&conn).cloned().context("no such connection")?;
            let image = WindowsImage::load(data_dir).context("no Windows image (build it first)")?;
            let edition = match words.get(3) {
                Some(e) => e.parse::<usize>()?.checked_sub(1).context("editions start at 1")?,
                None => server::install::default_edition(&info, &image.editions),
            };
            let cached = store.cached();
            let apps: Vec<String> = store.selection().into_iter().filter(|id| cached.contains_key(id)).collect();
            let plan = server::install::build_plan(&info, disk, edition, &image, &store, &apps)?;
            println!("installing {} on disk {} of connection {conn} with {} apps", plan.edition_name, plan.disk, plan.apps.len());
            commands.send(Command::Install { conn, plan })?;
        }
        _ => eprintln!("commands: identify N | reboot N | shutdown N | apps | download [id ...] | install N DISK [EDITION]"),
    }
    Ok(())
}