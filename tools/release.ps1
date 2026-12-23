<#
.SYNOPSIS
Bumps the Bonnie & Clyde workspace version and commits it. -Push sends the commit to CI.
Only a separate matching version tag publishes a GitHub prerelease.

Commit your changes first: this script only commits the version bump.

.EXAMPLE
tools\release.ps1            # 0.1.0 -> 0.1.1, committed, not pushed
tools\release.ps1 minor      # 0.1.1 -> 0.2.0
tools\release.ps1 1.0.0 -Push
#>
param(
    # patch, minor, major, or a version such as 0.3.0.
    [string]$Bump = "patch",
    # Push the commit, which starts CI on GitHub.
    [switch]$Push
)

$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)

function Invoke-Git {
    # Git writes warnings (such as line-ending notes) to stderr; with "Stop"
    # Windows PowerShell would turn those into errors, so only the exit code
    # counts here.
    $old = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $out = & git @args 2>&1 | ForEach-Object { "$_" }
    } finally {
        $ErrorActionPreference = $old
    }
    if ($LASTEXITCODE -ne 0) { throw "git $($args -join ' ') failed: $out" }
    $out
}

# Only the bump goes in the release commit.
$dirty = Invoke-Git status --porcelain
if ($dirty) {
    throw "commit or stash your changes first:`n$($dirty -join "`n")"
}
$branch = "$(Invoke-Git rev-parse --abbrev-ref HEAD)".Trim()
if ($branch -ne "main") {
    throw "releases are made from main (you are on $branch)"
}

$toml = [IO.File]::ReadAllText("$PWD\Cargo.toml")
$m = [regex]::Match($toml, '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"')
if (-not $m.Success) { throw "no version = ""x.y.z"" in Cargo.toml" }
[int]$major = $m.Groups[1].Value
[int]$minor = $m.Groups[2].Value
[int]$patch = $m.Groups[3].Value
$old = "$major.$minor.$patch"

switch -Regex ($Bump) {
    '^patch$' { $new = "$major.$minor.$($patch + 1)" }
    '^minor$' { $new = "$major.$($minor + 1).0" }
    '^major$' { $new = "$($major + 1).0.0" }
    '^\d+\.\d+\.\d+$' { $new = $Bump }
    default { throw "say patch, minor, major or a version such as 0.3.0 (not $Bump)" }
}
if ([version]$new -le [version]$old) {
    throw "$new is not newer than $old"
}
# Maintainers create tags: fetch them before checking this one is new.
Invoke-Git fetch --tags --quiet | Out-Null
if (Invoke-Git tag --list "v$new") { throw "v$new already exists" }

# The version line (kept byte for byte otherwise), then Cargo.lock's copies.
$toml = $toml.Substring(0, $m.Index) + "version = ""$new""" + $toml.Substring($m.Index + $m.Length)
[IO.File]::WriteAllText("$PWD\Cargo.toml", $toml)
& cargo update --workspace --offline --quiet
if ($LASTEXITCODE -ne 0) { throw "cargo update failed: put Cargo.toml back with: git checkout Cargo.toml" }

Invoke-Git add Cargo.toml Cargo.lock | Out-Null
Invoke-Git commit -m "Release v$new" | Out-Null
Write-Host "Bonnie & Clyde $old -> $new, committed as ""Release v$new""."

if ($Push) {
    Invoke-Git push | Out-Null
    Write-Host "Pushed for CI. Review the build before tagging v$new."
} else {
    Write-Host "Push to run CI. Publish only after testing the matching tag."
}
