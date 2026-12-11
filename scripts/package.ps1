<#
.SYNOPSIS
  Build the portable release: dist\soundbored-<version>-windows-x64.zip and dist\SHA256SUMS.

.DESCRIPTION
  1. Release build (if soundbored.exe is running from target\release, it is renamed out of the way
     first: Windows lets you rename a running exe but not overwrite it).
  2. Fails if the exe still imports the Visual C++ runtime (VCRUNTIME140.dll / MSVCP140.dll).
  3. Stages soundbored\soundbored.exe, an empty soundbored\data\ (which makes it portable),
     README.txt files, LICENSE (if present) and THIRD-PARTY-NOTICES.txt.
  4. Zips it and writes SHA256SUMS (what the in-app updater verifies).

.EXAMPLE
  powershell -File scripts\package.ps1
#>
param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
$exe = Join-Path $root 'target\release\soundbored.exe'
Write-Host "Packaging soundbored $version"

if (-not $SkipBuild) {
    $running = Get-Process soundbored -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
    if ($running) {
        $old = Join-Path $root 'target\release\soundbored.old.exe'
        Remove-Item $old -Force -ErrorAction SilentlyContinue
        Rename-Item $exe 'soundbored.old.exe'
        Write-Host 'soundbored is running from target\release: renamed it to soundbored.old.exe so the build can replace it.'
    }
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
}

# The exe must run without the Visual C++ Redistributable.
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = $null
if (Test-Path $vswhere) {
    $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
}
if ($dumpbin) {
    $deps = & $dumpbin /nologo /dependents $exe
    if ($deps -match '(?i)vcruntime|msvcp') {
        throw "soundbored.exe still imports the VC++ runtime:`n$($deps -join "`n")"
    }
    Write-Host 'OK: no VC++ runtime imports.'
} else {
    Write-Warning 'dumpbin.exe not found (Visual Studio build tools); skipped the VC++ runtime check.'
}

# Stage the portable folder.
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist 'stage\soundbored'
Remove-Item (Join-Path $dist 'stage') -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path (Join-Path $stage 'data') | Out-Null
Copy-Item $exe $stage
Set-Content -Encoding utf8 -Path (Join-Path $stage 'data\README.txt') -Value @'
soundbored keeps its settings, clips and downloaded tools in this folder.
Because it's here, soundbored is portable: move or copy the whole soundbored folder and everything
comes with it. Delete this data folder to start fresh (soundbored will then use %APPDATA%\soundbored
unless you make a new empty "data" folder here).
'@
Set-Content -Encoding utf8 -Path (Join-Path $stage 'README.txt') -Value @"
soundbored $version - a soundboard for game voice chat.

Run soundbored.exe. A setup wizard walks you through the rest (about three minutes).
If Windows SmartScreen says "Windows protected your PC", choose More info, then Run anyway:
the exe isn't code-signed yet.

Privacy: no accounts, no telemetry. soundbored goes online only to search or download sounds,
to download the tools it needs, and to check for updates once a day (Settings > About turns this
off). Player clips are transcribed on this PC.
"@
if (Test-Path LICENSE) { Copy-Item LICENSE $stage }

# Third-party notices: full licence texts with cargo-about (about.toml + about.hbs). Without it,
# a list of every crate with its licence and source, which is fine for a local test zip but not
# for a public release (MIT, Apache and BSD need their texts shipped), so CI refuses to fall back.
$notices = Join-Path $stage 'THIRD-PARTY-NOTICES.txt'
$about = Get-Command cargo-about -ErrorAction SilentlyContinue
if ($about -and (Test-Path about.hbs)) {
    # -o, not a pipe: cargo-about refuses PowerShell redirection (it re-encodes the text).
    cargo about generate --locked -o $notices about.hbs
    if ($LASTEXITCODE -ne 0) { throw 'cargo about generate failed (a dependency licence missing from about.toml?)' }
} else {
    if ($env:CI) { throw 'cargo-about is required to build a release in CI (full third-party licence texts).' }
    Write-Warning 'cargo-about not installed: writing a crate/licence list instead of full licence texts (cargo install cargo-about --locked --features cli).'
    $meta = cargo metadata --format-version 1 --locked | ConvertFrom-Json
    $lines = @("soundbored $version uses the following open-source software.", '')
    foreach ($p in ($meta.packages | Where-Object { $_.name -ne 'soundbored' } | Sort-Object name, version)) {
        $lines += "$($p.name) $($p.version) - $($p.license) - $($p.repository)"
    }
    Set-Content -Encoding utf8 -Path $notices -Value $lines
}
Add-Content -Encoding utf8 -Path $notices -Value @(
    ''
    '================================================================================'
    'Icons: Phosphor Icons (MIT), https://phosphoricons.com'
    ''
    'Downloaded on demand into the data folder (not included in this zip):'
    '  yt-dlp (Unlicense) https://github.com/yt-dlp/yt-dlp'
    '  Deno (MIT) https://github.com/denoland/deno'
    '  whisper.cpp (MIT) https://github.com/ggml-org/whisper.cpp and its speech models (MIT)'
    '  DeepFilterNet (MIT / Apache-2.0) https://github.com/Rikorose/DeepFilterNet'
    'VB-Audio Virtual Cable is not included; it is linked from the setup wizard (https://vb-audio.com/Cable/).'
)

# Zip and checksum.
$zipName = "soundbored-$version-windows-x64.zip"
$zip = Join-Path $dist $zipName
Remove-Item $zip -Force -ErrorAction SilentlyContinue
Compress-Archive -Path $stage -DestinationPath $zip
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
Set-Content -Encoding ascii -NoNewline -Path (Join-Path $dist 'SHA256SUMS') -Value "$hash  $zipName`n"
Write-Host "Done: $zip"
Write-Host "      $(Join-Path $dist 'SHA256SUMS')"
