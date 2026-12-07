//! Messages shared by the store PC (dashboard/server) and the agent that runs on client PCs inside WinPE.
//!
//! Transport: the agent finds the store PC with a UDP broadcast on [`DISCOVERY_PORT`], then opens a TCP
//! connection to [`CONTROL_PORT`]. Every message is one line of JSON.

use serde::{Deserialize, Serialize};

pub const DISCOVERY_PORT: u16 = 47800;
pub const CONTROL_PORT: u16 = 47801;
/// Broadcast by the agent to find the store PC.
pub const DISCOVERY_REQUEST: &[u8] = b"SHOPIMAGER-DISCOVER/1";
/// The store PC answers with this prefix followed by its control port, e.g. `SHOPIMAGER-SERVER/1 47801`.
pub const DISCOVERY_REPLY_PREFIX: &str = "SHOPIMAGER-SERVER/1 ";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Firmware {
    Uefi,
    Bios,
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DiskInfo {
    /// The N in \\.\PhysicalDriveN (and diskpart's "select disk N").
    pub number: u32,
    pub model: String,
    pub serial: String,
    pub size_bytes: u64,
    /// "NVMe", "SATA", "USB", ...
    pub bus: String,
    pub removable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct NicInfo {
    pub name: String,
    /// aa:bb:cc:dd:ee:ff
    pub mac: String,
    pub ipv4: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct MachineInfo {
    /// Stable id: SMBIOS UUID when the firmware has a real one, otherwise the first MAC address.
    pub id: String,
    pub manufacturer: String,
    pub model: String,
    pub serial: String,
    pub cpu: String,
    pub ram_bytes: u64,
    pub firmware: Firmware,
    pub secure_boot: Option<bool>,
    /// The Windows product key stored in the firmware (ACPI MSDM table), if any. Only the last 5 characters are sent.
    pub firmware_key_last5: Option<String>,
    pub disks: Vec<DiskInfo>,
    pub nics: Vec<NicInfo>,
    /// True when the agent runs inside WinPE. Destructive commands are refused anywhere else.
    pub in_winpe: bool,
    pub agent_version: String,
}

/// Agent → store PC.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentMessage {
    Hello { info: MachineInfo },
    Status { text: String },
    Pong,
}

/// Store PC → agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Sent after Hello: the label shown on the client's screen and in the dashboard, e.g. "PC 3".
    Welcome { label: String },
    /// Flash the label on the client's screen so the technician can find it.
    Identify,
    Reboot,
    Shutdown,
    Ping,
}

/// One JSON line, newline included.
pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    let mut line = serde_json::to_vec(message).expect("protocol messages always serialize");
    line.push(b'\n');
    line
}

pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> Result<T, serde_json::Error> {
    serde_json::from_str(line.trim_end())
}

/// 512110190592 → "512 GB" (decimal units, like disk labels).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 || value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Installed memory the way it's sold: 17179869184 → "16 GB".
pub fn format_ram(bytes: u64) -> String {
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gib >= 1.0 { format!("{} GB", gib.round()) } else { format!("{} MB", (bytes / (1024 * 1024))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_as_json_lines() {
        let msg = ServerMessage::Welcome { label: "PC 3".into() };
        let line = encode(&msg);
        assert_eq!(line.last(), Some(&b'\n'));
        let text = String::from_utf8(line).unwrap();
        assert_eq!(text, "{\"type\":\"welcome\",\"label\":\"PC 3\"}\n");
        assert_eq!(decode::<ServerMessage>(&text).unwrap(), msg);
    }

    #[test]
    fn formats_disk_sizes() {
        assert_eq!(format_bytes(512_110_190_592), "512 GB");
        assert_eq!(format_bytes(1_000_204_886_016), "1.0 TB");
        assert_eq!(format_bytes(16_000_000_000), "16.0 GB");
        assert_eq!(format_bytes(900), "900 B");
    }
}