//! Messages shared by the store PC (dashboard/server) and the agent that runs on client PCs inside WinPE.
//!
//! Transport: the agent finds the store PC with a UDP broadcast on [`DISCOVERY_PORT`], then opens a TCP
//! connection to [`CONTROL_PORT`]. Every message is one line of JSON.

use serde::{Deserialize, Serialize};

pub const DISCOVERY_PORT: u16 = 47800;
pub const CONTROL_PORT: u16 = 47801;
/// Sends the Windows image and app installers to agents (see [`FileRequest`]).
pub const FILE_PORT: u16 = 47802;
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

/// An app installer the agent copies onto the new Windows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppPayload {
    pub id: String,
    pub name: String,
    /// Path to request from the file server, e.g. `apps/7zip/7-Zip_26.06_Machine_X64_wix_en-US.msi`.
    pub file: String,
    pub bytes: u64,
    /// Silent install command line. `{file}` is replaced with the installer's path on the new Windows.
    pub command: String,
}

/// Everything the agent needs to install Windows on one PC.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InstallPlan {
    /// The N in \\.\PhysicalDriveN. The disk is erased.
    pub disk: u32,
    /// The size the dashboard showed for that disk. The agent refuses to touch the disk if it differs, so a
    /// renumbered disk can never be erased by mistake.
    pub disk_bytes: u64,
    /// 1-based index of the edition inside the image (e.g. 1 = Home, 2 = Pro).
    pub edition_index: u32,
    pub edition_name: String,
    pub image_bytes: u64,
    pub user_name: String,
    pub computer_name: String,
    /// Windows time zone id, e.g. "W. Europe Standard Time".
    pub time_zone: String,
    /// e.g. "en-US"
    pub locale: String,
    pub apps: Vec<AppPayload>,
}

/// Agent → store PC.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentMessage {
    Hello { info: MachineInfo },
    Status { text: String },
    /// Install progress: step `step` of `steps`, with a percentage when the step has one.
    Progress { step: u32, steps: u32, label: String, percent: Option<f32> },
    InstallDone { ok: bool, message: String },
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
    Install { plan: InstallPlan },
    Ping,
}

/// First line an agent sends on [`FILE_PORT`]. The store PC answers with a [`FileResponse`] line, then (if
/// found) the file's bytes from `offset` to the end.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FileRequest {
    /// "image" for the Windows image, or "apps/<id>/<file>".
    pub path: String,
    pub offset: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FileResponse {
    /// Total size of the file (not just the part being sent).
    pub size: Option<u64>,
    pub error: Option<String>,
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