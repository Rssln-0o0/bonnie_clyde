# Requires the pinned clean SDK checkout and x86_64 MSVC Rust 1.98 or newer.
param([Parameter(Mandatory)][string]$Upstream, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$pin = '12f49f4577ebb15386f9021e3c7775c4697507d4'
$Upstream = (Resolve-Path -LiteralPath $Upstream).Path
$rev = git -C $Upstream rev-parse HEAD
if ($LASTEXITCODE -or $rev -ne $pin) { throw "Expected WingVIn commit $pin" }
$dirty = git -C $Upstream status --short --untracked-files=all -- crates/pengvin-mod
if ($LASTEXITCODE -or $dirty) { throw 'Expected a clean upstream SDK' }
if ((rustc -Vv) -notcontains 'host: x86_64-pc-windows-msvc') { throw 'Expected Windows MSVC x64 Rust' }
if (Test-Path -LiteralPath $Out) { throw 'Choose a new staging directory' }
$Out = (New-Item -ItemType Directory -Path $Out).FullName
$sdk = Join-Path $Upstream 'crates/pengvin-mod'
$lib = Join-Path $Out 'libpengvin_mod.rlib'
$dll = Join-Path $Out 'bc_w0.dll'
$test = Join-Path $Out 'smoke.exe'
rustc --edition=2024 --crate-name pengvin_mod --crate-type rlib "$sdk/src/lib.rs" -o $lib
if ($LASTEXITCODE) { throw 'SDK compilation failed' }
rustc --edition=2024 --crate-name bc_w0 --crate-type cdylib "$PSScriptRoot/probe.rs" -Dwarnings --extern "pengvin_mod=$lib" -o $dll
if ($LASTEXITCODE) { throw 'Probe compilation failed' }
rustc --edition=2024 "$PSScriptRoot/smoke.rs" -Dwarnings --extern "pengvin_mod=$lib" -o $test
if ($LASTEXITCODE) { throw 'Test host compilation failed' }
& $test $dll "$Out/mock-logs"
if ($LASTEXITCODE) { throw 'W0 smoke test failed' }
$package = (New-Item -ItemType Directory -Path "$Out/bonnie-clyde-w0").FullName
Copy-Item -LiteralPath $dll,"$PSScriptRoot/mod.toml","$PSScriptRoot/icon.svg" -Destination $package
Copy-Item -LiteralPath "$sdk/LICENSE" -Destination "$package/PengVIn-SDK-LICENSE.txt"
Copy-Item -LiteralPath "$PSScriptRoot/../../LICENSE" -Destination "$package/LICENSE.txt"
Write-Output "Private test folder only: $package"
