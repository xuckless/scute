# Tries the Windows setup in target/dist on a throwaway machine (the release workflow's): the newest published setup
# first, then ours over it while a Scute runs, then the uninstaller. The person's settings must stay throughout.
$ErrorActionPreference = 'Stop'
$home_ = "$env:LOCALAPPDATA\Scute"
$settings = "$env:APPDATA\scute\kept.txt"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scute'
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value

function Must($what, $ok) { if (-not $ok) { throw "try-setup: $what" }; Write-Host "ok  $what" }
function Run($file, $words) {
  $p = Start-Process -FilePath $file -ArgumentList $words -PassThru
  if (-not $p.WaitForExit(120000)) { $p.Kill(); throw "try-setup: $file did not end" }
  if ($p.ExitCode -ne 0) { throw "try-setup: $file ended with $($p.ExitCode)" }
}

New-Item -ItemType Directory -Force (Split-Path $settings) | Out-Null
Set-Content $settings 'theirs'

gh release download --repo $env:GITHUB_REPOSITORY --pattern '*.exe' --dir target/before
Run (Get-Item target/before/*.exe).FullName '/S'
Must 'the release before is there' (Test-Path "$home_\scute.exe")

# A Scute in use: Windows lets nobody replace a program that runs.
$open = Start-Process "$home_\scute.exe" -PassThru
Start-Sleep 5
$ran = -not $open.HasExited
Write-Host "    a Scute is open: $ran"
Run (Get-Item target/dist/*.exe).FullName '/S'
Must 'the update says its version' ((Get-ItemProperty $key).DisplayVersion -eq $version)
Must 'scee came with it' (Test-Path "$home_\scee.exe")
Must 'PDFium came with it' (Test-Path "$home_\pdfium.dll")
Must 'the program is the new one' ((Get-FileHash "$home_\scute.exe").Hash -eq (Get-FileHash target/release/scute.exe).Hash)
Must 'the start menu has it' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Scute\Scute.lnk")
Must 'the open Scute was left alone' (-not $ran -or -not $open.HasExited)

# _?= keeps the uninstaller in its own process, so its end can be waited for; it then can't delete itself.
Run "$home_\uninstall.exe" "/S _?=$home_"
Must 'the program is gone' (-not (Test-Path "$home_\scute.exe"))
Must 'scee is gone' (-not (Test-Path "$home_\scee.exe"))
Must 'PDFium is gone' (-not (Test-Path "$home_\pdfium.dll"))
Must 'it is off the list of programs' (-not (Test-Path $key))
Must 'the settings are as they were' ((Get-Content $settings) -eq 'theirs')
Remove-Item $settings
