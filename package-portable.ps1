# Package Hampa as a portable zip with a SHA-256 checksum.
# Usage: .\package-portable.ps1 [-ExePath target\release\hampa.exe] [-OutDir dist]
param(
    [string]$ExePath = "target\release\hampa.exe",
    [string]$OutDir = "dist"
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $ExePath)) { throw "hampa.exe not found at $ExePath - build first: cargo build --release" }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$stage = Join-Path $OutDir "hampa-portable"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $ExePath (Join-Path $stage "hampa.exe")
Copy-Item "LICENSE" $stage
Copy-Item "README.md" $stage
$zip = Join-Path $OutDir "hampa-portable.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
"$hash  hampa-portable.zip" | Set-Content (Join-Path $OutDir "hampa-portable.zip.sha256") -Encoding ascii
Write-Host ("exe bytes : " + (Get-Item $ExePath).Length)
Write-Host ("zip bytes : " + (Get-Item $zip).Length)
Write-Host ("sha256    : " + $hash)
