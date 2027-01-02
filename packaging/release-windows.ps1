# Builds and checks dist/rmlx-<version>-x86_64-pc-windows-msvc.zip and, without MEGA, the same with -nomega, through
# `just release-windows <version>`.
# -LowMemory: thin LTO, when fat LTO runs out of memory. /d1trimfile hides the build paths in aws-lc's C files, which
# --remap-path-prefix doesn't reach. MEGA_SDK_DIR names the SDK that mega-rs's sdk/build.sh built; crt-static matches it
# and lets the bot run on a Windows without the Visual C++ runtime. -Test alone builds the `quick` profile into
# <target>/quick for trying a change: no version, no zip, no sums, nothing in dist/, and MEGA only with MEGA_SDK_DIR.
[CmdletBinding(DefaultParameterSetName = 'Release')]
param(
    [Parameter(Mandatory, Position = 0, ParameterSetName = 'Release')][string]$Version,
    [Parameter(ParameterSetName = 'Release')][switch]$LowMemory,
    [Parameter(Mandatory, ParameterSetName = 'Test')][switch]$Test
)
$ErrorActionPreference = 'Stop'
if (-not $Test -and $Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') { throw "not a semver: $Version" }
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$target = 'x86_64-pc-windows-msvc'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$out = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$env:RUSTFLAGS = "-Ctarget-feature=+crt-static --remap-path-prefix=$root=/src --remap-path-prefix=$cargoHome=/cargo --remap-path-prefix=$rustupHome=/rustup --remap-path-prefix=$out=/target"
$short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($cargoHome).ShortPath
$env:CFLAGS = "$env:CFLAGS /d1trimfile:$cargoHome\ /d1trimfile:$short\ /d1trimfile:$HOME\ /d1trimfile:$out\"
if ($Test) {
    $env:RUSTFLAGS += ' -Clinker=rust-lld'
    $env:CARGO_INCREMENTAL = '1'
    cargo build --locked --profile quick --jobs 6 -p rmlx --features mongo,mega
    if ($LASTEXITCODE) { throw 'build failed' }
    $exe = Join-Path $out 'quick/rmlx.exe'
    & $exe --version
    if ($LASTEXITCODE) { throw 'the test build does not run' }
    "test build, not a release: $exe"
    return
}

$env:MEGA_SDK_REQUIRED = '1'
$lto = if ($LowMemory) { '--', '-Clto=thin' } else { @() }
foreach ($suffix in '', '-nomega') {
    $features = if ($suffix) { 'mongo' } else { 'mongo,mega' }
    cargo auditable rustc --locked --release --jobs 4 -p rmlx --features $features @lto
    if ($LASTEXITCODE) { throw 'build failed' }
    $exe = Join-Path $out 'release/rmlx.exe'
    $said = & $exe --version
    if (-not $said.StartsWith("rmlx $Version ")) { throw "the binary says '$said', not ${Version}: set the workspace version first" }
    if (($said -match '[(, ]mega[,)]') -eq [bool]$suffix) { throw "the wrong build for '$suffix': '$said'" }

    $stage = Join-Path $root "dist/stage-$Version$suffix"
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item $exe, 'config_sample.toml', 'README.md', 'packaging/run.cmd', 'packaging/setup.cmd', 'packaging/setup.ps1' $stage
    $zip = Join-Path $root "dist/rmlx-$Version-$target$suffix.zip"
    Remove-Item -Force $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
    Remove-Item -Recurse -Force $stage
    bash packaging/check-image.sh $zip
    if ($LASTEXITCODE) { throw 'check-image.sh failed on the zip' }
}
bash packaging/sums.sh $Version
