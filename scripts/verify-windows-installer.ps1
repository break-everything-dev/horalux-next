# Install, update and uninstall Horalux with the installer, and check that
# everything arrives, keeps working and goes away again.
#
#   powershell -ExecutionPolicy Bypass -File scripts/verify-windows-installer.ps1 [-Dir target\windows]
#
# For CI or a virtual machine: it uses the real program folder and settings of
# the user who runs it. It refuses to run where Horalux is installed.

param([string]$Dir = "target\windows")
$ErrorActionPreference = "Stop"
$setup = (Get-ChildItem (Join-Path $Dir "*-setup.exe") | Select-Object -First 1).FullName
$zip = (Get-ChildItem (Join-Path $Dir "*-portable.zip") | Select-Object -First 1).FullName
$app = Join-Path $env:LOCALAPPDATA "Programs\Horalux"
$horalux = Join-Path $app "horalux.exe"
$state = Join-Path $env:LOCALAPPDATA "horalux"
$settings = Join-Path $env:APPDATA "horalux"
$run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$shortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Horalux.lnk"
if ((Test-Path $app) -or (Test-Path $settings)) { throw "Horalux is in use here: this script is for a clean machine" }

$script:failed = 0
function Check([string]$what, [bool]$ok, [string]$detail = "") {
    if ($ok) { Write-Host "PASS  $what" }
    else { $script:failed++; Write-Host "FAIL  $what   $detail" -ForegroundColor Red }
}
# Not Start-Process -Wait, which also waits for what the program started: the
# clock.
function Quietly([string]$file, [string[]]$arguments) {
    $p = Start-Process $file -ArgumentList $arguments -PassThru
    $null = $p.Handle # without it there is no exit code later
    if (-not $p.WaitForExit(120000)) { $p.Kill(); return "still running after 2 minutes" }
    $p.ExitCode
}
function UserPath { [string](Get-ItemProperty "HKCU:\Environment" -ErrorAction SilentlyContinue).Path }
function ClockPid { $s = & $horalux --json status | Out-String | ConvertFrom-Json; if ($s.running) { $s.pid } }
$pathBefore = UserPath
$silent = "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"

# ---------------------------------------------------------------- install
Check "install" ((Quietly $setup ($silent + "/TASKS=autostart,path")) -eq 0)
foreach ($f in "horalux.exe", "horalux-gui.exe", "licenses\LICENSE", "licenses\THIRD_PARTY.md", "licenses\LICENSE-Inter.txt", "licenses\OFL-DM-Sans-DM-Mono.txt") {
    Check "installed: $f" (Test-Path (Join-Path $app $f))
}
$libraries = Get-Content (Join-Path $app "licenses\LIBRARIES.txt") -Raw -ErrorAction SilentlyContinue
Check "with the licences of the libraries" ($libraries -match "(?m)^calloop \S+  \(MIT\)" -and $libraries -match "Apache License") "$($libraries.Length) characters"
Check "in the Start menu" (Test-Path $shortcut)
Check "in PATH" ((UserPath) -split ";" -contains $app) (UserPath)
$entry = [string](Get-ItemProperty $run).Horalux
Check "starts at login" ($entry -eq "`"$app\horalux-gui.exe`" --start-clock") $entry
$info = (Get-Item $horalux).VersionInfo
Check "the program says what it is" ($info.FileDescription -eq "Horalux on-screen clock" -and $info.ProductName -eq "Horalux") $info
Check "nothing runs yet" ($null -eq (ClockPid))
# Without Microsoft's C runtime, which a fresh Windows lacks.
$needs = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($horalux))
Check "needs no Visual C++ runtime" ($needs -notmatch "(?i)vcruntime140|api-ms-win-crt")

# ----------------------------------------------------------------- update
& $horalux start | Out-Null
& $horalux set clock.seconds true | Out-Null
$first = ClockPid
Check "the installed clock runs" ($null -ne $first)
Check "update while it runs" ((Quietly $setup $silent) -eq 0)
$second = ClockPid
Check "the clock runs again after the update" ($null -ne $second -and $second -ne $first) "$first, $second"
Check "with its settings" ((& $horalux get clock.seconds) -eq "true")
Check "PATH has the folder once" (@((UserPath) -split ";" | Where-Object { $_ -eq $app }).Count -eq 1) (UserPath)
Check "it still starts at login" ([string](Get-ItemProperty $run).Horalux -eq $entry)

# -------------------------------------------------------------- uninstall
Check "uninstall while it runs" ((Quietly (Join-Path $app "unins000.exe") $silent) -eq 0)
# The uninstaller hands over to a copy of itself: wait for that one.
for ($i = 0; $i -lt 100 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 200 }
Check "the clock stopped" ($null -eq (Get-Process horalux -ErrorAction SilentlyContinue))
Check "the program folder is gone" (-not (Test-Path $app)) ((Get-ChildItem $app -Recurse -ErrorAction SilentlyContinue).FullName -join ", ")
Check "the Start menu entry is gone" (-not (Test-Path $shortcut))
Check "start at login is gone" ($null -eq (Get-ItemProperty $run).Horalux)
Check "PATH is as before" ((UserPath) -eq $pathBefore) "$(UserPath) / $pathBefore"
Check "log and window state are gone" (-not (Test-Path $state)) ((Get-ChildItem $state -Recurse -ErrorAction SilentlyContinue).FullName -join ", ")
Check "the settings stay" (Test-Path (Join-Path $settings "config.toml"))
Remove-Item -Recurse -Force $settings

# --------------------------------------------------------------- portable
$unpacked = Join-Path $env:TEMP "horalux-portable-$PID"
Expand-Archive $zip $unpacked
$portable = (Get-ChildItem $unpacked -Recurse -Filter horalux.exe).FullName
& $portable start | Out-Null
Check "the portable copy runs" ($LASTEXITCODE -eq 0)
& $portable stop | Out-Null
Check "and stops" ($LASTEXITCODE -eq 0)
Remove-Item -Recurse -Force $unpacked, $state, $settings -ErrorAction SilentlyContinue

Write-Host "$script:failed failed"
exit $script:failed
