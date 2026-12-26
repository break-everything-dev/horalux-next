# Build what Windows users download: an installer and a portable zip.
#
#   powershell -ExecutionPolicy Bypass -File scripts/build-windows-installer.ps1 [-NoBuild] [-Out DIR]
#
# -NoBuild packs what is already in target\release. Both files (and their
# SHA-256 checksums) go to -Out, target\windows by default. Needs Inno Setup 6
# (https://jrsoftware.org/isinfo.php) for the installer.

param(
    [switch]$NoBuild,
    [string]$Out = "target\windows"
)
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
if (-not $NoBuild) {
    cargo build --release --locked -p horalux -p horalux-gui
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$iscc = @(
    (Get-Command iscc -ErrorAction SilentlyContinue).Source
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 is not installed (https://jrsoftware.org/isinfo.php)" }

# Everything that is installed, as it will lie in the program folder.
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$name = "horalux-$version-windows-x64"
$stage = Join-Path $Out $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory (Join-Path $stage "licenses") | Out-Null
Copy-Item target\release\horalux.exe, target\release\horalux-gui.exe $stage
Copy-Item LICENSE, THIRD_PARTY.md, crates\horalux-render\assets\fonts\LICENSE-Inter.txt (Join-Path $stage "licenses")
Copy-Item crates\horalux-gui\assets\fonts\OFL.txt (Join-Path $stage "licenses\OFL-DM-Sans-DM-Mono.txt")

$repository = (Get-Location).Path
& $iscc /Qp "/DVersion=$version" "/DSourceDir=$stage" "/DOutputDir=$Out" "$repository\dist\windows\horalux.iss"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$zip = Join-Path $Out "$name-portable.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force $stage

$files = "$name-setup.exe", "$name-portable.zip"
$sums = foreach ($f in $files) {
    "{0}  {1}" -f (Get-FileHash (Join-Path $Out $f) -Algorithm SHA256).Hash.ToLower(), $f
}
# Unix line ends, for `sha256sum -c`.
[IO.File]::WriteAllText((Join-Path $Out "SHA256SUMS.txt"), ($sums -join "`n") + "`n")
Get-ChildItem $Out | ForEach-Object { "{0,8:N1} MB  {1}" -f ($_.Length / 1MB), $_.Name }
$sums
