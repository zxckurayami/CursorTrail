param([switch]$Installer)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $projectRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Rust build failed.' }
    # A separate staging folder avoids packaging stale Python/Qt libraries.
    $output = Join-Path $projectRoot 'dist/native/Cursor Trail'
    New-Item -ItemType Directory -Force -Path $output | Out-Null
    Copy-Item -LiteralPath (Join-Path $projectRoot 'target/release/CursorTrail.exe') -Destination (Join-Path $output 'Cursor Trail.exe') -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'icon.ico') -Destination $output -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'settings.json') -Destination $output -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'README.md') -Destination $output -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'README.en.md') -Destination $output -Force
    Copy-Item -LiteralPath (Join-Path $projectRoot 'PERFORMANCE.md') -Destination $output -Force
    if ($Installer) {
        & (Join-Path $projectRoot 'installer/build_installer.ps1') -Version '2.1.0' -AppDirectory $output
        if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
    }
    Get-Item -LiteralPath (Join-Path $output 'Cursor Trail.exe')
} finally { Pop-Location }
