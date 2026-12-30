# W2 development target. A separate manifest keeps the SDK out of ASI builds.
param([Parameter(Mandatory)][string]$Upstream,[Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$pin = '602a0a24fba9b6c0b42326d4a5790169b5b941bc'
$rev = git -C $Upstream rev-parse HEAD
if ($LASTEXITCODE -or $rev -ne $pin) { throw "Expected WingVIn commit $pin" }
$dirty = git -C $Upstream status --short --untracked-files=all -- crates/pengvin-mod
if ($LASTEXITCODE -or $dirty) { throw 'Expected a clean SDK checkout' }
if ((rustc -Vv) -notcontains 'host: x86_64-pc-windows-msvc') { throw 'Windows x64 MSVC is required' }
$root = (Resolve-Path "$PSScriptRoot/../..").Path.Replace('\','/')
$sdk = (Resolve-Path "$Upstream/crates/pengvin-mod").Path.Replace('\','/')
if (Test-Path -LiteralPath $Out) { throw 'Choose an empty staging location' }
$dir = (New-Item -ItemType Directory -Path $Out).FullName
$manifest = Join-Path $dir Cargo.toml
$workspace = Get-Content -LiteralPath "$root/Cargo.toml" -Raw
$version = [regex]::Match($workspace,'(?m)^version = "([^"]+)"').Groups[1].Value
if (!$version) { throw 'Missing B&C version' }
$win = (Get-Content "$root/mods/bc_coop/Cargo.toml" | Where-Object { $_ -match '^windows-sys = ' })
@"
[workspace]
[package]
name = "bc_wingvin"
version = "$version"
edition = "2024"
publish = false
[lib]
name = "bc_coop"
crate-type = ["cdylib"]
path = '$root/mods/bc_coop/src/lib.rs'
[dependencies]
larp-mod-api = { path = '$root/vendor/larp-mod-api' }
coop-net = { path = '$root/crates/coop-net' }
pengvin-mod = { path = '$sdk' }
$win
[lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
"@ | Set-Content -LiteralPath $manifest -Encoding utf8
$script = (Get-Content -Raw "$root/mods/bc_coop/build.rs").Replace('fn main() {','fn main() { println!("cargo:rustc-cfg=wingvin");')
$script | Set-Content -LiteralPath "$dir/build.rs" -Encoding ascii
Copy-Item "$root/Cargo.lock" "$dir/Cargo.lock"
$envBefore = $env:CARGO_TARGET_DIR
try {
    $env:CARGO_TARGET_DIR = "$dir/target"
    cargo test --offline --manifest-path $manifest --lib --quiet
    if ($LASTEXITCODE) { throw 'WingVIn tests failed' }
    cargo build --locked --offline --manifest-path $manifest
    if ($LASTEXITCODE) { throw 'WingVIn build failed' }
    python "$PSScriptRoot/verify.py" "$dir/target/debug/bc_coop.dll"
    if ($LASTEXITCODE) { throw 'Native export verification failed' }
} finally { $env:CARGO_TARGET_DIR = $envBefore }

$package = (New-Item -ItemType Directory -Path "$dir/bonnie-clyde").FullName
Copy-Item -LiteralPath "$dir/target/debug/bc_coop.dll","$PSScriptRoot/mod.toml","$PSScriptRoot/../wingvin-w0/icon.svg","$root/LICENSE","$root/ATTRIBUTION.md" -Destination $package
if ((Get-Content -LiteralPath "$package/mod.toml" -Raw) -notmatch ('(?m)^version = "' + [regex]::Escape($version) + '"')) { throw 'Update the WingVIn manifest version' }
Copy-Item -LiteralPath "$root/vendor/larp-mod-api/NATIVES-LICENSE" -Destination $package
Copy-Item -LiteralPath "$sdk/LICENSE" -Destination "$package/PengVIn-SDK-LICENSE.txt"
Copy-Item -LiteralPath "$PSScriptRoot/README.md" -Destination $dir
Write-Output "Private W2 development package at $package"
