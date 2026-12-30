# Installs Scute for you on Windows (no admin): scute and scee in %LOCALAPPDATA%\Programs\scute, on your PATH, with
# a Start menu entry.
#   irm https://github.com/xuckless/scute/releases/latest/download/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://github.com/xuckless/scute/releases/latest/download/install.ps1))) -Uninstall
# $env:SCUTE_VERSION = '1.2.3' picks a release (default: the newest). The archive is checked against the release's
# SHA256SUMS before anything is installed. Your config folder (%APPDATA%\scute) is left alone either way.
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = if ($env:SCUTE_REPO) { $env:SCUTE_REPO } else { 'xuckless/scute' }
$home_ = Join-Path $env:LOCALAPPDATA 'Programs\scute'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Scute.lnk'
$triple = 'x86_64-pc-windows-msvc'
# "Open in Scute" at a right click on a folder, or in one, as the setup writes it (packaging/windows/setup.nsi).
$menus = 'Directory', 'Directory\Background' | ForEach-Object { "HKCU:\Software\Classes\$_\shell\Scute" }

function Say($text) { Write-Host "scute: $text" }
# The user's PATH, with our folder put in or taken out.
function Set-UserPath([bool]$with) {
  $parts = @(([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') | Where-Object { $_ -and $_ -ne $home_ })
  if ($with) { $parts += $home_ }
  [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

# A running program's file can't be replaced or removed.
function Stop-IfRunning {
  Get-Process scute, scee -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$home_\*" } |
    ForEach-Object { throw "Scute is running from $home_; close it and run this again" }
}

if ($Uninstall) {
  Stop-IfRunning
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $home_, $link
  if (Test-Path $home_) { throw "could not remove all of $home_" }
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $menus
  Set-UserPath $false
  Say 'removed'
  return
}

if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw "no build for $env:PROCESSOR_ARCHITECTURE yet: https://github.com/$repo/releases" }
$base = if ($env:SCUTE_VERSION) { "https://github.com/$repo/releases/download/v$($env:SCUTE_VERSION.TrimStart('v'))" }
        else { "https://github.com/$repo/releases/latest/download" }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("scute-" + [Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  $sums = (Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS").Content
  if ($sums -is [byte[]]) { $sums = [Text.Encoding]::UTF8.GetString($sums) }
  $row = $sums -split "`n" | ForEach-Object { $hash, $name = $_.Trim() -split '\s+\*?', 2; [pscustomobject]@{ Hash = $hash; Name = $name } } |
    Where-Object { $_.Name -like "*$triple.zip" } | Select-Object -First 1
  if (-not $row) { throw "the release has no $triple.zip" }
  $zip = Join-Path $tmp $row.Name
  Invoke-WebRequest -UseBasicParsing "$base/$($row.Name)" -OutFile $zip
  if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $row.Hash) { throw "$($row.Name) does not match SHA256SUMS; nothing installed" }
  Expand-Archive $zip -DestinationPath $tmp
  $dir = Join-Path $tmp ([IO.Path]::GetFileNameWithoutExtension($row.Name))

  Stop-IfRunning
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $home_
  New-Item -ItemType Directory -Force (Split-Path $home_) | Out-Null
  Move-Item $dir $home_

  $shell = New-Object -ComObject WScript.Shell
  $lnk = $shell.CreateShortcut($link)
  $lnk.TargetPath = Join-Path $home_ 'scute.exe'
  $lnk.WorkingDirectory = $env:USERPROFILE
  $lnk.Save()
  foreach ($menu in $menus) {
    New-Item -Force "$menu\command" | Out-Null
    Set-Item $menu 'Open in Scute'
    Set-ItemProperty $menu Icon "`"$($lnk.TargetPath)`""
    Set-Item "$menu\command" "`"$($lnk.TargetPath)`" `"%V\.`""
  }
  Set-UserPath $true
  Say "installed $(Split-Path -Leaf $dir) in $home_ (open a new terminal to run scute and scee from a shell)"
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}
