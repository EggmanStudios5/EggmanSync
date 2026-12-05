param(
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..\..")).Path
$NsisDir = Join-Path $RepoRoot "target\release\bundle\nsis"

$ExistingInstaller = if (Test-Path $NsisDir) {
    Get-ChildItem -Path $NsisDir -Filter "*-setup.exe" | Select-Object -First 1
} else {
    $null
}

if ($Rebuild -or -not $ExistingInstaller) {
    Write-Host "==> Installing frontend & Tauri CLI dependencies..."
    npm --prefix (Join-Path $RepoRoot "web-app\frontend") ci
    npm --prefix (Join-Path $RepoRoot "desktop-app") ci

    Write-Host "==> Building Windows NSIS Start Menu installer..."
    npm --prefix (Join-Path $RepoRoot "desktop-app") run tauri -- build --bundles nsis

    $ExistingInstaller = Get-ChildItem -Path $NsisDir -Filter "*-setup.exe" | Select-Object -First 1
}

if (-not $ExistingInstaller) {
    throw "NSIS installer was not found in $NsisDir"
}

Write-Host "==> Launching installer: $($ExistingInstaller.FullName)"
Start-Process -FilePath $ExistingInstaller.FullName -Wait
Write-Host "Eggman Sync Desktop App installation finished. Launch 'Eggman Sync' from the Windows Start Menu."
