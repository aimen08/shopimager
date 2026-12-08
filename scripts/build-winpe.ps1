<#
  Builds the network-boot files ShopImager serves to client PCs, in data\tftp:

    bootmgfw.efi        Microsoft's signed UEFI boot manager, so PCs boot with Secure Boot left on
    Boot\BCD            boot configuration: load WinPE into RAM over TFTP
    Boot\boot.sdi       RAM disk template
    Boot\boot.wim       WinPE with the ShopImager agent, which starts automatically

  Run it from a normal PowerShell window: it builds the agent, then asks for administrator rights (DISM needs
  them) and does the rest. Run it again after changing the agent or adding drivers.

  Drivers: put .inf driver folders in drivers\winpe\ (network cards WinPE doesn't know, Intel RST/VMD storage
  drivers so NVMe disks show up on Intel laptops) and rebuild.
#>
param(
    [string]$ServerIp,
    # Set by ShopImager.exe: its data folder and the agent it carries. Default: the source checkout.
    [string]$DataDir,
    [string]$AgentExe,
    [switch]$Elevated
)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$data = if ($DataDir) { $DataDir } else { Join-Path $repo "data" }
$log = Join-Path $data "logs\build-winpe.log"
$agentExe = if ($AgentExe) { $AgentExe } else { Join-Path $repo "target\release\shopimager-agent.exe" }
$drivers = if ($DataDir) { Join-Path $DataDir "drivers\winpe" } else { Join-Path $repo "drivers\winpe" }

