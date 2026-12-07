//! Installs Windows on this PC, driven by an [`InstallPlan`] from the store PC:
//! check → partition → copy image → apply → make bootable → apps + unattend → restart.
//!
//! Every step that touches the disk is skipped in dry-run mode (`SHOPIMAGER_DRY_RUN=1`), which writes into a
//! temporary folder instead, so the pipeline can be tested on a normal Windows PC.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use protocol::{FILE_PORT, FileRequest, FileResponse, InstallPlan, MachineInfo};

/// Install-time folder on the new Windows partition (C:\ShopImager after the first boot).
const WORK_DIR: &str = "ShopImager";
/// In dry-run mode only this much of the Windows image is downloaded.
const DRY_RUN_IMAGE_BYTES: u64 = 200 * 1024 * 1024;

pub struct Progress<'a> {
    pub report: &'a mut dyn FnMut(u32, u32, &str, Option<f32>),
}

pub struct Layout {
    pub system: char,
    pub windows: char,
}

pub fn dry_run() -> bool {
    std::env::var("SHOPIMAGER_DRY_RUN").is_ok_and(|v| v == "1")
}

pub fn run(server: IpAddr, plan: &InstallPlan, info: &MachineInfo, progress: Progress) -> anyhow::Result<String> {
    let dry = dry_run();
    let steps: u32 = if plan.apps.is_empty() { 6 } else { 7 };
    let report = progress.report;

    // 1. Checks
    report(1, steps, "Checking the disk", None);
    if !info.in_winpe && !dry {
        bail!("this agent isn't running in WinPE; refusing to erase disks");
    }
    let disk = crate::sysinfo::disk(plan.disk).with_context(|| format!("disk {} isn't there", plan.disk))?;
    if disk.size_bytes != plan.disk_bytes {
        bail!("disk {} is {} bytes, the dashboard showed {}; refusing in case the disks were renumbered", plan.disk, disk.size_bytes, plan.disk_bytes);
    }
    if disk.removable || disk.bus == "USB" {
        bail!("disk {} is a removable/USB disk; refusing to erase it", plan.disk);
    }
    if plan.image_bytes + 2_000_000_000 > disk.size_bytes {
        bail!("disk {} is too small for the Windows image", plan.disk);
    }

    // 2. Partition (UEFI/GPT: EFI system, MSR, Windows)
    let layout = if dry {
        Layout { system: 'S', windows: 'W' }
    } else {
        let free = free_drive_letters();
        let pick = |preferred: char, other: char| {
            if free.contains(&preferred) { preferred } else { *free.iter().rev().find(|c| **c != other).unwrap_or(&'Q') }
        };
        let windows = pick('W', 'S');
        let system = pick('S', windows);
        Layout { system, windows }
    };
    report(2, steps, &format!("Erasing and partitioning disk {}", plan.disk), None);
    let root: PathBuf = if dry {
        let dir = std::env::temp_dir().join("shopimager-dry-run");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        dir
    } else {
        run_diskpart(&diskpart_script(plan.disk, &layout))?;
        PathBuf::from(format!("{}:\\", layout.windows))
    };
    let work = root.join(WORK_DIR);
    std::fs::create_dir_all(&work)?;
    let mut log = OpenOptions::new().create(true).append(true).open(work.join("install.log"))?;
    let _ = writeln!(log, "ShopImager install: {} on disk {} ({} {})", plan.edition_name, plan.disk, info.manufacturer, info.model);

    // 3. Copy the image from the store PC
    report(3, steps, "Copying the Windows image", Some(0.0));
    let wim = work.join("install.wim");
    let limit = if dry { Some(DRY_RUN_IMAGE_BYTES) } else { None };
    let started = Instant::now();
    let bytes = fetch(server, "image", &wim, limit, &mut |done, total| {
        report(3, steps, "Copying the Windows image", Some(done as f32 / total.max(1) as f32 * 100.0));
    })?;
    let _ = writeln!(log, "image: {bytes} bytes in {:.0}s", started.elapsed().as_secs_f64());

    // 4. Apply
    let label = format!("Installing {}", plan.edition_name);
    report(4, steps, &label, Some(0.0));
    if !dry {
        let target = format!("{}:\\", layout.windows);
        run_with_progress(
            "dism",
            &[
                "/Apply-Image".into(),
                format!("/ImageFile:{}", wim.display()),
                format!("/Index:{}", plan.edition_index),
                format!("/ApplyDir:{target}"),
            ],
            &mut |percent| report(4, steps, &label, Some(percent)),
        )
        .context("applying the Windows image failed")?;
    }
    std::fs::remove_file(&wim).ok();

    // 5. Boot files
    report(5, steps, "Making the disk bootable", None);
    if !dry {
        let windows = format!("{}:\\Windows", layout.windows);
        let bcdboot = format!("{windows}\\System32\\bcdboot.exe");
        let bcdboot = if Path::new(&bcdboot).is_file() { bcdboot } else { "bcdboot".into() };
        run_checked(&bcdboot, &[windows.clone(), "/s".into(), format!("{}:", layout.system), "/f".into(), "UEFI".into()])
            .context("bcdboot failed")?;
    }

    // 6. Apps
    if !plan.apps.is_empty() {
        let total: u64 = plan.apps.iter().map(|a| a.bytes).sum::<u64>().max(1);
        let mut before = 0u64;
        for app in &plan.apps {
            let file_name = app.file.rsplit('/').next().unwrap_or("setup.exe");
            let dir = work.join("apps").join(&app.id);
            std::fs::create_dir_all(&dir)?;
            let label = format!("Copying {}", app.name);
            fetch(server, &app.file, &dir.join(file_name), None, &mut |done, _| {
                report(6, steps, &label, Some((before + done) as f32 / total as f32 * 100.0));
            })
            .with_context(|| format!("copying {} failed", app.name))?;
            before += app.bytes;
        }
        std::fs::write(work.join("install-apps.cmd"), apps_script(plan))?;
    }

    // Answer file: skips the setup screens and starts the app install.
    let panther = root.join("Windows").join("Panther");
    std::fs::create_dir_all(&panther)?;
    std::fs::write(panther.join("unattend.xml"), unattend_xml(plan))?;
    let _ = writeln!(log, "done");

    report(steps, steps, "Restarting into Windows", None);
    Ok(if dry {
        format!("Dry run finished; files are in {}", root.display())
    } else {
        format!("Windows {} installed on disk {}; restarting", plan.edition_name, plan.disk)
    })
}

