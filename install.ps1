# Hampa per-user installer. No admin rights needed.
# Downloads hampa.exe (under 1 MB) into %LOCALAPPDATA%\Programs\Hampa,
# verifies its SHA-256 when the release checksum is available, creates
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
    $sum = (Invoke-WebRequest -Uri "$base/hampa.exe.sha256" -UseBasicParsing).Content
    $expected = ($sum -split '\s+')[0].ToLower()
    $actual = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower()
    if ($expected -and $actual -ne $expected) {
        Remove-Item $tmp -Force
        throw "SHA-256 mismatch: expected $expected, got $actual. Nothing was installed."
    }
    Write-Host "SHA-256 verified: $actual"
} catch [System.Net.WebException] {
    Write-Host "No checksum asset in this release yet; continuing without it."
}
Move-Item $tmp $exe -Force

$shell = New-Object -ComObject WScript.Shell
function New-Shortcut($path) {
    $link = $shell.CreateShortcut($path)
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dir
    $link.Description = "Hampa - lightweight Windows browser"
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
