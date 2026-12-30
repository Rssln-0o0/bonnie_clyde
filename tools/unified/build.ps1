# Universal development target. A separate manifest keeps the SDK out of ASI builds.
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
name = "bc_universal"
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
$script = (Get-Content -Raw "$root/mods/bc_coop/build.rs").Replace('fn main() {','fn main() { println!("cargo:rustc-cfg=wingvin"); println!("cargo:rustc-cfg=unified");')
$script | Set-Content -LiteralPath "$dir/build.rs" -Encoding ascii
Copy-Item "$root/Cargo.lock" "$dir/Cargo.lock"

$previousTarget = $env:CARGO_TARGET_DIR
try {
    $env:CARGO_TARGET_DIR = Join-Path $dir 'target'
    cargo test --offline --manifest-path $manifest --lib --quiet -- --test-threads=1
    if ($LASTEXITCODE) { throw 'Universal tests failed' }
    cargo build --offline --locked --manifest-path $manifest
    if ($LASTEXITCODE) { throw 'Universal build failed' }
    python "$PSScriptRoot/package.py" "$dir/target/debug/bc_coop.dll" "$dir/dist" "$sdk/LICENSE" "$version"
    if ($LASTEXITCODE) { throw 'Verification or packaging failed' }
} finally { $env:CARGO_TARGET_DIR = $previousTarget }
