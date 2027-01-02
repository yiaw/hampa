# Hampa per-user installer. No admin rights needed.
# Downloads hampa.exe into %LOCALAPPDATA%\Programs\Hampa,
# verifies its SHA-256 against the release checksum (required: no
# checksum, no install), creates
# Desktop and Start Menu shortcuts, and registers an uninstall entry
# in Windows Settings > Apps. Your Hampa data in %APPDATA%\Hampa is
# never touched by install, update, or uninstall.
#
# Usage:
#   irm https://raw.githubusercontent.com/yiaw/hampa/main/install.ps1 | iex
#   .\install.ps1 [-RegisterBrowser] [-NoDesktopShortcut]
param(
    [switch]$RegisterBrowser,
    [switch]$NoDesktopShortcut
)
$ErrorActionPreference = "Stop"
$dir = Join-Path $env:LOCALAPPDATA "Programs\Hampa"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$exe = Join-Path $dir "hampa.exe"
$tmp = Join-Path $dir "hampa.exe.new"
$base = "https://github.com/yiaw/hampa/releases/latest/download"
Invoke-WebRequest -Uri "$base/hampa.exe" -OutFile $tmp
try {
    $raw = (Invoke-WebRequest -Uri "$base/hampa.exe.sha256" -UseBasicParsing).Content
    # Windows PowerShell 5.1 can return byte[] for a .sha256 file;
    # splitting that directly yields byte numbers, not the hash.
    if ($raw -is [byte[]]) { $sum = [System.Text.Encoding]::UTF8.GetString($raw) } else { $sum = [string]$raw }
} catch {
    Remove-Item $tmp -Force -ErrorAction SilentlyContinue
    throw "Release checksum could not be downloaded; refusing to install unverified. Nothing was installed."
}
$expected = ($sum -split '\s+')[0].ToLower()
$actual = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower()
if ($expected -notmatch '^[0-9a-f]{64}$' -or $actual -ne $expected) {
    Remove-Item $tmp -Force
    throw "SHA-256 mismatch: expected $expected, got $actual. Nothing was installed."
}
Write-Host "SHA-256 verified: $actual"
# Keep the previous exe as a one-step rollback copy; if the
# replace fails (e.g. Hampa is running and the exe is locked),
# the old install stays untouched and we say so.
$bak = Join-Path $dir "hampa.exe.bak"
if (Test-Path $exe) { Copy-Item $exe $bak -Force }
try {
    Move-Item $tmp $exe -Force
} catch {
    Remove-Item $tmp -Force -ErrorAction SilentlyContinue
    throw "Could not replace $exe (is Hampa running?). Close Hampa and re-run; the previous install was left untouched."
}

$shell = New-Object -ComObject WScript.Shell
function New-Shortcut($path) {
    $link = $shell.CreateShortcut($path)
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dir
    $link.Description = "Hampa - lightweight Windows browser"
    $link.IconLocation = "$exe,0"
    $link.Save()
}
if (-not $NoDesktopShortcut) {
    New-Shortcut (Join-Path ([Environment]::GetFolderPath("Desktop")) "Hampa.lnk")
}
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
New-Shortcut (Join-Path $startMenu "Hampa.lnk")

# Uninstaller: removes the program and shortcuts, keeps user data.
$uninstall = Join-Path $dir "uninstall.ps1"
@'
# Hampa uninstaller. Removes the program and shortcuts.
# Your data in %APPDATA%\Hampa is kept unless you pass -RemoveData.
param([switch]$RemoveData)
$dir = Join-Path $env:LOCALAPPDATA "Programs\Hampa"
Remove-Item (Join-Path ([Environment]::GetFolderPath("Desktop")) "Hampa.lnk") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Hampa.lnk") -Force -ErrorAction SilentlyContinue
Remove-Item "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Hampa" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "HKCU:\Software\Clients\StartMenuInternet\Hampa" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item "HKCU:\Software\Hampa" -Recurse -Force -ErrorAction SilentlyContinue
if ($RemoveData) {
    Remove-Item (Join-Path $env:APPDATA "Hampa") -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $env:LOCALAPPDATA "Hampa") -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "Hampa and its data were removed."
} else {
    Write-Host "Hampa was removed. Your data in %APPDATA%\Hampa was kept."
}
Start-Process powershell -ArgumentList "-NoProfile -Command Start-Sleep 1; Remove-Item '$dir' -Recurse -Force" -WindowStyle Hidden
'@ | Set-Content $uninstall -Encoding ascii

