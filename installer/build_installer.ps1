param(
    [string]$Version = "2.1.1",
    [string]$AppDirectory = ""
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$distDir = Join-Path $repoRoot "dist"
$appDir = Join-Path $distDir "native/Cursor Trail"
if ($AppDirectory) { $appDir = [System.IO.Path]::GetFullPath($AppDirectory) }
$buildDir = Join-Path $repoRoot "build"
$workDir = Join-Path $buildDir "installer-work"
$assetDir = Join-Path $workDir "assets"
$payloadAppDir = Join-Path $workDir "app"
$payloadZip = Join-Path $workDir "CursorTrailPayload.zip"
$setupPath = Join-Path $distDir "CursorTrail-Installer-$Version-x64.exe"
$legacySetupPath = Join-Path $distDir "CursorTrail-Setup-$Version-x64.exe"
$uninstallerPath = Join-Path $payloadAppDir "CursorTrailUninstall.exe"
$iconPath = Join-Path $repoRoot "icon.ico"
$manifestPath = Join-Path $repoRoot "app.manifest"
$setupIconPath = Join-Path $assetDir "CursorTrailSetup.ico"
$logoPath = Join-Path $assetDir "CursorTrailLogo.png"
$sourceLogo = Join-Path $repoRoot "assets/cursortrail-logo-ios-256.png"
$uiSource = Join-Path $PSScriptRoot "InstallerUi.cs"
$setupSource = Join-Path $PSScriptRoot "CursorTrailSetup.cs"
$updateSource = Join-Path $PSScriptRoot "UpdateInstall.cs"
$uninstallSource = Join-Path $PSScriptRoot "CursorTrailUninstall.cs"

if (-not (Test-Path -LiteralPath (Join-Path $appDir "Cursor Trail.exe"))) {
    throw "Build the Rust application first: powershell -File scripts/build.ps1"
}

$csc = Join-Path $env:WINDIR "Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path -LiteralPath $csc)) {
    throw "C# compiler was not found: $csc"
}

New-Item -ItemType Directory -Force -Path $distDir | Out-Null
New-Item -ItemType Directory -Force -Path $buildDir | Out-Null

$resolvedRoot = [System.IO.Path]::GetFullPath($repoRoot)
$resolvedWork = [System.IO.Path]::GetFullPath($workDir)
if (-not $resolvedWork.StartsWith($resolvedRoot.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Installer work path is outside repository."
}

if (Test-Path -LiteralPath $workDir) {
    $existingWork = Get-Item -LiteralPath $workDir -Force
    if (($existingWork.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-ChildItem -LiteralPath $resolvedWork -Recurse -Force | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint } | Select-Object -First 1)) {
        throw "Installer work directory contains a reparse point."
    }
    Remove-Item -LiteralPath $resolvedWork -Recurse -Force
}

New-Item -ItemType Directory -Force -Path $assetDir | Out-Null
New-Item -ItemType Directory -Force -Path $payloadAppDir | Out-Null

Copy-Item -LiteralPath $sourceLogo -Destination $logoPath -Force
Copy-Item -LiteralPath $iconPath -Destination $setupIconPath -Force

Copy-Item -Path (Join-Path $appDir "*") -Destination $payloadAppDir -Recurse -Force
Copy-Item -LiteralPath $setupIconPath -Destination (Join-Path $payloadAppDir "icon.ico") -Force

$commonRefs = @(
    "/reference:System.Windows.Forms.dll",
    "/reference:System.Drawing.dll",
    "/reference:System.IO.Compression.dll",
    "/reference:System.IO.Compression.FileSystem.dll"
)

& $csc /nologo /target:winexe /optimize+ /codepage:65001 /win32icon:$setupIconPath /win32manifest:$manifestPath /out:$uninstallerPath "/resource:$logoPath,CursorTrail.Logo.png" "/resource:$iconPath,CursorTrail.Icon.ico" $commonRefs $uiSource $uninstallSource
if ($LASTEXITCODE -ne 0) {
    throw "Failed to compile CursorTrailUninstall.exe."
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory(
    $payloadAppDir,
    $payloadZip,
    [System.IO.Compression.CompressionLevel]::Optimal,
    $false
)

if (Test-Path -LiteralPath $setupPath) {
    Remove-Item -LiteralPath $setupPath -Force
}

if (Test-Path -LiteralPath $legacySetupPath) {
    Remove-Item -LiteralPath $legacySetupPath -Force
}

& $csc /nologo /target:winexe /optimize+ /codepage:65001 /win32icon:$setupIconPath /win32manifest:$manifestPath /out:$setupPath "/resource:$payloadZip,CursorTrail.Payload.zip" "/resource:$logoPath,CursorTrail.Logo.png" "/resource:$iconPath,CursorTrail.Icon.ico" $commonRefs $uiSource $setupSource $updateSource
if ($LASTEXITCODE -ne 0) {
    throw "Failed to compile CursorTrail setup."
}

Get-Item -LiteralPath $setupPath
