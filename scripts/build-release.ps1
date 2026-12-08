<#
  Builds the portable ShopImager.exe: one file with the window, the network-boot server, the agent that runs in
  WinPE, and the setup scripts. Output: dist\ShopImager.exe
#>
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $repo
try {
    cargo build --release -p agent
    if ($LASTEXITCODE) { throw "building the agent failed" }
    $env:SHOPIMAGER_AGENT_EXE = (Resolve-Path "target\release\shopimager-agent.exe").Path
    cargo build --release -p dashboard
    if ($LASTEXITCODE) { throw "building ShopImager failed" }
    New-Item -ItemType Directory -Force -Path dist | Out-Null
    Copy-Item "target\release\shopimager.exe" "dist\ShopImager.exe" -Force
    $size = (Get-Item "dist\ShopImager.exe").Length / 1MB
    Write-Host ("dist\ShopImager.exe ({0:N1} MB)" -f $size)
} finally {
    Remove-Item Env:SHOPIMAGER_AGENT_EXE -ErrorAction SilentlyContinue
    Pop-Location
}