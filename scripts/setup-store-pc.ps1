#Requires -RunAsAdministrator
<#
  One-time setup for the store PC (run as administrator):
    1. Installs Microsoft's Windows ADK "Deployment Tools" and the WinPE add-on (needed to build the network-boot image).
    2. Opens the Windows Firewall ports ShopImager uses on the shop network.
  Safe to run again: it skips what is already installed and replaces its own firewall rules.
#>
param(
    [string]$Log = (Join-Path $PSScriptRoot "..\data\logs\setup-store-pc.log")
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path (Split-Path $Log) | Out-Null
Start-Transcript -Path $Log -Append | Out-Null
try {
    $adkRoot = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\Assessment and Deployment Kit"
    $wingetArgs = @("--source", "winget", "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements")

    if (-not (Test-Path (Join-Path $adkRoot "Deployment Tools\amd64\DISM\dism.exe"))) {
        Write-Host "Installing Windows ADK (Deployment Tools only)..."
        winget install --id Microsoft.WindowsADK @wingetArgs --override "/quiet /norestart /ceip off /features OptionId.DeploymentTools"
        if (-not (Test-Path (Join-Path $adkRoot "Deployment Tools\amd64\DISM\dism.exe"))) { throw "Windows ADK did not install (winget exit code $LASTEXITCODE)" }
    } else { Write-Host "Windows ADK Deployment Tools already installed." }

    if (-not (Test-Path (Join-Path $adkRoot "Windows Preinstallation Environment\amd64\en-us\winpe.wim"))) {
        Write-Host "Installing WinPE add-on..."
        winget install --id Microsoft.WindowsADK.WinPEAddon @wingetArgs --override "/quiet /norestart /ceip off /features OptionId.WindowsPreinstallationEnvironment"
        if (-not (Test-Path (Join-Path $adkRoot "Windows Preinstallation Environment\amd64\en-us\winpe.wim"))) { throw "WinPE add-on did not install (winget exit code $LASTEXITCODE)" }
    } else { Write-Host "WinPE add-on already installed." }

    Write-Host "Configuring Windows Firewall..."
    Get-NetFirewallRule -DisplayName "ShopImager*" -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    $common = @{ Direction = "Inbound"; Action = "Allow"; Profile = "Any"; Group = "ShopImager" }
    New-NetFirewallRule @common -DisplayName "ShopImager - PXE boot (proxy DHCP)" -Protocol UDP -LocalPort 67, 4011 | Out-Null
    New-NetFirewallRule @common -DisplayName "ShopImager - PXE boot (TFTP)" -Protocol UDP -LocalPort 69 | Out-Null
    New-NetFirewallRule @common -DisplayName "ShopImager - agent discovery" -Protocol UDP -LocalPort 47800 | Out-Null
    New-NetFirewallRule @common -DisplayName "ShopImager - agent control" -Protocol TCP -LocalPort 47801 | Out-Null
    # Program rules too, so Windows never shows its "allow access?" prompt (cancelling it would create block rules).
    $repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
    foreach ($profileDir in "debug", "release") {
        foreach ($exe in "shopimager.exe", "shopimager-server.exe") {
            New-NetFirewallRule @common -DisplayName "ShopImager - $exe ($profileDir)" -Program (Join-Path $repo "target\$profileDir\$exe") | Out-Null
        }
    }
    Write-Host "SETUP OK"
} catch {
    Write-Host "SETUP FAILED: $($_.Exception.Message)"
    exit 1
} finally {
    Stop-Transcript | Out-Null
}