// ---------------------------------------------------------------------- disk

pub fn diskpart_script(disk: u32, layout: &Layout) -> String {
    format!(
        "select disk {disk}\r\nclean\r\nconvert gpt\r\ncreate partition efi size=260\r\nformat quick fs=fat32 label=\"System\"\r\nassign letter={s}\r\ncreate partition msr size=16\r\ncreate partition primary\r\nformat quick fs=ntfs label=\"Windows\"\r\nassign letter={w}\r\nexit\r\n",
        s = layout.system,
        w = layout.windows
    )
}

fn run_diskpart(script: &str) -> anyhow::Result<()> {
    let path = std::env::temp_dir().join("shopimager-diskpart.txt");
    std::fs::write(&path, script)?;
    let output = Command::new("diskpart").arg("/s").arg(&path).output().context("couldn't start diskpart")?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() || text.contains("DiskPart has encountered an error") {
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
        bail!("diskpart failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" / "));
    }
    Ok(())
}

/// Drive letters D..Z that no volume uses (X: is WinPE itself).
fn free_drive_letters() -> Vec<char> {
    let used = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    ('D'..='Z').filter(|c| *c != 'X' && used & (1 << (*c as u32 - 'A' as u32)) == 0).collect()
}

// ---------------------------------------------------------------------- processes

fn run_checked(program: &str, args: &[String]) -> anyhow::Result<()> {
    let output = Command::new(program).args(args).output().with_context(|| format!("couldn't start {program}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        let last = text.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").trim().to_string();
        bail!("{program} exited with {}: {last}", output.status);
    }
    Ok(())
}

/// Runs DISM and reports the percentage it prints ("[====   45.0%   ]").
fn run_with_progress(program: &str, args: &[String], on_percent: &mut dyn FnMut(f32)) -> anyhow::Result<()> {
    let mut child = Command::new(program).args(args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut stdout = child.stdout.take().expect("piped");
    let mut text = String::new();
    let mut buf = [0u8; 4096];
    let mut last = Instant::now();
    loop {
        let n = stdout.read(&mut buf)?;
        if n == 0 {
            break;
        }
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
        if last.elapsed() > Duration::from_millis(500) {
            if let Some(p) = parse_percent(&text) {
                on_percent(p);
                last = Instant::now();
            }
            if text.len() > 64 * 1024 {
                text.drain(..text.len() - 4096);
            }
        }
    }
    let status = child.wait()?;
    if !status.success() {
        let tail = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('[')).last().unwrap_or("").to_string();
        bail!("{program} exited with {status}: {tail}");
    }
    Ok(())
}

pub fn parse_percent(text: &str) -> Option<f32> {
    let end = text.rfind('%')?;
    let start = text[..end].rfind(|c: char| !(c.is_ascii_digit() || c == '.'))? + 1;
    text[start..end].parse().ok().filter(|p: &f32| (0.0..=100.0).contains(p))
}

// ---------------------------------------------------------------------- downloads

/// Copies a file from the store PC, resuming after dropped connections. `limit` stops early (dry runs).
fn fetch(server: IpAddr, path: &str, dest: &Path, limit: Option<u64>, on_bytes: &mut dyn FnMut(u64, u64)) -> anyhow::Result<u64> {
    let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(dest)?;
    let mut done = 0u64;
    let mut attempts = 0;
    loop {
        match fetch_from(server, path, &mut file, &mut done, limit, on_bytes) {
            Ok(size) => return Ok(size),
            Err(e) if attempts < 5 && done > 0 => {
                attempts += 1;
                std::thread::sleep(Duration::from_secs(3));
                let _ = e;
            }
            Err(e) => return Err(e),
        }
    }
}

fn fetch_from(
    server: IpAddr,
    path: &str,
    file: &mut File,
    done: &mut u64,
    limit: Option<u64>,
    on_bytes: &mut dyn FnMut(u64, u64),
) -> anyhow::Result<u64> {
    let stream = TcpStream::connect_timeout(&SocketAddr::new(server, FILE_PORT), Duration::from_secs(10))
        .context("can't reach the store PC's file service")?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut writer = stream.try_clone()?;
    writer.write_all(&protocol::encode(&FileRequest { path: path.into(), offset: *done }))?;
    let mut reader = BufReader::with_capacity(1 << 20, stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let answer: FileResponse = protocol::decode(&line)?;
    let Some(size) = answer.size else {
        bail!(answer.error.unwrap_or_else(|| format!("{path} isn't available")));
    };
    let goal = limit.map_or(size, |l| l.min(size));
    file.seek(SeekFrom::Start(*done))?;
    let mut buf = vec![0u8; 1 << 20];
    let mut last = Instant::now();
    while *done < goal {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            bail!("the store PC closed the connection at {} of {}", done, size);
        }
        let take = n.min((goal - *done) as usize);
        file.write_all(&buf[..take])?;
        *done += take as u64;
        if last.elapsed() > Duration::from_millis(500) {
            on_bytes(*done, goal);
            last = Instant::now();
        }
    }
    file.flush()?;
    on_bytes(goal, goal);
    Ok(goal)
}

// ---------------------------------------------------------------------- files for the new Windows

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The answer file in \Windows\Panther: names the PC, sets locale and time zone, creates the local account,
/// skips the setup screens, and starts the app install after setup (PostOobe) with a first-logon fallback.
pub fn unattend_xml(plan: &InstallPlan) -> String {
    const COMPONENT: &str = r#"processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS""#;
    let locale = xml(&plan.locale);
    let user = xml(&plan.user_name);
    let apps = !plan.apps.is_empty();
    let specialize_commands = if apps {
        format!(
            r#"
    <component name="Microsoft-Windows-Deployment" {COMPONENT}>
      <RunSynchronous>
        <RunSynchronousCommand wcm:action="add">
          <Order>1</Order>
          <Description>ShopImager: install apps after setup (SetupComplete.cmd is skipped on PCs with an OEM key)</Description>
          <Path>reg add "HKLM\SYSTEM\Setup\FirstBoot\PostOobe" /v ShopImager /t REG_SZ /d "cmd /c C:\{WORK_DIR}\install-apps.cmd" /f</Path>
        </RunSynchronousCommand>
      </RunSynchronous>
    </component>"#
        )
    } else {
        String::new()
    };
    let first_logon = if apps {
        format!(
            r#"
      <FirstLogonCommands>
        <SynchronousCommand wcm:action="add">
          <Order>1</Order>
          <Description>ShopImager: finish installing apps</Description>
          <CommandLine>cmd /c C:\{WORK_DIR}\install-apps.cmd</CommandLine>
        </SynchronousCommand>
      </FirstLogonCommands>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!-- Written by ShopImager -->
<unattend xmlns="urn:schemas-microsoft-com:unattend" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
  <settings pass="specialize">
    <component name="Microsoft-Windows-Shell-Setup" {COMPONENT}>
      <ComputerName>{computer}</ComputerName>
      <TimeZone>{tz}</TimeZone>
    </component>{specialize_commands}
  </settings>
  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" {COMPONENT}>
      <InputLocale>{locale}</InputLocale>
      <SystemLocale>{locale}</SystemLocale>
      <UILanguage>{locale}</UILanguage>
      <UserLocale>{locale}</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" {COMPONENT}>
      <TimeZone>{tz}</TimeZone>
      <OOBE>
        <HideEULAPage>true</HideEULAPage>
        <HideOEMRegistrationScreen>true</HideOEMRegistrationScreen>
        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
        <HideLocalAccountScreen>true</HideLocalAccountScreen>
        <ProtectYourPC>3</ProtectYourPC>
      </OOBE>
      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Name>{user}</Name>
            <DisplayName>{user}</DisplayName>
            <Group>Administrators</Group>
            <Password>
              <Value></Value>
              <PlainText>true</PlainText>
            </Password>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>
      <AutoLogon>
        <Enabled>true</Enabled>
        <LogonCount>1</LogonCount>
        <Username>{user}</Username>
        <Password>
          <Value></Value>
          <PlainText>true</PlainText>
        </Password>
      </AutoLogon>{first_logon}
    </component>
  </settings>
</unattend>
"#,
        computer = xml(&plan.computer_name),
        tz = xml(&plan.time_zone),
    )
}

/// Batch-safe text for `echo`.
fn echo_safe(text: &str) -> String {
    text.chars().map(|c| if "&|<>^%()\"".contains(c) { ' ' } else { c }).collect()
}

/// Installs the apps once, as SYSTEM after setup or at first logon, whichever comes first. A lock folder
/// stops a second copy from running; it waits for the first one instead.
pub fn apps_script(plan: &InstallPlan) -> String {
    let mut s = String::from(
        "@echo off\r\nrem Written by ShopImager: installs the chosen apps once, silently.\r\nsetlocal\r\nset ROOT=C:\\ShopImager\r\nif exist \"%ROOT%\\apps-done.txt\" exit /b 0\r\nmkdir \"%ROOT%\\apps-running\" 2>nul || goto wait\r\ntitle ShopImager: installing apps\r\necho %date% %time% start as %USERNAME% >> \"%ROOT%\\apps.log\"\r\n",
    );
    for app in &plan.apps {
        let file = app.file.rsplit('/').next().unwrap_or("setup.exe");
        let path = format!("C:\\{WORK_DIR}\\apps\\{}\\{file}", app.id);
        let command = app.command.replace("{file}", &path);
        let name = echo_safe(&app.name);
        s.push_str(&format!(
            "echo Installing {name}...\r\necho %time% {name} >> \"%ROOT%\\apps.log\"\r\n{command} >> \"%ROOT%\\apps.log\" 2>&1\r\necho %time%   exit code %errorlevel% >> \"%ROOT%\\apps.log\"\r\n"
        ));
    }
    s.push_str(
        "echo %date% %time% done >> \"%ROOT%\\apps.log\"\r\necho done> \"%ROOT%\\apps-done.txt\"\r\nrd /s /q \"%ROOT%\\apps\" 2>nul\r\nrd \"%ROOT%\\apps-running\" 2>nul\r\nexit /b 0\r\n:wait\r\necho Waiting for ShopImager to finish installing apps...\r\n:loop\r\nif exist \"%ROOT%\\apps-done.txt\" exit /b 0\r\ntimeout /t 5 /nobreak >nul\r\ngoto loop\r\n",
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::AppPayload;

    fn plan() -> InstallPlan {
        InstallPlan {
            disk: 0,
            disk_bytes: 512_110_190_592,
            edition_index: 2,
            edition_name: "Windows 11 Pro".into(),
            image_bytes: 10_329_011_409,
            user_name: "User".into(),
            computer_name: "PC-5R9D2N7".into(),
            time_zone: "W. Central Africa Standard Time".into(),
            locale: "en-US".into(),
            apps: vec![
                AppPayload { id: "7zip".into(), name: "7-Zip".into(), file: "apps/7zip/7z.msi".into(), bytes: 2_003_456, command: "msiexec /i \"{file}\" /qn /norestart ALLUSERS=1".into() },
                AppPayload { id: "notepadplusplus".into(), name: "Notepad++ & more".into(), file: "apps/notepadplusplus/npp.msi".into(), bytes: 1, command: "msiexec /i \"{file}\" /qn".into() },
            ],
        }
    }

    #[test]
    fn diskpart_erases_only_the_chosen_disk() {
        let script = diskpart_script(3, &Layout { system: 'S', windows: 'W' });
        assert!(script.starts_with("select disk 3\r\nclean\r\nconvert gpt\r\n"));
        assert!(script.contains("create partition efi size=260"));
        assert!(script.contains("assign letter=S") && script.contains("assign letter=W"));
        assert_eq!(script.matches("select disk").count(), 1);
    }

    #[test]
    fn unattend_has_the_plan_and_is_balanced() {
        let xml_text = unattend_xml(&plan());
        for needle in ["<ComputerName>PC-5R9D2N7</ComputerName>", "<TimeZone>W. Central Africa Standard Time</TimeZone>", "<UILanguage>en-US</UILanguage>", "<Name>User</Name>", "PostOobe", "install-apps.cmd"] {
            assert!(xml_text.contains(needle), "missing {needle}");
        }
        for tag in ["settings", "component", "OOBE", "UserAccounts", "AutoLogon", "FirstLogonCommands", "RunSynchronous"] {
            assert_eq!(xml_text.matches(&format!("<{tag}>")).count() + xml_text.matches(&format!("<{tag} ")).count(), xml_text.matches(&format!("</{tag}>")).count(), "unbalanced <{tag}>");
        }
        let mut no_apps = plan();
        no_apps.apps.clear();
        let bare = unattend_xml(&no_apps);
        assert!(!bare.contains("PostOobe") && !bare.contains("FirstLogonCommands"));
    }

    #[test]
    fn app_script_installs_each_app_once() {
        let script = apps_script(&plan());
        assert!(script.contains("msiexec /i \"C:\\ShopImager\\apps\\7zip\\7z.msi\" /qn /norestart ALLUSERS=1"));
        assert!(script.contains("mkdir \"%ROOT%\\apps-running\" 2>nul || goto wait"));
        assert!(script.contains("echo Installing Notepad++   more..."), "special characters are removed from echo lines");
        assert!(script.contains("\r\n") && !script.replace("\r\n", "").contains('\n'), "CRLF line endings");
    }

    #[test]
    fn reads_dism_progress() {
        assert_eq!(parse_percent("[==========                 25.0%                           ] \r[============     31.5%"), Some(31.5));
        assert_eq!(parse_percent("Applying image"), None);
    }
}