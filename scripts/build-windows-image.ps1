<#
  Builds the Windows image ShopImager installs on customer PCs:

    1. Takes a Windows 11 ISO from Microsoft (a file you downloaded, or the download link)
    2. Keeps only the editions you sell (default: Home and Pro)
    3. Merges the latest cumulative update from the Microsoft Update Catalog, so freshly installed PCs
       don't spend half an hour in Windows Update
    4. Saves install.wim and manifest.json, and records the image in data\windows-image.json for the dashboard

  Get the ISO at https://www.microsoft.com/software-download/windows11
  ("Windows 11 (multi-edition ISO for x64 devices)" in your language). Rebuild once a month after Patch Tuesday.

  Run it from a normal PowerShell window. It asks for administrator rights once, then runs unattended:

    .\scripts\build-windows-image.ps1 -Iso D:\Downloads\Win11_x64.iso
    .\scripts\build-windows-image.ps1 -IsoUrl "<64-bit Download link from Microsoft's page>"

  Options:
    -Editions "Windows 11 Pro"            comma-separated edition names, as listed in the ISO
    -SkipUpdates                          don't merge the cumulative update
    -Cleanup                              also run component cleanup (smaller image, adds ~20 min per edition)
    -OutputDir / -WorkDir                 default: <drive with the most free space>:\ShopImager\images and \work
