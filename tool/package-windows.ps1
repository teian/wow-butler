# Build and package the Rust desktop app for Windows.
#
# Usage: powershell.exe -NoProfile -ExecutionPolicy Bypass -File tool/package-windows.ps1 [-SkipBuild] [-ArchiveOnly]
#
# Produces in dist/:
#   wow-butler-<version>-windows-x64.zip  (portable)
#   wow-butler-<version>-x64.msi          (nFPM MSI, per-machine, shared UpgradeCode)
#   SHA-256 checksums
#
# Requires: cargo, nfpm (pinned in mise.toml). Uses built-in Windows PowerShell.

param(
    [switch]$SkipBuild,
    [switch]$ArchiveOnly
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

# Read version from workspace Cargo.toml [workspace.package]
$cargoToml = Get-Content "$Root\Cargo.toml" -Raw
$versionMatch = [regex]::Match($cargoToml, '\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"')
if (-not $versionMatch.Success) {
    Write-Error "Could not read version from Cargo.toml"
    exit 1
}
$Version = $versionMatch.Groups[1].Value

# Validate plain SemVer
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    Write-Error "Version '$Version' is not plain SemVer (MAJOR.MINOR.PATCH)"
    exit 1
}

# MSI ProductVersion: numeric MAJOR.MINOR.PATCH (first three components)
$MsiVersion = $Version

$Arch = "x64"
$Dist = "$Root\dist"
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

Write-Host "=== WoW Butler $Version (windows-$Arch) ==="

# Build
if (-not $SkipBuild) {
    Write-Host "--- cargo build --release ---"
    cargo build --release -p wow-butler-app --bin wow_butler
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$Binary = "$Root\target\release\wow_butler.exe"
if (-not (Test-Path $Binary)) {
    Write-Error "Binary not found at $Binary"
    exit 1
}

# Portable zip
$PortableName = "wow-butler-$Version-windows-x64"
$PortableDir = "$Dist\$PortableName"
Remove-Item -Recurse -Force $PortableDir -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $PortableDir | Out-Null
Copy-Item $Binary "$PortableDir\wow_butler.exe"
Copy-Item "$Root\LICENSE" "$PortableDir\LICENSE"
Copy-Item "$Root\assets\fonts\LICENSE" "$PortableDir\FONTS-LICENSE" -ErrorAction SilentlyContinue

Compress-Archive -Path "$PortableDir\*" -DestinationPath "$Dist\$PortableName.zip" -Force
Remove-Item -Recurse -Force $PortableDir
Write-Host "Created dist\$PortableName.zip"

if (-not $ArchiveOnly) {
    # nFPM MSI
    if (-not (Get-Command nfpm -ErrorAction SilentlyContinue)) {
        Write-Error "nfpm not found; install via mise or skip with -ArchiveOnly"
        exit 1
    }

    # Prepare staging directory
    $Staging = "$Root\target\packaging\windows"
    Remove-Item -Recurse -Force $Staging -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path "$Staging\app" | Out-Null

    Copy-Item $Binary "$Staging\app\wow_butler.exe"
    Copy-Item "$Root\LICENSE" "$Staging\app\LICENSE"
    Copy-Item "$Root\assets\icon\wow-butler.ico" "$Staging\app\wow-butler.ico"

    # Generate nfpm config with actual version
    $nfpmConfig = Get-Content "$Root\packaging\windows\nfpm.yaml" -Raw
    $nfpmConfig = $nfpmConfig -replace '__VERSION__', $Version
    $nfpmConfig = $nfpmConfig -replace '__MSI_VERSION__', $MsiVersion
    $nfpmConfig = $nfpmConfig -replace '__ARCH__', $Arch
    Set-Content "$Staging\nfpm.yaml" $nfpmConfig

    Push-Location $Staging
    nfpm package --config nfpm.yaml --packager msi --target "$Dist\wow-butler-$Version-$Arch.msi"
    if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
    Pop-Location
}

# SHA-256 checksums
Get-ChildItem "$Dist\wow-butler-$Version-*" | ForEach-Object {
    $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
    "$hash  $($_.Name)"
} | Set-Content "$Dist\wow-butler-$Version-windows-x64-SHA256SUMS.txt"

Write-Host "=== Done. Artifacts in dist\ ==="
Get-ChildItem "$Dist\wow-butler-$Version-*" | Select-Object Name, Length
