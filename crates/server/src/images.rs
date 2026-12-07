//! The Windows image built by scripts\build-windows-image.ps1, described in data\windows-image.json.

use std::path::Path;

use serde::Deserialize;

#[derive(Deserialize, Clone, Debug)]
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

    /// "Windows 11 26H2 · Home, Pro"
    pub fn short(&self) -> String {
        let editions: Vec<&str> = self.editions.iter().map(|e| short_edition(e)).collect();
        let name = if self.display_version.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.display_version)
        };
        format!("{name} · {}", editions.join(", "))
    }
}

/// "Windows 11 Pro" → "Pro"
pub fn short_edition(edition: &str) -> &str {
    edition.trim_start_matches("Windows 11 ").trim_start_matches("Windows 10 ")
}

/// The store PC's Windows time zone id ("W. Europe Standard Time"), used for the PCs it installs.
pub fn store_time_zone() -> String {
    use windows_sys::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
    let mut info: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    unsafe { GetDynamicTimeZoneInformation(&mut info) };
    let key = &info.TimeZoneKeyName;
    let len = key.iter().position(|c| *c == 0).unwrap_or(key.len());
    let name = String::from_utf16_lossy(&key[..len]);
    if name.is_empty() { "UTC".into() } else { name }
}