#>
param(
    [string]$Iso,
    [string]$IsoUrl,
    [string]$IsoUrlFile,
    [string]$Editions = "Windows 11 Home,Windows 11 Pro",
    [string]$OutputDir,
    [string]$WorkDir,
    [switch]$SkipUpdates,
    [switch]$Cleanup,
    # Set by ShopImager.exe: its data folder; and no "press Enter" pauses, since nobody sees the window.
    [string]$DataDir,
    [switch]$FromApp,
    [switch]$Elevated
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
# Windows PowerShell 5.1 may default to TLS 1.0, which the Microsoft Update Catalog refuses.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$data = if ($DataDir) { $DataDir } else { Join-Path $repo "data" }
$log = Join-Path $data "logs\build-windows-image.log"

if (-not $WorkDir -or -not $OutputDir) {
    $drive = Get-Volume | Where-Object { $_.DriveLetter -and $_.DriveType -eq "Fixed" -and $_.FileSystem -eq "NTFS" } |
        Sort-Object SizeRemaining -Descending | Select-Object -First 1
    $base = "$($drive.DriveLetter):\ShopImager"
    if (-not $WorkDir) { $WorkDir = Join-Path $base "work" }
    if (-not $OutputDir) { $OutputDir = Join-Path $base "images" }
}

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    if (-not $Iso -and -not $IsoUrl) {
        Write-Host "Pass -Iso <file> or -IsoUrl <link>. Opening Microsoft's download page..."
        Start-Process "https://www.microsoft.com/software-download/windows11"
        exit 1
    }
    New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"", "-Elevated",
        "-WorkDir", "`"$WorkDir`"", "-OutputDir", "`"$OutputDir`"", "-Editions", "`"$Editions`"", "-DataDir", "`"$data`"")
    if ($Iso) { $argList += @("-Iso", "`"$((Resolve-Path $Iso).Path)`"") }
    if ($IsoUrl) {
        # Download links are full of & and %; hand them over in a file instead of on the command line.
        $urlFile = Join-Path $WorkDir "iso-url.txt"
        Set-Content -Path $urlFile -Value $IsoUrl -Encoding ascii
        $argList += @("-IsoUrlFile", "`"$urlFile`"")
    }
    if ($SkipUpdates) { $argList += "-SkipUpdates" }
    if ($Cleanup) { $argList += "-Cleanup" }
    Write-Host "Asking for administrator rights (DISM needs them)..."
    $before = (Get-Item $log -ErrorAction SilentlyContinue).LastWriteTime
    $p = Start-Process (Get-Process -Id $PID).Path -Verb RunAs -Wait -PassThru -ArgumentList $argList
    if ((Get-Item $log -ErrorAction SilentlyContinue).LastWriteTime -ne $before) {
        Get-Content $log -Tail 15
    } else {
        Write-Host "The administrator part didn't run (exit code $($p.ExitCode)). Was the Windows prompt cancelled?"
    }
    exit $p.ExitCode
}

function Find-CumulativeUpdate([string]$DisplayVersion) {
    # Microsoft Update Catalog titles look like
    # "2026-11 Cumulative Update for Windows 11, version 26H2 for x64-based Systems (KB5132061) (26300.9974)".
    $query = "Cumulative Update for Windows 11, version $DisplayVersion for x64-based Systems"
    $html = (Invoke-WebRequest -UseBasicParsing "https://www.catalog.update.microsoft.com/Search.aspx?q=$([uri]::EscapeDataString($query))").Content
    $rows = [regex]::Matches($html, "<a id=['""](?<id>[0-9a-fA-F-]{36})_link['""][^>]*>\s*(?<title>[^<]+?)\s*</a>")
    $latest = $rows | ForEach-Object {
        $title = [Net.WebUtility]::HtmlDecode($_.Groups["title"].Value.Trim())
        $build = [regex]::Match($title, "\((?<b>\d+\.\d+)\)\s*$").Groups["b"].Value
        [pscustomobject]@{ Id = $_.Groups["id"].Value; Title = $title; Build = $(if ($build) { [version]"$build.0.0" } else { [version]"0.0" }) }
    } | Where-Object {
        $_.Title -match "^\d{4}-\d{2} Cumulative Update for Windows 11,? version $([regex]::Escape($DisplayVersion)) for x64-based Systems" -and
        $_.Title -notmatch "Preview|Dynamic|\.NET|Hotpatch"
    } | Sort-Object Build, Title -Descending | Select-Object -First 1
    if (-not $latest) { return $null }
    $ids = "[{""size"":0,""languages"":"""",""uidInfo"":""$($latest.Id)"",""updateID"":""$($latest.Id)""}]"
    $dialog = (Invoke-WebRequest -UseBasicParsing -Method Post -Uri "https://www.catalog.update.microsoft.com/DownloadDialog.aspx" `
        -Body "updateIDs=$([uri]::EscapeDataString($ids))" -ContentType "application/x-www-form-urlencoded").Content
    # Since 24H2 the dialog also lists the checkpoint update; DISM installs them in the right order from one folder.
    $urls = [regex]::Matches($dialog, "url\s*=\s*'(?<u>https?://[^']+?\.msu)'") | ForEach-Object { $_.Groups["u"].Value } | Select-Object -Unique
    [pscustomobject]@{
        Title = $latest.Title
        Kb = [regex]::Match($latest.Title, "KB\d+").Value
        Revision = [regex]::Match($latest.Title, "\(\d+\.(?<r>\d+)\)\s*$").Groups["r"].Value
        Files = @($urls)
    }
}

function Read-ImageVersion([string]$MountDir) {
    $hive = "HKLM\SHOPIMAGER_SOFTWARE"
    & reg.exe load $hive (Join-Path $MountDir "Windows\System32\config\SOFTWARE") | Out-Null
    try {
        $key = "$hive\Microsoft\Windows NT\CurrentVersion"
        $value = { param($name) ((& reg.exe query $key /v $name 2>$null) -match $name | Select-Object -First 1) -replace "^\s*$name\s+REG_\w+\s+", "" }
        $ubr = & $value "UBR"
        [pscustomobject]@{
            DisplayVersion = (& $value "DisplayVersion").Trim()
            Build = "$((& $value "CurrentBuild").Trim()).$([Convert]::ToInt32($ubr.Trim(), 16))"
        }
    } finally {
        [GC]::Collect()
        & reg.exe unload $hive | Out-Null
    }
}

New-Item -ItemType Directory -Force -Path (Split-Path $log), $WorkDir, $OutputDir | Out-Null
$other = Get-CimInstance Win32_Process -Filter "Name = 'pwsh.exe' OR Name = 'powershell.exe'" |
    Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -match "build-windows-image\.ps1.*-Elevated" }
