param([string]$Script, [string]$Title, [string]$What)
$Host.UI.RawUI.WindowTitle = $Title
Write-Host ""
Write-Host "  $What" -ForegroundColor Cyan
Write-Host "  Windows will ask for administrator rights: click Yes." -ForegroundColor Cyan
Write-Host ""
Read-Host "  Press Enter to start"
& $Script
Write-Host ""
Read-Host "  Finished. Press Enter to close this window"