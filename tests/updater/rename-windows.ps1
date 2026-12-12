# Rename proof for blind-test row #31 on a clean Windows machine, before a release is public.
# GSpot 0.2.8 renamed its program file from grammarlama.exe to GSpot.exe. This script installs an
# old public version (grammarlama.exe), starts it from its Start menu shortcut and then runs the new
# installer the way GSpot's updater runs it (tauri-plugin-updater 2.14, install_inner: ShellExecute
# "<setup> /P /UPDATE /R /ARGS", then the app exits at once). It checks the program file, the
# shortcuts (Start menu, desktop, a taskbar pin), the uninstall entry and the restarted process.
# Then: an upgrade by hand while the old version runs, and a silent uninstall.
# The real updater from the live feed is proved after the release by live-update-proof.yml.
#
#   powershell -ExecutionPolicy Bypass -File tests/updater/rename-windows.ps1 -From 0.2.7 -NewInstaller GSpot_0.2.8_x64-setup.exe -Out rename-out
param(
  [string]$From = "0.2.7",
  [Parameter(Mandatory = $true)][string]$NewInstaller,
  [string]$Out = "rename-out"
)
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$NewInstaller = (Resolve-Path $NewInstaller).Path
$script:pass = 0; $script:fails = 0
$results = Join-Path $Out "rename-$From.md"
"| Check | Result | Detail |`n|---|---|---|" | Set-Content $results
function Check([string]$name, [bool]$ok, [string]$detail = "") {
  if ($ok) { $script:pass++; Write-Host "PASS  $name ($detail)"; "| $name | PASS | $detail |" | Add-Content $results }
  else { $script:fails++; Write-Host "FAIL  $name ($detail)"; "| $name | **FAIL** | $detail |" | Add-Content $results }
}
function Wait-Until([int]$seconds, [scriptblock]$cond) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 500 }
  return [bool](& $cond)
}
$Dir = Join-Path $env:LOCALAPPDATA "GSpot"
$Old = Join-Path $Dir "grammarlama.exe"
$New = Join-Path $Dir "GSpot.exe"
$want = (Get-Item $NewInstaller).VersionInfo.ProductVersion
if (-not $want) { $want = ([IO.Path]::GetFileName($NewInstaller) -replace '^GSpot_', '' -replace '_x64-setup\.exe$', '') }
$sh = New-Object -ComObject WScript.Shell
function Target([string]$lnk) { if (Test-Path $lnk) { return $sh.CreateShortcut($lnk).TargetPath } else { return "(no shortcut)" } }
function StartLnk { Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter "GSpot.lnk" -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName }
$Desk = Join-Path ([Environment]::GetFolderPath("Desktop")) "GSpot.lnk"
$PinDir = "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
$Pin = Join-Path $PinDir "GSpot.lnk"
function Entry { Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -like "GSpot*" } | Select-Object -First 1 }
function Procs { @(Get-Process -Name grammarlama, GSpot -ErrorAction SilentlyContinue) }
function Stop-All { Procs | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 2 }
function Uninstall-All {
  Stop-All
  $un = Join-Path $Dir "uninstall.exe"
  if (Test-Path $un) { Start-Process $un -ArgumentList "/S" -Wait | Out-Null; [void](Wait-Until 30 { -not (Test-Path $un) }) }
  Remove-Item $Pin -Force -ErrorAction SilentlyContinue
}
function Install-Old {
  $setup = Join-Path $Out "GSpot_${From}_x64-setup.exe"
  if (-not (Test-Path $setup)) {
    Invoke-WebRequest "https://github.com/Blueturboguy07/gspot/releases/download/v$From/GSpot_${From}_x64-setup.exe" -OutFile $setup -UseBasicParsing
  }
  $p = Start-Process $setup -ArgumentList "/S" -Wait -PassThru
  Check "$From installs (silent)" ($p.ExitCode -eq 0 -and (Test-Path $Old)) "exit $($p.ExitCode), $Old"
  # A taskbar pin of the old version: a copy of the Start menu shortcut, as Windows makes it.
  New-Item -ItemType Directory -Force $PinDir | Out-Null
  $s = StartLnk
  if ($s) { Copy-Item $s $Pin -Force }
  Check "$From shortcuts open grammarlama.exe" ((Target (StartLnk)) -eq $Old -and (Target $Desk) -eq $Old -and (Target $Pin) -eq $Old) "start: $(Target (StartLnk)); desktop: $(Target $Desk); pin: $(Target $Pin)"
}
function Start-Old {
  Start-Process (StartLnk) | Out-Null
  $ok = Wait-Until 30 { @(Get-Process -Name grammarlama -ErrorAction SilentlyContinue).Count -ge 1 }
  Start-Sleep 5
  Check "$From runs (opened from its Start menu shortcut)" $ok "$((Procs | ForEach-Object { "$($_.Id) $($_.Path)" }) -join '; ')"
}
function Check-Renamed([string]$how) {
  Check "[$how] GSpot.exe is $want" ((Test-Path $New) -and (Get-Item $New).VersionInfo.ProductVersion -eq $want) "$(if (Test-Path $New) { (Get-Item $New).VersionInfo.ProductVersion } else { 'missing' })"
  Check "[$how] grammarlama.exe is gone" (-not (Test-Path $Old)) "$((Get-ChildItem $Dir -Filter *.exe -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', ')"
  Check "[$how] the Start menu shortcut opens GSpot.exe" ((Target (StartLnk)) -eq $New) (Target (StartLnk))
  Check "[$how] the desktop shortcut opens GSpot.exe" ((Target $Desk) -eq $New) (Target $Desk)
  Check "[$how] the taskbar pin opens GSpot.exe" ((Target $Pin) -eq $New) (Target $Pin)
  $e = Entry
  Check "[$how] the uninstall entry: $want, icon and program GSpot.exe" ($e -and $e.DisplayVersion -eq $want -and $e.DisplayIcon -like "*\GSpot.exe*" -and $e.MainBinaryName -eq "GSpot.exe" -and $e.UninstallString -like "*\uninstall.exe*") "$(if ($e) { "$($e.DisplayVersion) | $($e.DisplayIcon) | $($e.MainBinaryName) | $($e.UninstallString)" })"
}

