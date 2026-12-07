//! What the technician sees on the client PC's screen.

use std::io::Write;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use protocol::{Firmware, MachineInfo, format_bytes, format_ram};
use windows_sys::Win32::System::Console::{
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleMode,
    SetConsoleTitleW,
};

static COLORS: AtomicBool = AtomicBool::new(false);

pub fn init(title: &str) {
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    unsafe {
        SetConsoleTitleW(title.as_ptr());
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(out, &mut mode) != 0
            && SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
        {
            COLORS.store(true, Ordering::Relaxed);
        }
    }
}

fn style(code: &'static str) -> &'static str {
    if COLORS.load(Ordering::Relaxed) { code } else { "" }
}

fn clear() {
    if COLORS.load(Ordering::Relaxed) {
        print!("\x1b[2J\x1b[3J\x1b[H");
    } else {
        let _ = std::process::Command::new("cmd").args(["/c", "cls"]).status();
    }
}

pub fn print_summary(info: &MachineInfo) {
    let (bold, dim, yellow, reset) = (style("\x1b[1m"), style("\x1b[90m"), style("\x1b[93m"), style("\x1b[0m"));
    println!();
    println!("  {bold}{} {}{reset}   {dim}serial {}{reset}", info.manufacturer, info.model, info.serial);
    let firmware = match info.firmware {
        Firmware::Uefi => "UEFI",
        Firmware::Bios => "legacy BIOS",
        Firmware::Unknown => "unknown firmware",
    };
    let secure_boot = match info.secure_boot {
        Some(true) => ", Secure Boot on",
        Some(false) => ", Secure Boot off",
        None => "",
    };
    println!("  {}, {} RAM, {firmware}{secure_boot}", info.cpu, format_ram(info.ram_bytes));
    match &info.firmware_key_last5 {
        Some(last5) => println!("  Windows key in firmware: yes (ends in {last5})"),
        None => println!("  Windows key in firmware: no"),
    }
    if info.disks.is_empty() {
        println!("  {yellow}No disks found. On Intel PCs the SSD may need the Intel RST/VMD driver added to WinPE.{reset}");
    }
    for disk in &info.disks {
        let removable = if disk.removable { ", removable" } else { "" };
        println!("  Disk {}: {} {} ({}{removable})", disk.number, disk.model, format_bytes(disk.size_bytes), disk.bus);
    }
    for nic in &info.nics {
        let ips = if nic.ipv4.is_empty() { "no address yet".to_string() } else { nic.ipv4.join(", ") };
        println!("  {dim}Network: {} {} {ips}{reset}", nic.name, nic.mac);
    }
    println!();
    let _ = std::io::stdout().flush();
}

pub fn show_label(label: &str, info: &MachineInfo, server: IpAddr) {
    draw(label, info, server, false);
}

/// Blinks the label (and beeps) so the technician can find this PC among others.
pub fn flash_label(label: &str, info: &MachineInfo, server: IpAddr) {
    for i in 0..8 {
        draw(label, info, server, i % 2 == 0);
        if i % 2 == 0 {
            print!("\x07");
            let _ = std::io::stdout().flush();
        }
        std::thread::sleep(Duration::from_millis(350));
    }
    draw(label, info, server, false);
}

fn draw(label: &str, info: &MachineInfo, server: IpAddr, inverted: bool) {
    clear();
    let (green, reset) = (style("\x1b[92m"), style("\x1b[0m"));
    let highlight = if inverted { style("\x1b[7m") } else { "" };
    println!();
    for row in big_text(label) {
        println!("  {green}{highlight}{row}{reset}");
    }
    print_summary(info);
    println!("  Connected to the store PC at {server}. Waiting for instructions...");
    let _ = std::io::stdout().flush();
}

pub fn show_install_start(label: &str, plan: &protocol::InstallPlan) {
    clear();
    let (bold, yellow, reset) = (style("\x1b[1m"), style("\x1b[93m"), style("\x1b[0m"));
    println!();
    for row in big_text(label) {
        println!("  {}{row}{reset}", style("\x1b[96m"));
    }
    println!();
    println!("  {bold}Installing {} on disk {}{reset}", plan.edition_name, plan.disk);
    println!("  {yellow}Don't turn this PC off. It restarts by itself when it's done.{reset}");
    println!();
}

pub fn show_install_progress(step: u32, steps: u32, text: &str, percent: Option<f32>) {
    let bar = match percent {
        Some(p) => {
            let filled = ((p / 100.0) * 30.0).round().clamp(0.0, 30.0) as usize;
            format!(" [{}{}] {:>5.1}%", "#".repeat(filled), ".".repeat(30 - filled), p)
        }
        None => String::new(),
    };
    print!("\r  Step {step} of {steps}: {text:<38}{bar}   ");
    if percent.is_none() || percent.is_some_and(|p| p >= 100.0) {
        println!();
    }
    let _ = std::io::stdout().flush();
}

pub fn show_install_result(ok: bool, message: &str) {
    let (color, reset) = (if ok { style("\x1b[92m") } else { style("\x1b[91m") }, style("\x1b[0m"));
    println!();
    println!("  {color}{}{reset}", if ok { "Done." } else { "Install failed." });
    println!("  {message}");
    let _ = std::io::stdout().flush();
}

const GLYPH_ROWS: usize = 5;

fn glyph(c: char) -> [&'static str; GLYPH_ROWS] {
    match c.to_ascii_uppercase() {
        'P' => ["#### ", "#   #", "#### ", "#    ", "#    "],
        'C' => [" ####", "#    ", "#    ", "#    ", " ####"],
        '0' => [" ### ", "#   #", "#   #", "#   #", " ### "],
        '1' => ["  #  ", " ##  ", "  #  ", "  #  ", " ### "],
        '2' => [" ### ", "#   #", "  ## ", " #   ", "#####"],
        '3' => ["#### ", "    #", " ### ", "    #", "#### "],
        '4' => ["#   #", "#   #", "#####", "    #", "    #"],
        '5' => ["#####", "#    ", "#### ", "    #", "#### "],
        '6' => [" ### ", "#    ", "#### ", "#   #", " ### "],
        '7' => ["#####", "    #", "   # ", "  #  ", "  #  "],
        '8' => [" ### ", "#   #", " ### ", "#   #", " ### "],
        '9' => [" ### ", "#   #", " ####", "    #", " ### "],
        _ => ["  ", "  ", "  ", "  ", "  "],
    }
}

#[cfg(test)]
pub(crate) fn big_text_for_test(text: &str) -> Vec<String> {
    big_text(text)
}

/// "PC 3" in 5-row block letters, each pixel two characters wide so it looks square.
fn big_text(text: &str) -> Vec<String> {
    (0..GLYPH_ROWS)
        .map(|row| {
            text.chars()
                .map(|c| glyph(c)[row].chars().map(|p| if p == '#' { "\u{2588}\u{2588}" } else { "  " }).collect::<String>())
                .collect::<Vec<_>>()
                .join("  ")
        })
        .collect()
}