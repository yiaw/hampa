# Hampa installer: downloads the latest hampa.exe into %LOCALAPPDATA%\Hampa
# and creates a desktop shortcut. No admin rights needed.
$ErrorActionPreference = "Stop"
$dir = Join-Path $env:LOCALAPPDATA "Hampa"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$url = "https://github.com/yiaw/hampa/releases/latest/download/hampa.exe"
Invoke-WebRequest -Uri $url -OutFile (Join-Path $dir "hampa.exe")
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath("Desktop")) "Hampa.lnk"))
$link.TargetPath = Join-Path $dir "hampa.exe"
$link.Save()
Write-Host "Hampa installed to $dir - shortcut created on your desktop."
