//! Setting up the store PC from inside the app: the three steps the scripts in scripts\ do, run elevated with
//! the copies of those scripts (and of the agent) that this executable carries.

use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use anyhow::bail;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

const SETUP_SCRIPT: &str = include_str!("../../../scripts/setup-store-pc.ps1");
const WINPE_SCRIPT: &str = include_str!("../../../scripts/build-winpe.ps1");
const IMAGE_SCRIPT: &str = include_str!("../../../scripts/build-windows-image.ps1");

/// The agent WinPE runs, bundled by scripts\build-release.ps1 (SHOPIMAGER_AGENT_EXE at build time).
#[cfg(shopimager_agent)]
static AGENT: &[u8] = include_bytes!(env!("SHOPIMAGER_AGENT_EXE"));
#[cfg(not(shopimager_agent))]
static AGENT: &[u8] = &[];

pub const WINDOWS_DOWNLOAD_PAGE: &str = "https://www.microsoft.com/software-download/windows11";
const ERROR_CANCELLED: u32 = 1223;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Step {
    Tools,
    WinPe,
    Image,
}

impl Step {
    fn script(self) -> (&'static str, &'static str) {
        match self {
            Step::Tools => ("setup-store-pc.ps1", SETUP_SCRIPT),
            Step::WinPe => ("build-winpe.ps1", WINPE_SCRIPT),
            Step::Image => ("build-windows-image.ps1", IMAGE_SCRIPT),
        }
    }

    pub fn log_path(self, data_dir: &Path) -> PathBuf {
        let name = match self {
            Step::Tools => "setup-store-pc.log",
            Step::WinPe => "build-winpe.log",
            Step::Image => "build-windows-image.log",
        };
        data_dir.join("logs").join(name)
    }

    pub fn ok_marker(self) -> &'static str {
        match self {
            Step::Tools => "SETUP OK",
            Step::WinPe => "WINPE OK",
            Step::Image => "WINDOWS IMAGE OK",
        }
    }
}

/// Windows ADK Deployment Tools and the WinPE add-on.
pub fn adk_installed() -> bool {
    let base = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let adk = PathBuf::from(base).join(r"Windows Kits\10\Assessment and Deployment Kit");
    adk.join(r"Deployment Tools\amd64\DISM\dism.exe").is_file()
        && adk.join(r"Windows Preinstallation Environment\amd64\en-us\winpe.wim").is_file()
}

/// The setup script records which exe it opened the firewall for; moving ShopImager.exe needs a re-run.
pub fn firewall_ready(data_dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(data_dir.join("setup.json")) else { return false };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return false };
    let recorded = json.get("firewallFor").and_then(|v| v.as_str()).unwrap_or("");
    if recorded.is_empty() {
        // Set up from the source checkout: the rules cover target\debug and target\release.
        return true;
    }
    let current = std::env::current_exe().ok().map(|p| p.display().to_string()).unwrap_or_default();
    recorded.eq_ignore_ascii_case(&current)
}

pub fn tools_ready(data_dir: &Path) -> bool {
    adk_installed() && firewall_ready(data_dir)
}

/// Where WinPE gets its agent from: the copy bundled in this exe, or (development builds) the one built next to it.
pub fn agent_path(data_dir: &Path) -> anyhow::Result<PathBuf> {
    if !AGENT.is_empty() {
        let path = data_dir.join("bin").join("shopimager-agent.exe");
        if std::fs::read(&path).ok().as_deref() != Some(AGENT) {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, AGENT)?;
        }
        return Ok(path);
    }
    let sibling = std::env::current_exe()?.with_file_name("shopimager-agent.exe");
    if sibling.is_file() {
        return Ok(sibling);
    }
    bail!("this build of ShopImager doesn't include the agent; build it with scripts\\build-release.ps1")
}

/// Windows images built before (by this or another copy of ShopImager), found on internal drives at
/// X:\ShopImager\images\manifest.json, where scripts\build-windows-image.ps1 puts them by default.
pub fn existing_images() -> Vec<(PathBuf, server::images::WindowsImage)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_FIXED: u32 = 3;
    let drives = unsafe { GetLogicalDrives() };
    ('C'..='Z')
        .filter(|c| drives & (1 << (*c as u32 - 'A' as u32)) != 0)
        .filter(|c| unsafe { GetDriveTypeW(wide(&format!("{c}:\\")).as_ptr()) } == DRIVE_FIXED)
        .filter_map(|c| {
            let manifest = PathBuf::from(format!("{c}:\\ShopImager\\images\\manifest.json"));
            let text = std::fs::read_to_string(&manifest).ok()?;
            let image: server::images::WindowsImage = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
            Path::new(&image.path).is_file().then_some((manifest, image))
        })
        .collect()
}

