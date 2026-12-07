//! Apps installed on every new Windows: the catalog, the store PC's installer cache (filled with
//! `winget download`), and the silent install command for each installer.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use protocol::AppPayload;
use serde::{Deserialize, Serialize};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Deserialize, Clone, Debug)]
pub struct CatalogApp {
    pub id: String,
    pub name: String,
    pub category: String,
    pub winget: String,
    /// Embedded asset path, e.g. "icons/apps/googlechrome.svg".
    pub icon: String,
    /// Single-color glyph to tint with `color` (otherwise a full-color logo).
    #[serde(default)]
    pub mono: bool,
    /// "#4285F4"
    pub color: String,
    #[serde(default)]
    pub default: bool,
    /// Replaces the switches worked out from the installer type, for installers winget doesn't describe well.
    #[serde(default)]
    pub silent: Option<String>,
}

impl CatalogApp {
    pub fn color_u32(&self) -> u32 {
        u32::from_str_radix(self.color.trim_start_matches('#'), 16).unwrap_or(0xA3ADBD)
    }
}

pub fn catalog() -> Vec<CatalogApp> {
    serde_json::from_str(include_str!("../apps.json")).expect("apps.json is valid")
}

/// Category order on the Apps page.
pub const CATEGORIES: [&str; 8] = ["Browsers", "Utilities", "Media", "Internet", "Documents", "Security", "Gaming", "Runtimes"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CachedApp {
    pub id: String,
    pub version: String,
    /// File name inside data\apps\<id>\.
    pub file: String,
    pub bytes: u64,
    pub installer_type: String,
    /// Silent install command; `{file}` stands for the installer's path.
    pub command: String,
}

/// data\apps: one folder per app, plus cache.json (what's downloaded) and selection.json (what's ticked).
#[derive(Clone)]
pub struct AppStore {
    pub dir: PathBuf,
}

impl AppStore {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("apps") }
    }

    pub fn cached(&self) -> BTreeMap<String, CachedApp> {
        std::fs::read_to_string(self.dir.join("cache.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save_cached(&self, cached: &BTreeMap<String, CachedApp>) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("cache.json"), serde_json::to_string_pretty(cached)?)?;
        Ok(())
    }

    /// The ticked apps; the catalog's defaults until the technician changes them.
    pub fn selection(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("selection.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_else(|| catalog().into_iter().filter(|a| a.default).map(|a| a.id).collect())
    }

    pub fn save_selection(&self, ids: &[String]) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("selection.json"), serde_json::to_string_pretty(ids)?)?;
        Ok(())
    }

    /// Downloads the app's machine-wide x64 installer with winget into data\apps\<id>\ and records it.
    /// `progress` gets a percentage when winget reports one.
    pub fn download(&self, app: &CatalogApp, mut progress: impl FnMut(Option<f32>)) -> anyhow::Result<CachedApp> {
        let dir = self.dir.join(&app.id);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let mut child = Command::new("winget")
            .args(["download", "--id", &app.winget, "--exact", "--source", "winget", "--scope", "machine"])
            .args(["--architecture", "x64", "--accept-package-agreements", "--accept-source-agreements"])
            .args(["--disable-interactivity", "--download-directory"])
            .arg(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("couldn't start winget (is App Installer installed?)")?;
        let mut output = Vec::new();
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut buf = [0u8; 4096];
        loop {
            let n = stdout.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.extend_from_slice(&buf[..n]);
            let tail = String::from_utf8_lossy(&output[output.len().saturating_sub(300)..]).into_owned();
            if let Some(percent) = parse_winget_progress(&tail) {
                progress(Some(percent));
            }
        }
        let status = child.wait()?;
        let text = String::from_utf8_lossy(&output).into_owned();
        if !status.success() {
            let reason = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with(['-', '\\', '|', '/']) && !l.contains('█'))
                .last()
                .unwrap_or("winget failed")
                .to_string();
            bail!("{reason}");
        }

        let mut manifest = None;
        let mut installer: Option<(PathBuf, u64)> = None;
        for entry in std::fs::read_dir(&dir)?.flatten() {
            let path = entry.path();
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("yaml")) {
                manifest = Some(std::fs::read_to_string(&path)?);
            } else if installer.as_ref().is_none_or(|(_, s)| size > *s) {
                installer = Some((path, size));
            }
        }
        let manifest = parse_manifest(&manifest.context("winget didn't save a manifest")?);
        let (path, bytes) = installer.context("winget didn't save an installer")?;
        let command = install_command(&manifest, app.silent.as_deref())
            .with_context(|| format!("no silent install switches known for this {} installer", manifest.installer_type))?;
        let cached = CachedApp {
            id: app.id.clone(),
            version: manifest.version,
            file: path.file_name().unwrap().to_string_lossy().into_owned(),
            bytes,
            installer_type: manifest.installer_type,
            command,
        };
        let mut all = self.cached();
        all.insert(app.id.clone(), cached.clone());
        self.save_cached(&all)?;
        Ok(cached)
    }

    /// What the agent copies for the given apps, in install order (runtimes first). Apps that aren't
    /// downloaded are skipped.
    pub fn payloads(&self, ids: &[String]) -> Vec<AppPayload> {
        let cached = self.cached();
        let mut apps: Vec<CatalogApp> = catalog().into_iter().filter(|a| ids.contains(&a.id)).collect();
        apps.sort_by_key(|a| a.category != "Runtimes");
        apps.into_iter()
            .filter_map(|app| {
                let c = cached.get(&app.id)?;
                Some(AppPayload {
                    id: app.id.clone(),
                    name: app.name.clone(),
                    file: format!("apps/{}/{}", app.id, c.file),
                    bytes: c.bytes,
                    command: c.command.clone(),
                })
            })
            .collect()
    }

    /// Maps "apps/<id>/<file>" to the cached installer, never leaving data\apps.
    pub fn file_path(&self, request: &str) -> Option<PathBuf> {
        let rest = request.strip_prefix("apps/")?;
        let (id, file) = rest.split_once('/')?;
        let safe = |s: &str| !s.is_empty() && !s.contains(['/', '\\', ':']) && s != "." && s != "..";
        if !safe(id) || !safe(file) {
            return None;
        }
        let path = self.dir.join(id).join(file);
        path.is_file().then_some(path)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct ManifestInfo {
    pub version: String,
    pub installer_type: String,
    pub silent: Option<String>,
    pub custom: Option<String>,
}

/// Reads the few fields we need from winget's merged manifest (YAML) without a YAML library.
pub fn parse_manifest(yaml: &str) -> ManifestInfo {
    let mut info = ManifestInfo::default();
    for line in yaml.lines() {
        let trimmed = line.trim().trim_start_matches("- ").trim();
        let Some((key, value)) = trimmed.split_once(':') else { continue };
        let value = unquote(value.trim());
        if value.is_empty() {
            continue;
        }
        match key {
            "PackageVersion" if info.version.is_empty() => info.version = value,
            "InstallerType" if info.installer_type.is_empty() => info.installer_type = value.to_ascii_lowercase(),
            "NestedInstallerType" => info.installer_type = format!("zip/{}", value.to_ascii_lowercase()),
            "Silent" if info.silent.is_none() => info.silent = Some(value),
            "Custom" if info.custom.is_none() => info.custom = Some(value),
            _ => {}
        }
    }
    info
}

/// Strips one pair of matching YAML quotes ('a ''b''' → a 'b').
fn unquote(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        value[1..value.len() - 1].replace("''", "'")
    } else if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        value[1..value.len() - 1].replace("\\\"", "\"")
    } else {
        value.to_string()
    }
}

