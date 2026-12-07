//! Building an [`InstallPlan`] for one PC (shared by the window and the headless server).

use anyhow::{Context, bail};
use protocol::{InstallPlan, MachineInfo};

use crate::apps::AppStore;
use crate::images::{WindowsImage, short_edition, store_time_zone};

/// Business lines usually ship with Pro keys, consumer lines with Home. The technician can change it.
pub fn default_edition(info: &MachineInfo, editions: &[String]) -> usize {
    let business = [
        "latitude", "precision", "optiplex", "vostro", "elitebook", "probook", "zbook", "elitedesk", "prodesk", "thinkpad",
        "thinkcentre", "thinkstation", "travelmate", "expertbook", "surface",
    ];
    let model = format!("{} {}", info.manufacturer, info.model).to_ascii_lowercase();
    let want = if business.iter().any(|b| model.contains(b)) { "Pro" } else { "Home" };
    editions.iter().position(|e| short_edition(e) == want).unwrap_or(0)
}

/// "PC-" plus the serial number, as Windows allows it (15 characters: letters, digits, hyphens).
pub fn computer_name(info: &MachineInfo) -> String {
    let serial: String = info.serial.chars().filter(char::is_ascii_alphanumeric).collect();
    let tail = if serial.is_empty() || info.serial == "Unknown" {
        info.nics.first().map(|n| n.mac.replace(':', "")).unwrap_or_default()
    } else {
        serial
    };
    format!("PC-{}", tail.to_uppercase()).chars().take(15).collect()
}

/// The plan for installing `edition` (index into the image's editions) on `disk`, with these apps.
pub fn build_plan(
    info: &MachineInfo,
    disk: u32,
    edition: usize,
    image: &WindowsImage,
    store: &AppStore,
    app_ids: &[String],
) -> anyhow::Result<InstallPlan> {
    let target = info.disks.iter().find(|d| d.number == disk).with_context(|| format!("this PC has no disk {disk}"))?;
    if target.removable || target.bus == "USB" {
        bail!("disk {disk} is removable");
    }
    let edition_name = image.editions.get(edition).with_context(|| format!("the image has no edition {}", edition + 1))?.clone();
    Ok(InstallPlan {
        disk,
        disk_bytes: target.size_bytes,
        edition_index: edition as u32 + 1,
        edition_name,
        image_bytes: image.bytes,
        user_name: "User".into(),
        computer_name: computer_name(info),
        time_zone: store_time_zone(),
        locale: if image.language.is_empty() { "en-US".into() } else { image.language.clone() },
        apps: store.payloads(app_ids),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{DiskInfo, Firmware, NicInfo};

    fn info(model: &str, serial: &str) -> MachineInfo {
        MachineInfo {
            id: "x".into(),
            manufacturer: "Dell Inc.".into(),
            model: model.into(),
            serial: serial.into(),
            cpu: String::new(),
            ram_bytes: 0,
            firmware: Firmware::Uefi,
            secure_boot: Some(true),
            firmware_key_last5: None,
            disks: vec![
                DiskInfo { number: 0, model: "SSD".into(), serial: String::new(), size_bytes: 512_000_000_000, bus: "NVMe".into(), removable: false },
                DiskInfo { number: 1, model: "Stick".into(), serial: String::new(), size_bytes: 32_000_000_000, bus: "USB".into(), removable: true },
            ],
            nics: vec![NicInfo { name: String::new(), mac: "a4:bb:6d:12:9f:03".into(), ipv4: vec![] }],
            in_winpe: true,
            agent_version: String::new(),
        }
    }

    #[test]
    fn names_and_editions() {
        let editions = vec!["Windows 11 Home".to_string(), "Windows 11 Pro".to_string()];
        assert_eq!(default_edition(&info("Latitude 5420", "X"), &editions), 1);
        assert_eq!(default_edition(&info("Inspiron 15 3520", "X"), &editions), 0);
        assert_eq!(computer_name(&info("x", "5R9D2N7")), "PC-5R9D2N7");
        assert_eq!(computer_name(&info("x", "Unknown")), "PC-A4BB6D129F03");
        assert_eq!(computer_name(&info("x", "ABCDEFGHIJKLMNOP")).len(), 15);
    }

    #[test]
    fn refuses_usb_disks() {
        let image = WindowsImage {
            name: "Windows 11".into(),
            display_version: "26H2".into(),
            build: String::new(),
            editions: vec!["Windows 11 Home".into(), "Windows 11 Pro".into()],
            language: "en-US".into(),
            path: String::new(),
            bytes: 1,
            built: String::new(),
            updates: vec![],
        };
        let store = AppStore { dir: std::env::temp_dir().join("shopimager-plan-test") };
        assert!(build_plan(&info("x", "y"), 1, 0, &image, &store, &[]).is_err());
        let plan = build_plan(&info("x", "y"), 0, 1, &image, &store, &[]).unwrap();
        assert_eq!((plan.disk, plan.edition_index, plan.edition_name.as_str()), (0, 2, "Windows 11 Pro"));
    }
}