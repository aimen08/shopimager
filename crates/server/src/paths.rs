use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Files the network boot needs, relative to the TFTP root. `scripts\build-winpe.ps1` creates them.
pub const REQUIRED_BOOT_FILES: [&str; 4] = ["bootmgfw.efi", "Boot/BCD", "Boot/boot.sdi", "Boot/boot.wim"];

#[derive(Clone, Debug)]
pub struct BootFiles {
    pub missing: Vec<&'static str>,
    pub wim_bytes: u64,
    pub wim_modified: Option<SystemTime>,
}

impl BootFiles {
    pub fn ready(&self) -> bool {
        self.missing.is_empty()
    }
}

pub fn check_boot_files(tftp_root: &Path) -> BootFiles {
    let missing = REQUIRED_BOOT_FILES.iter().copied().filter(|f| !tftp_root.join(f).is_file()).collect();
    let wim = std::fs::metadata(tftp_root.join("Boot/boot.wim")).ok();
    BootFiles {
        missing,
        wim_bytes: wim.as_ref().map(|m| m.len()).unwrap_or(0),
        wim_modified: wim.and_then(|m| m.modified().ok()),
    }
}

/// Where ShopImager keeps its data: `$SHOPIMAGER_DATA`, else `data\` in the source checkout the program was built
/// from (found by walking up from the .exe), else `data\` next to the .exe.
pub fn find_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SHOPIMAGER_DATA") {
        return PathBuf::from(dir);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    for dir in exe_dir.ancestors() {
        if dir.join("scripts").join("build-winpe.ps1").is_file() {
            return dir.join("data");
        }
    }
    exe_dir.join("data")
}