Write-Host "rename proof: $From -> $want"
Uninstall-All

# 1. The updater's way: "/P /UPDATE /R /ARGS", and the old app exits as the installer starts.
Install-Old
Start-Old
$inst = Start-Process $NewInstaller -ArgumentList "/P", "/UPDATE", "/R", "/ARGS" -PassThru
Get-Process -Name grammarlama -ErrorAction SilentlyContinue | Stop-Process -Force
Check "[update] the installer finishes" (Wait-Until 180 { $inst.HasExited }) "exit $($inst.ExitCode)"
Check-Renamed "update"
Check "[update] GSpot runs again from GSpot.exe (the installer opened it)" (Wait-Until 60 { @(Get-Process -Name GSpot -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $New }).Count -ge 1 }) "$((Procs | ForEach-Object { "$($_.Id) $($_.Path)" }) -join '; ')"
Check "[update] no grammarlama process" (@(Get-Process -Name grammarlama -ErrorAction SilentlyContinue).Count -eq 0) ""
Stop-All
Start-Process (StartLnk) | Out-Null
Check "[update] the Start menu shortcut opens $want" (Wait-Until 30 { @(Get-Process -Name GSpot -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $New }).Count -ge 1 }) "$((Procs | ForEach-Object { "$($_.Id) $($_.Path)" }) -join '; ')"
Stop-All

# 2. By hand while the old version runs: the new installer closes grammarlama.exe itself (hooks.nsh).
Uninstall-All
Install-Old
Start-Old
$inst = Start-Process $NewInstaller -ArgumentList "/P" -PassThru
Check "[by hand] the installer finishes" (Wait-Until 180 { $inst.HasExited }) "exit $($inst.ExitCode)"
Check "[by hand] the old process was closed" (@(Get-Process -Name grammarlama -ErrorAction SilentlyContinue).Count -eq 0) "$((Procs | ForEach-Object { "$($_.Id) $($_.Path)" }) -join '; ')"
Check-Renamed "by hand"

# 3. Silent uninstall, with a stray grammarlama.exe in the folder: nothing stays.
Stop-All
Copy-Item $New $Old -Force
$un = Join-Path $Dir "uninstall.exe"
Start-Process $un -ArgumentList "/S" -Wait | Out-Null
Check "[uninstall] the install folder is gone" (Wait-Until 30 { -not (Test-Path $Dir) }) "$((Get-ChildItem $Dir -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', ')"
Check "[uninstall] the Start menu and desktop shortcuts are gone" (-not (StartLnk) -and -not (Test-Path $Desk)) ""
Check "[uninstall] the uninstall entry is gone" (-not (Entry)) ""
Remove-Item $Pin -Force -ErrorAction SilentlyContinue

"`n$($script:pass) passed, $($script:fails) failed ($From -> $want)." | Add-Content $results
Write-Host "rename proof: $($script:pass) passed, $($script:fails) failed"
exit $script:fails