try {
    if ($other) { throw "another build is still running (process $($other.ProcessId -join ', '))" }
    Start-Transcript -Path $log | Out-Null
} catch {
    Write-Host "Can't start: $($_.Exception.Message). Wait for it to finish, then run this again." -ForegroundColor Yellow
    if (-not $FromApp) { Read-Host "Press Enter to close" }
    exit 2
}
Import-Module Dism
# Updates go in with dism.exe: Add-WindowsPackage fails on .msu files under PowerShell 7 ("Class not registered").
$dismExe = Join-Path $env:SystemRoot "System32\dism.exe"
function Invoke-Dism([string]$Arguments) {
    $p = Start-Process -FilePath $dismExe -ArgumentList $Arguments -Wait -NoNewWindow -PassThru
    if ($p.ExitCode -notin 0, 3010) { throw "dism $Arguments failed with exit code $($p.ExitCode); see C:\Windows\Logs\DISM\dism.log" }
}
function Test-UpdateInstalled([string]$Revision) {
    # The cumulative update shows up as Package_for_RollupFix~...~<build>.<revision>.x.y, installed or pending.
    $list = Join-Path $WorkDir "packages.txt"
    Start-Process -FilePath $dismExe -ArgumentList "/Image:`"$mount`" /Get-Packages /Format:Table /English" -Wait -NoNewWindow -RedirectStandardOutput $list | Out-Null
    [bool](Select-String -Path $list -Pattern "Package_for_RollupFix~[^|]*~\d+\.$Revision\.[^|]*\|\s*(Installed|Install Pending)")
}

$mount = Join-Path $WorkDir "mount"
$stage = Join-Path $WorkDir "stage.wim"
$editionList = $Editions.Split(",") | ForEach-Object { $_.Trim() } | Where-Object { $_ }
$isoMounted = $false
$imageMounted = $false
$started = Get-Date

try {
    # 1. The ISO
    if (-not $Iso) {
        if ($IsoUrlFile) { $IsoUrl = (Get-Content -Raw $IsoUrlFile).Trim() }
        $name = ([uri]$IsoUrl).Segments[-1]
        if ($name -notmatch "\.iso$") { $name = "windows11.iso" }
        $Iso = Join-Path $WorkDir $name
        Write-Host "Downloading $name from Microsoft..."
        curl.exe -L --fail --retry 10 --retry-delay 5 -C - -o $Iso $IsoUrl
        if ($LASTEXITCODE) { throw "Download failed (curl exit code $LASTEXITCODE). Microsoft's links expire after 24 hours." }
    }
    Write-Host "Opening $Iso..."
    $disk = Mount-DiskImage -ImagePath $Iso -PassThru
    $isoMounted = $true
    $letter = ($disk | Get-Volume).DriveLetter
    $source = "${letter}:\sources\install.wim", "${letter}:\sources\install.esd" | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $source) { throw "The ISO has no sources\install.wim or install.esd. Is it a Windows installation ISO?" }

    # 2. Keep the editions we sell
    $available = Get-WindowsImage -ImagePath $source
    Write-Host "Editions in the ISO: $($available.ImageName -join ', ')"
    Remove-Item $stage -Force -ErrorAction SilentlyContinue
    foreach ($edition in $editionList) {
        $image = $available | Where-Object { $_.ImageName -eq $edition } | Select-Object -First 1
        if (-not $image) { throw "'$edition' isn't in this ISO. Available: $($available.ImageName -join ', ')" }
        Write-Host "Exporting $edition..."
        Export-WindowsImage -SourceImagePath $source -SourceIndex $image.ImageIndex -DestinationImagePath $stage -CompressionType max | Out-Null
    }
    Dismount-DiskImage -ImagePath $Iso | Out-Null
    $isoMounted = $false

    if (Get-WindowsImage -Mounted | Where-Object { $_.Path -eq $mount }) { Dismount-WindowsImage -Path $mount -Discard | Out-Null }
    Clear-WindowsCorruptMountPoint | Out-Null
    Remove-Item $mount -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $mount | Out-Null

    Mount-WindowsImage -ImagePath $stage -Index 1 -Path $mount -ReadOnly | Out-Null
    $imageMounted = $true
    $version = Read-ImageVersion $mount
    Dismount-WindowsImage -Path $mount -Discard | Out-Null
    $imageMounted = $false
    Write-Host "Windows 11 $($version.DisplayVersion), build $($version.Build)"

    # 3. Latest cumulative update
    $merged = @()
    $count = @(Get-WindowsImage -ImagePath $stage).Count
    if (-not $SkipUpdates) {
        $update = Find-CumulativeUpdate $version.DisplayVersion
        if (-not $update -or -not $update.Files) {
            Write-Warning "No cumulative update found for Windows 11 $($version.DisplayVersion); keeping the ISO's build."
        } else {
            Write-Host "Latest update: $($update.Title)"
            $updates = Join-Path $WorkDir "updates"
            Remove-Item $updates -Recurse -Force -ErrorAction SilentlyContinue
            New-Item -ItemType Directory -Force -Path $updates | Out-Null
            foreach ($url in $update.Files) {
                $file = Join-Path $updates ([uri]$url).Segments[-1]
                Write-Host "Downloading $(Split-Path $file -Leaf)..."
                curl.exe -L --fail --retry 5 -s -S -o $file $url
                if ($LASTEXITCODE) { throw "Couldn't download $url" }
            }
            for ($i = 1; $i -le $count; $i++) {
                Mount-WindowsImage -ImagePath $stage -Index $i -Path $mount | Out-Null
                $imageMounted = $true
                Write-Host "Adding $($update.Kb) to edition $i of $count (this takes a while)..."
                # Add the cumulative update on its own: together with the checkpoint update in one folder, DISM
                # fails with 0x80070228 even though the update installs. Images from late 2024 on already contain
                # the checkpoint; it's only added when the cumulative update can't go in without it.
                $lcu = Get-ChildItem $updates -Filter *.msu | Where-Object { $_.Name -match $update.Kb } | Select-Object -First 1
                $checkpoints = Get-ChildItem $updates -Filter *.msu | Where-Object { $_.Name -notmatch $update.Kb }
                try { Invoke-Dism "/Image:`"$mount`" /Add-Package /PackagePath:`"$($lcu.FullName)`"" }
                catch {
                    if (-not (Test-UpdateInstalled $update.Revision)) {
                        Write-Host "Adding the checkpoint update it depends on first..."
                        foreach ($checkpoint in $checkpoints) {
                            try { Invoke-Dism "/Image:`"$mount`" /Add-Package /PackagePath:`"$($checkpoint.FullName)`"" }
                            catch { Write-Warning "Checkpoint $($checkpoint.Name): $($_.Exception.Message)" }
                        }
                        try { Invoke-Dism "/Image:`"$mount`" /Add-Package /PackagePath:`"$($lcu.FullName)`"" }
                        catch { Write-Warning $_.Exception.Message }
                    }
                }
                if (-not (Test-UpdateInstalled $update.Revision)) { throw "$($update.Kb) didn't install; see C:\Windows\Logs\DISM\dism.log" }
                Write-Host "$($update.Kb) is installed in edition $i."
                if ($Cleanup) {
                    Write-Host "Cleaning up components..."
                    try { Invoke-Dism "/Image:`"$mount`" /Cleanup-Image /StartComponentCleanup /ResetBase" }
                    catch { Write-Warning "Component cleanup failed; continuing. $($_.Exception.Message)" }
                }
                if ($i -eq 1) { $version = Read-ImageVersion $mount }
                Dismount-WindowsImage -Path $mount -Save | Out-Null
                $imageMounted = $false
            }
            $merged = @($update.Kb)
        }
    }

    # 4. Final export drops replaced files, so the image stays small
    $final = Join-Path $OutputDir "install.wim"
    $fresh = "$final.new"
    Remove-Item $fresh -Force -ErrorAction SilentlyContinue
    for ($i = 1; $i -le $count; $i++) {
        Write-Host "Compressing edition $i of $count..."
        Export-WindowsImage -SourceImagePath $stage -SourceIndex $i -DestinationImagePath $fresh -CompressionType max | Out-Null
    }
    Move-Item $fresh $final -Force
    $images = @(Get-WindowsImage -ImagePath $final)
    # Get-WindowsImage leaves Languages empty under PowerShell 7; dism.exe lists it ("en-US (Default)").
    $info = Join-Path $WorkDir "wiminfo.txt"
    Start-Process -FilePath $dismExe -ArgumentList "/Get-WimInfo /WimFile:`"$final`" /Index:1 /English" -Wait -NoNewWindow -RedirectStandardOutput $info | Out-Null
    $lines = Get-Content $info
    $at = ($lines | Select-String -Pattern '^Languages\s*:' | Select-Object -First 1).LineNumber
    $language = if ($at) { ($lines[$at] -replace '\(Default\)', '').Trim() } else { "" }
    $manifest = [ordered]@{
        name           = "Windows 11"
        displayVersion = $version.DisplayVersion
        build          = $version.Build
        editions       = @($images.ImageName)
        language       = "$language"
        path           = $final
        bytes          = (Get-Item $final).Length
        built          = (Get-Date -Format "yyyy-MM-dd")
        updates        = $merged
        source         = (Split-Path $Iso -Leaf)
    }
    $json = $manifest | ConvertTo-Json -Depth 3
    Set-Content -Path (Join-Path $OutputDir "manifest.json") -Value $json -Encoding utf8
    Set-Content -Path (Join-Path $data "windows-image.json") -Value $json -Encoding utf8
    Remove-Item $stage, $mount -Recurse -Force -ErrorAction SilentlyContinue

    $minutes = [math]::Round(((Get-Date) - $started).TotalMinutes)
    Write-Host ("WINDOWS IMAGE OK: Windows 11 {0} (build {1}), {2}, {3:N1} GB at {4} in {5} min" -f
        $version.DisplayVersion, $version.Build, ($images.ImageName -join " + "), ((Get-Item $final).Length / 1e9), $final, $minutes)
} catch {
    Write-Host "WINDOWS IMAGE FAILED: $($_.Exception.Message)"
    if ($imageMounted) {
        Write-Host "Discarding the mounted image (takes a few minutes)..."
        Dismount-WindowsImage -Path $mount -Discard | Out-Null
    }
    if ($isoMounted) { Dismount-DiskImage -ImagePath $Iso | Out-Null }
    Stop-Transcript | Out-Null
    exit 1
}
Stop-Transcript | Out-Null