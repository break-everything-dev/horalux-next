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

# The programs contain Rust libraries whose licences ask that their text comes
# along (on Linux everyone builds from source, which has them all).
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$registries = (Get-ChildItem (Join-Path $cargoHome "registry\src") -Directory).FullName
$tree = cargo tree --locked -p horalux -p horalux-gui -e normal --target x86_64-pc-windows-msvc `
    --prefix none --format "{p}|{l}|{r}"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$list = @()
$texts = [ordered]@{}
foreach ($line in $tree -replace ' \(\*\)$' | Sort-Object -Unique) {
    # Without a match: an empty line, or one of our own crates (with its folder).
    if ($line -notmatch '^(\S+) v(\S+?)( \(proc-macro\))?\|(.*)\|(.*)$') { continue }
    $crate = "$($Matches[1]) $($Matches[2])"
    $list += "$crate  ($($Matches[4]))  $($Matches[5])"
    $folder = $registries | ForEach-Object { Join-Path $_ "$($Matches[1])-$($Matches[2])" } |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $folder) { throw "no source of $crate in $cargoHome" }
    Get-ChildItem $folder -File | Where-Object Name -match '^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)' | ForEach-Object {
        $text = [IO.File]::ReadAllText($_.FullName).Replace("`r`n", "`n").Trim()
        $texts[$text] = @($texts[$text]) + $crate | Where-Object { $_ } | Select-Object -Unique
    }
}
$rule = "`n`n" + "=" * 78 + "`n"
$all = "The Rust libraries inside horalux.exe and horalux-gui.exe.`n`n" + ($list -join "`n")
foreach ($text in $texts.Keys) { $all += $rule + (@($texts[$text]) -join ", ") + "`n`n" + $text }
[IO.File]::WriteAllText((Join-Path $stage "licenses\LIBRARIES.txt"), $all + "`n")
"$($list.Count) libraries, $($texts.Count) licence texts"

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
