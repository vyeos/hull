# Installs (or updates) Hull for the current user by downloading the latest
# release's installer and running it silently.
#
#   irm https://raw.githubusercontent.com/vyeos/hull/main/scripts/install.ps1 | iex
#
# To uninstall (same as Settings > Apps > Hull > Uninstall):
#
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/vyeos/hull/main/scripts/install.ps1))) -Uninstall
#
# The installer puts Hull in %LOCALAPPDATA%\Programs\Hull and adds a Start
# menu entry, `hull` on PATH and an entry in Settings > Apps. Nothing here
# needs administrator rights, and Hull does not start by itself.

param(
    [switch]$Uninstall,
    # Run this installer instead of downloading the latest one.
    [string]$Installer
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue" # Invoke-WebRequest is far slower with the progress bar

$repo = "vyeos/hull"
$uninstallKey = "Software\Microsoft\Windows\CurrentVersion\Uninstall\{F26EF57E-FAF4-4658-A169-3370183CFA95}_is1"

function Get-UninstallEntry {
    Get-ItemProperty "HKCU:\$uninstallKey" -ErrorAction SilentlyContinue
}

if ($Uninstall) {
    $entry = Get-UninstallEntry
    if (-not $entry) {
        Write-Host "Hull is not installed."
        return
    }
    $uninstaller = $entry.UninstallString.Trim('"')
    Start-Process $uninstaller -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait
    # The uninstaller hands over to a copy of itself and returns early; wait
    # for that copy to finish.
    for ($i = 0; $i -lt 60 -and (Get-UninstallEntry); $i++) { Start-Sleep 1 }
    if (Get-UninstallEntry) { throw "Hull's uninstaller did not finish. Try Settings > Apps > Hull > Uninstall." }
    Write-Host "Hull is uninstalled."
    return
}

if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") {
    throw "Hull's Windows installer is for x64 PCs only. On this PC, build it from source (see the README)."
}

$temp = Join-Path ([IO.Path]::GetTempPath()) "hull-install-$([guid]::NewGuid())"
New-Item -ItemType Directory $temp | Out-Null
try {
    if (-not $Installer) {
        $Installer = "$temp\hull-windows-x64-setup.exe"
        Write-Host "Downloading Hull..."
        Invoke-WebRequest "https://github.com/$repo/releases/latest/download/hull-windows-x64-setup.exe" -OutFile $Installer -UseBasicParsing
    }

    Write-Host "Installing Hull..."
    $setup = Start-Process $Installer -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER" -PassThru
    # Not -Wait: that would also wait for the Hull an update starts again.
    $null = $setup.Handle # without it, ExitCode stays empty
    $setup.WaitForExit()
    if ($setup.ExitCode -ne 0) { throw "The Hull installer failed (exit code $($setup.ExitCode))." }

    Write-Host ""
    Write-Host "Hull is installed. Start it from the Start menu, or run 'hull start' in a new terminal."
    Write-Host "It takes the place of the taskbar. To leave it: press Win, type 'quit', or run 'hull stop'."
}
finally {
    Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue
}