/// The unattended install command for an installer type, as winget itself would run it.
pub fn install_command(manifest: &ManifestInfo, override_switches: Option<&str>) -> Option<String> {
    let custom = manifest.custom.as_deref().map(|c| format!(" {c}")).unwrap_or_default();
    if let Some(switches) = override_switches {
        return Some(format!("\"{{file}}\" {switches}"));
    }
    let command = match manifest.installer_type.as_str() {
        "msi" | "wix" => format!("msiexec /i \"{{file}}\" /qn /norestart ALLUSERS=1{custom}"),
        "nullsoft" => format!("\"{{file}}\" {}{custom}", manifest.silent.as_deref().unwrap_or("/S")),
        "inno" => format!(
            "\"{{file}}\" {}{custom}",
            manifest.silent.as_deref().unwrap_or("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /ALLUSERS")
        ),
        "burn" => format!("\"{{file}}\" {}{custom}", manifest.silent.as_deref().unwrap_or("/install /quiet /norestart")),
        "exe" => format!("\"{{file}}\" {}{custom}", manifest.silent.as_deref()?),
        _ => return None,
    };
    Some(command)
}

/// winget prints "  ██████▒▒▒▒  45.2 MB / 120 MB" while downloading.
pub fn parse_winget_progress(text: &str) -> Option<f32> {
    let unit = |u: &str| match u {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => 1.0,
    };
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace()).filter(|w| !w.is_empty()).collect();
    let slash = words.iter().rposition(|w| *w == "/")?;
    if slash < 2 || slash + 2 >= words.len() + 1 {
        return None;
    }
    let done: f64 = words.get(slash - 2)?.parse().ok()?;
    let done_unit = unit(words.get(slash - 1)?);
    let total: f64 = words.get(slash + 1)?.parse().ok()?;
    let total_unit = unit(words.get(slash + 2)?);
    let percent = (done * done_unit) / (total * total_unit).max(1.0) * 100.0;
    (0.0..=100.0).contains(&percent).then_some(percent as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_valid_and_ids_are_unique() {
        let apps = catalog();
        assert!(apps.len() >= 15);
        let mut ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), apps.len());
        assert!(apps.iter().all(|a| CATEGORIES.contains(&a.category.as_str())));
    }

    #[test]
    fn reads_winget_manifests() {
        let yaml = "PackageIdentifier: 7zip.7zip\nPackageVersion: 26.06\nInstallers:\n- Architecture: x64\n  InstallerType: wix\n  InstallerSwitches:\n    Custom: 'INSTALLDIR=\"C:\\7z\"'\n  Scope: machine\n";
        let m = parse_manifest(yaml);
        assert_eq!(m.version, "26.06");
        assert_eq!(m.installer_type, "wix");
        assert_eq!(m.custom.as_deref(), Some("INSTALLDIR=\"C:\\7z\""));
    }

    #[test]
    fn silent_commands_per_installer_type() {
        let m = |t: &str, silent: Option<&str>| ManifestInfo {
            version: "1".into(),
            installer_type: t.into(),
            silent: silent.map(Into::into),
            custom: None,
        };
        assert_eq!(install_command(&m("wix", None), None).unwrap(), "msiexec /i \"{file}\" /qn /norestart ALLUSERS=1");
        assert_eq!(install_command(&m("nullsoft", None), None).unwrap(), "\"{file}\" /S");
        assert_eq!(install_command(&m("burn", None), None).unwrap(), "\"{file}\" /install /quiet /norestart");
        assert_eq!(install_command(&m("exe", Some("/sAll /rs")), None).unwrap(), "\"{file}\" /sAll /rs");
        assert_eq!(install_command(&m("exe", None), None), None, "exe without known switches can't run silently");
        assert_eq!(install_command(&m("zip/msi", None), None), None);
    }

    #[test]
    fn parses_winget_progress() {
        assert_eq!(parse_winget_progress("  ██████▒▒▒  45.0 MB / 90.0 MB"), Some(50.0));
        assert_eq!(parse_winget_progress("Downloading https://x/y.msi"), None);
    }

    #[test]
    fn file_requests_stay_inside_the_cache() {
        let store = AppStore { dir: std::env::temp_dir().join("shopimager-apps-test") };
        assert_eq!(store.file_path("apps/../windows-image.json"), None);
        assert_eq!(store.file_path("apps/7zip/..\\..\\x"), None);
        assert_eq!(store.file_path("image"), None);
    }
}