function Get-ShopIp {
    # The address Windows uses for the internet = the shop network card. Nothing is sent.
    $udp = New-Object Net.Sockets.UdpClient
    try { $udp.Connect("8.8.8.8", 53); return $udp.Client.LocalEndPoint.Address.ToString() } finally { $udp.Dispose() }
}

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $Elevated) {
    if (-not $AgentExe) {
        Write-Host "Building the agent..."
        Push-Location $repo
        try { cargo build --release -p agent; if ($LASTEXITCODE) { throw "cargo build failed" } } finally { Pop-Location }
    }
    if (-not $ServerIp) { $ServerIp = Get-ShopIp }
    if (-not $isAdmin) {
        Write-Host "Asking for administrator rights to build WinPE (DISM needs them)..."
        $shell = (Get-Process -Id $PID).Path
        $p = Start-Process $shell -Verb RunAs -Wait -PassThru -ArgumentList @(
            "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"", "-Elevated", "-ServerIp", $ServerIp,
            "-DataDir", "`"$data`"", "-AgentExe", "`"$agentExe`"")
        Get-Content $log -Tail 15
        exit $p.ExitCode
    }
}

New-Item -ItemType Directory -Force -Path (Split-Path $log) | Out-Null
Start-Transcript -Path $log | Out-Null
$work = Join-Path $data "work\winpe"
$mount = Join-Path $work "mount"
$stage = Join-Path $data "tftp.new"
$tftp = Join-Path $data "tftp"
$adk = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\Assessment and Deployment Kit"
$peRoot = Join-Path $adk "Windows Preinstallation Environment\amd64"
$mounted = $false
# Windows' DISM PowerShell commands take paths as parameters, so folders with spaces just work.
Import-Module Dism

try {
    if (-not $ServerIp) { $ServerIp = Get-ShopIp }
    foreach ($required in (Join-Path $peRoot "en-us\winpe.wim"), (Join-Path $peRoot "Media\Boot\boot.sdi"), $agentExe) {
        if (-not (Test-Path $required)) { throw "Missing $required. Run scripts\setup-store-pc.ps1 first." }
    }

    # Leftovers from a run that was interrupted.
    if (Get-WindowsImage -Mounted | Where-Object { $_.Path -eq $mount }) {
        Write-Host "Discarding a WinPE image left mounted by an earlier run..."
        Dismount-WindowsImage -Path $mount -Discard | Out-Null
    }
    Clear-WindowsCorruptMountPoint | Out-Null
    Remove-Item $work, $stage -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $mount, (Join-Path $stage "Boot\Fonts") | Out-Null

    Write-Host "Mounting WinPE..."
    Copy-Item (Join-Path $peRoot "en-us\winpe.wim") (Join-Path $work "winpe.wim")
    Mount-WindowsImage -ImagePath (Join-Path $work "winpe.wim") -Index 1 -Path $mount | Out-Null
    $mounted = $true

    if (Get-ChildItem $drivers -Recurse -Filter *.inf -ErrorAction SilentlyContinue | Select-Object -First 1) {
        Write-Host "Adding drivers from $drivers..."
        Add-WindowsDriver -Path $mount -Driver $drivers -Recurse | Out-Null
    }

    Write-Host "Adding the ShopImager agent (store PC address $ServerIp)..."
    $agentDir = Join-Path $mount "ShopImager"
    New-Item -ItemType Directory -Force -Path $agentDir | Out-Null
    Copy-Item $agentExe $agentDir
    Set-Content -Path (Join-Path $agentDir "server.txt") -Value $ServerIp -Encoding ascii
    # wpeinit starts networking; the high-performance power plan speeds WinPE up noticeably.
    Set-Content -Path (Join-Path $mount "Windows\System32\startnet.cmd") -Encoding ascii -Value @"
@echo off
title ShopImager
wpeinit
powercfg /s 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c >nul 2>&1
X:\ShopImager\shopimager-agent.exe
"@

    # Boot manager files come from inside the image so they match this WinPE version.
    Copy-Item (Join-Path $mount "Windows\Boot\EFI\bootmgfw.efi") $stage
    $bootmgrEx = Join-Path $mount "Windows\Boot\EFI_EX\bootmgfw_EX.efi"
    if (Test-Path $bootmgrEx) { Copy-Item $bootmgrEx $stage }  # signed with Microsoft's 2023 certificate, kept for later
    $fonts = Join-Path $mount "Windows\Boot\Fonts"
    if (-not (Test-Path $fonts)) { $fonts = Join-Path $peRoot "Media\EFI\Microsoft\Boot\Fonts" }
    Copy-Item (Join-Path $fonts "*") (Join-Path $stage "Boot\Fonts")
    $mui = Join-Path $mount "Windows\Boot\EFI\en-US"
    if (Test-Path $mui) { Copy-Item $mui (Join-Path $stage "Boot\en-US") -Recurse }
    $winload = if (Test-Path (Join-Path $mount "Windows\System32\boot\winload.efi")) { "\Windows\System32\boot\winload.efi" } else { "\Windows\System32\winload.efi" }

    Write-Host "Saving WinPE..."
    Dismount-WindowsImage -Path $mount -Save | Out-Null
    $mounted = $false
    # Exporting drops leftovers from the edit and keeps the boot index, so the RAM disk boot finds the image.
    Export-WindowsImage -SourceImagePath (Join-Path $work "winpe.wim") -SourceIndex 1 -DestinationImagePath (Join-Path $stage "Boot\boot.wim") -CompressionType max -Setbootable | Out-Null
    Copy-Item (Join-Path $peRoot "Media\Boot\boot.sdi") (Join-Path $stage "Boot")

    Write-Host "Writing the boot configuration (BCD)..."
    $bcd = Join-Path $stage "Boot\BCD"
    function Bcd { & bcdedit.exe /store $bcd @args | Out-Host; if ($LASTEXITCODE) { throw "bcdedit $($args -join ' ') failed" } }
    function BcdOptional { & bcdedit.exe /store $bcd @args | Out-Host; if ($LASTEXITCODE) { Write-Warning "bcdedit $($args -join ' ') not supported; skipped" } }
    & bcdedit.exe /createstore $bcd | Out-Host
    if ($LASTEXITCODE) { throw "bcdedit /createstore failed" }
    Bcd /create "{ramdiskoptions}" /d "ShopImager RAM disk"
    Bcd /set "{ramdiskoptions}" ramdisksdidevice boot
    Bcd /set "{ramdiskoptions}" ramdisksdipath \Boot\boot.sdi
    # Bigger TFTP blocks and windows: WinPE downloads in seconds instead of minutes.
    BcdOptional /set "{ramdiskoptions}" ramdisktftpblocksize 1456
    BcdOptional /set "{ramdiskoptions}" ramdisktftpwindowsize 16
    BcdOptional /set "{ramdiskoptions}" ramdisktftpvarwindow yes
    $created = & bcdedit.exe /store $bcd /create /d "ShopImager WinPE" /application osloader
    $guid = [regex]::Match(($created -join " "), "\{[0-9a-fA-F-]{36}\}").Value
    if (-not $guid) { throw "bcdedit did not return an entry id: $created" }
    Bcd /set $guid device "ramdisk=[boot]\Boot\boot.wim,{ramdiskoptions}"
    Bcd /set $guid osdevice "ramdisk=[boot]\Boot\boot.wim,{ramdiskoptions}"
    Bcd /set $guid path $winload
    Bcd /set $guid systemroot \Windows
    Bcd /set $guid detecthal yes
    Bcd /set $guid winpe yes
    Bcd /create "{bootmgr}" /d "ShopImager"
    Bcd /set "{bootmgr}" displayorder $guid
    Bcd /set "{bootmgr}" default $guid
    Bcd /set "{bootmgr}" timeout 0

    # Swap the new files in; a running ShopImager picks them up on the next request.
    Remove-Item $tftp -Recurse -Force -ErrorAction SilentlyContinue
    Move-Item $stage $tftp
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue

    $wim = Get-Item (Join-Path $tftp "Boot\boot.wim")
    Write-Host ("WINPE OK: {0:N0} MB boot image in {1}" -f ($wim.Length / 1e6), $tftp)
} catch {
    Write-Host "WINPE FAILED: $($_.Exception.Message)"
    if ($mounted) { Dismount-WindowsImage -Path $mount -Discard | Out-Null }
    Stop-Transcript | Out-Null
    exit 1
}
Stop-Transcript | Out-Null