$sizeKb = [math]::Round((Get-Item $exe).Length / 1KB)
$reg = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Hampa"
New-Item -Path $reg -Force | Out-Null
New-ItemProperty -Path $reg -Name DisplayName -Value "Hampa" -Force | Out-Null
$ver = (& $exe --version 2>$null | Select-Object -First 1) -replace '^hampa\s+', ''
if ($ver) { New-ItemProperty -Path $reg -Name DisplayVersion -Value $ver.Trim() -Force | Out-Null }
New-ItemProperty -Path $reg -Name DisplayIcon -Value $exe -Force | Out-Null
New-ItemProperty -Path $reg -Name InstallLocation -Value $dir -Force | Out-Null
New-ItemProperty -Path $reg -Name Publisher -Value "yiaw" -Force | Out-Null
New-ItemProperty -Path $reg -Name EstimatedSize -Value $sizeKb -PropertyType DWord -Force | Out-Null
New-ItemProperty -Path $reg -Name NoModify -Value 1 -PropertyType DWord -Force | Out-Null
New-ItemProperty -Path $reg -Name NoRepair -Value 1 -PropertyType DWord -Force | Out-Null
New-ItemProperty -Path $reg -Name UninstallString -Value "powershell -NoProfile -ExecutionPolicy Bypass -File `"$uninstall`"" -Force | Out-Null

if ($RegisterBrowser) {
    # Register as an available browser. Windows still asks the user
    # to confirm the default in Settings; nothing is forced.
    $cap = "HKCU:\Software\Hampa\Capabilities"
    New-Item -Path $cap -Force | Out-Null
    New-ItemProperty -Path $cap -Name ApplicationName -Value "Hampa" -Force | Out-Null
    New-ItemProperty -Path $cap -Name ApplicationDescription -Value "Lightweight Windows browser" -Force | Out-Null
    New-Item -Path "$cap\URLAssociations" -Force | Out-Null
    New-ItemProperty -Path "$cap\URLAssociations" -Name http -Value "HampaURL" -Force | Out-Null
    New-ItemProperty -Path "$cap\URLAssociations" -Name https -Value "HampaURL" -Force | Out-Null
    New-Item -Path "HKCU:\Software\Classes\HampaURL\shell\open\command" -Force | Out-Null
    Set-ItemProperty -Path "HKCU:\Software\Classes\HampaURL" -Name "(default)" -Value "Hampa URL"
    Set-ItemProperty -Path "HKCU:\Software\Classes\HampaURL\shell\open\command" -Name "(default)" -Value "`"$exe`" `"%1`""
    $smi = "HKCU:\Software\Clients\StartMenuInternet\Hampa"
    New-Item -Path "$smi\shell\open\command" -Force | Out-Null
    Set-ItemProperty -Path $smi -Name "(default)" -Value "Hampa"
    Set-ItemProperty -Path "$smi\shell\open\command" -Name "(default)" -Value "`"$exe`""
    New-Item -Path "$smi\Capabilities" -Force | Out-Null
    Copy-ItemProperty -Path $cap -Destination "$smi\Capabilities" -Name ApplicationName -ErrorAction SilentlyContinue
    New-Item -Path "HKCU:\Software\RegisteredApplications" -Force | Out-Null
    New-ItemProperty -Path "HKCU:\Software\RegisteredApplications" -Name Hampa -Value "Software\Hampa\Capabilities" -Force | Out-Null
    Write-Host "Hampa registered as an available browser. Pick it in Settings > Apps > Default apps to make it the default."
}
Write-Host "Hampa installed to $dir ($sizeKb KB). Shortcuts created; uninstall from Settings > Apps."
