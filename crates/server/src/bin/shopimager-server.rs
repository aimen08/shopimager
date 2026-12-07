//! The store PC services without the window, printing every event. Useful for testing and troubleshooting.
//!
//!   shopimager-server [--ip 192.168.1.2] [--data C:\path\to\data]
//!
//! Type `identify N`, `reboot N` or `shutdown N` to send a command to connection N.

use std::io::BufRead;
use std::path::PathBuf;

use anyhow::{Context, bail};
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
    let mut handle = server::start(server::Config { bind_ip, data_dir });

    let commands = handle.commands.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let mut words = line.split_whitespace();
            let (Some(verb), Some(Ok(conn))) = (words.next(), words.next().map(str::parse::<u64>)) else {
                eprintln!("commands: identify N | reboot N | shutdown N");
                continue;
            };
            let command = match verb {
                "identify" => Command::Identify { conn },
                "reboot" => Command::Reboot { conn },
                "shutdown" => Command::Shutdown { conn },
                _ => {
                    eprintln!("commands: identify N | reboot N | shutdown N");
                    continue;
                }
            };
            let _ = commands.send(command);
        }
    });

    while let Some(event) = handle.events.blocking_recv() {
        match event {
            Event::Log { level, text } => println!("[{}] {text}", level.label()),
            Event::BootProgress { ip, file, sent, total } => {
                println!("[progress] {ip} {file} {}%", sent * 100 / total.max(1))
            }
            Event::MachineConnected { conn, label, ip, info } => {
                println!("[connected] connection {conn} = {label} at {ip}");
                println!("{}", serde_json::to_string_pretty(&info).unwrap_or_default());
            }
            other => println!("[event] {other:?}"),
        }
    }
    Ok(())
}