/// Uses an image found by [`existing_images`]: copies its manifest to data\windows-image.json.
pub fn adopt_image(data_dir: &Path, manifest: &Path) -> std::io::Result<()> {
    std::fs::copy(manifest, data_dir.join("windows-image.json")).map(|_| ())
}

/// A step running as administrator.
pub struct Running {
    process: isize,
    pub log: PathBuf,
}

// The process handle is only used from the thread that waits on it.
unsafe impl Send for Running {}

impl Running {
    /// The exit code once the script has finished.
    pub fn wait(&self, milliseconds: u32) -> Option<u32> {
        let handle = self.process as HANDLE;
        if unsafe { WaitForSingleObject(handle, milliseconds) } != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 1u32;
        unsafe { GetExitCodeProcess(handle, &mut code) };
        Some(code)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.process as HANDLE) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Writes the step's script into data\scripts and runs it with Windows PowerShell as administrator (the UAC
/// prompt appears in front of ShopImager). `args` are passed as `-Name "value"` or, without a value, `-Name`.
pub fn launch(step: Step, data_dir: &Path, args: &[(&str, Option<String>)]) -> Result<Running, String> {
    let (name, text) = step.script();
    let scripts = data_dir.join("scripts");
    std::fs::create_dir_all(&scripts).map_err(|e| e.to_string())?;
    let script = scripts.join(name);
    // A UTF-8 byte order mark keeps Windows PowerShell 5.1 from reading the file as ANSI.
    std::fs::write(&script, format!("\u{feff}{}", text.replace("\r\n", "\n").replace('\n', "\r\n"))).map_err(|e| e.to_string())?;
    let log = step.log_path(data_dir);
    let _ = std::fs::create_dir_all(log.parent().unwrap());
    let _ = std::fs::remove_file(&log);

    let mut params = format!("-NoProfile -ExecutionPolicy Bypass -File \"{}\"", script.display());
    for (key, value) in args {
        params.push_str(&format!(" -{key}"));
        if let Some(value) = value {
            params.push_str(&format!(" \"{}\"", value.trim_end_matches('\\')));
        }
    }
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let powershell = wide(&format!(r"{windir}\System32\WindowsPowerShell\v1.0\powershell.exe"));
    let verb = wide("runas");
    let params = wide(&params);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = powershell.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = 0; // SW_HIDE: progress shows in ShopImager instead
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = unsafe { GetLastError() };
        return Err(if error == ERROR_CANCELLED {
            "The administrator prompt was cancelled.".into()
        } else {
            format!("Couldn't start PowerShell as administrator (error {error}).")
        });
    }
    if info.hProcess == null_mut() {
        return Err("Windows didn't return the PowerShell process.".into());
    }
    Ok(Running { process: info.hProcess as isize, log })
}

/// The last `count` useful lines of a script's transcript (UTF-8 or UTF-16), without the transcript header.
pub fn log_tail(path: &Path, count: usize) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string()
    };
    const HEADER: [&str; 20] = [
        "****", "PowerShell transcript", "Start time", "End time", "Username", "RunAs User", "Configuration Name",
        "Machine:", "Host Application", "Process ID", "PSVersion", "PSEdition", "GitCommitId", "OS:", "Platform:",
        "PSCompatibleVersions", "PSRemotingProtocolVersion", "SerializationVersion", "WSManStackVersion", "BuildVersion",
    ];
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .filter(|l| {
            let t = l.trim_start();
            !HEADER.iter().any(|h| t.starts_with(h))
                && !t.contains("PowerShell transcript")
                && !t.starts_with("CLRVersion")
                && !t.starts_with("Transcript started")
        })
        .collect();
    lines[lines.len().saturating_sub(count)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_transcripts_without_the_header() {
        let dir = std::env::temp_dir().join(format!("shopimager-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.log");
        std::fs::write(&path, "\u{feff}**********************\r\nWindows PowerShell transcript start\r\nStart time: 2026\r\nUsername: X\r\n**********************\r\nMounting WinPE...\r\n\r\nWINPE OK: 336 MB\r\n").unwrap();
        assert_eq!(log_tail(&path, 5), vec!["Mounting WinPE...", "WINPE OK: 336 MB"]);
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("Exporting Windows 11 Home...\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        std::fs::write(&path, utf16).unwrap();
        assert_eq!(log_tail(&path, 5), vec!["Exporting Windows 11 Home..."]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bundled_scripts_are_ascii() {
        for (name, text) in [Step::Tools, Step::WinPe, Step::Image].map(Step::script) {
            assert!(text.is_ascii(), "{name} must stay ASCII for Windows PowerShell 5.1");
        }
    }
}