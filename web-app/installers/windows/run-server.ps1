param(
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $ScriptDir "..\..\..")).Path

$FrontendIndex = Join-Path $RepoRoot "web-app\frontend\dist\index.html"
$ServerBin = Join-Path $RepoRoot "target\release\eggman-server.exe"

if ($Rebuild -or -not (Test-Path $FrontendIndex)) {
    Write-Host "==> Building Eggman Sync Web App frontend..."
    if (-not (Test-Path (Join-Path $RepoRoot "web-app\frontend\node_modules"))) {
        npm --prefix (Join-Path $RepoRoot "web-app\frontend") install
    }
    npm --prefix (Join-Path $RepoRoot "web-app\frontend") run build
}

if ($Rebuild -or -not (Test-Path $ServerBin)) {
    Write-Host "==> Building eggman-server release binary..."
    cargo build --release --manifest-path (Join-Path $RepoRoot "Cargo.toml") -p eggman-server
}

if (-not $env:EGGMAN_BIND_ADDR) { $env:EGGMAN_BIND_ADDR = "0.0.0.0:8080" }
if (-not $env:EGGMAN_DATA_DIR)  { $env:EGGMAN_DATA_DIR  = Join-Path $RepoRoot "eggman-data" }
if (-not $env:EGGMAN_STATIC_DIR){ $env:EGGMAN_STATIC_DIR= Join-Path $RepoRoot "web-app\frontend\dist" }

Write-Host "==> Starting Eggman Sync Web App & Server at http://$($env:EGGMAN_BIND_ADDR)"
& $ServerBin
