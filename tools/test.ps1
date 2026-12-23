<#
.SYNOPSIS
The test to run after every update: builds, tests and lints the workspace,
builds the release, checks the log checker, and (with switches) installs the
mod, checks a game log, or starts the bot for a run in the game.

.DESCRIPTION
Runs every step in turn and prints a PASS/FAIL table at the end. Only a
failed build stops it early. Exit code 0 when every step passed, 1 otherwise.

Steps:
  build         cargo build --workspace
  test          cargo test --workspace
  clippy        cargo clippy --workspace --all-targets: any warning in mods\
                or crates\ fails (vendor\ is not ours)
  release       cargo build --release -p bc_coop -p bc_coop_bot
  check_log     python tools\check_log.py --selftest
  install       (-Install) copies the release into VODKA and Larp
  log           (-Log PATH or -LatestLog) checks a game log, and shows the
                last crash from the crash log if it came after the log began
  bot           (-Bot) starts bc_coop_bot hosting with a crowd, in a new window
  auto          (-Auto) the unattended test, nobody at the keyboard: installs,
                asks the mod for a test (autotest.txt), starts bc_coop_bot
                --auto and the game as the VODKA launcher would, waits for
                the mod's verdict (autotest-result.txt), closes the game,
                then checks the game's log and merges it with the bot's.
                With -CloseGame it first closes a game left running.
  autoguest     (-AutoGuest) the same, the other way round: bc_coop_bot hosts and
                the game joins it, for what the guest shows of the host's
                world (street, missions, fires, doors, weather)
  phoneprobe    (-PhoneProbe) the unattended phone probe: installs, asks the
                mod for it (phoneprobe.txt), starts the game, waits until the
                mod has taken the phone out, opened Settings and moved
                through its rows (phoneprobe-result.txt), closes the game,
                and prints the probe's notes and the research lines logged.
                With -CloseGame it first closes a game left running.

.EXAMPLE
tools\test.ps1
tools\test.ps1 -Install
tools\test.ps1 -LatestLog
tools\test.ps1 -Log "E:\Gta6lol\New folder\VODKA\mods\bc_coop\logs\bc_coop-20261217-142648.log"
tools\test.ps1 -Install -Bot
tools\test.ps1 -Auto -CloseGame
tools\test.ps1 -AutoGuest
tools\test.ps1 -PhoneProbe -CloseGame
#>
param(
    # Copy the release build into the game folders.
    [switch]$Install,
    # The VODKA mods folder (bc_coop.asi goes here; with VISE, in plugins beside it).
    [string]$VodkaMods = "E:\Gta6lol\New folder\VODKA\mods",
    # The Larp mods folder (bc_coop.dll goes here, if the folder exists).
    [string]$LarpMods = "E:\Gta6lol\Larp\mods",
    # Check this game log.
    [string]$Log = "",
    # Check the newest bc_coop-*.log in the mod's logs folder.
    [switch]$LatestLog,
    # The game's crash log.
    [string]$CrashLog = "E:\Gta6lol\VODKA\data\7952987A\crashes.log",
    # Start bc_coop_bot hosting with a crowd, for a run in the game.
    [switch]$Bot,
    # How big the bot's crowd is.
    [int]$Crowd = 12,
    # The unattended test (implies -Install).
    [switch]$Auto,
    # The unattended test with the bot hosting and the game joining.
    [switch]$AutoGuest,
    # With -Auto: close a game that is running first (unsaved progress is lost).
    [switch]$CloseGame,
    # With -Auto: the most the whole test may take, in minutes.
    [int]$AutoMinutes = 30,
    # With -Auto: how long the game may take to put the player in the world.
    [int]$WorldMinutes = 10,
    # With -Auto: the car model (hex) the bot drives in its fast-car step.
    # Default: test_car, else test_police, from the mod's settings.
    [string]$BotCar = "",
    # -AutoGuest: a real door for the bot to open, "HEX,X,Y,Z". Default: the
    # last one a host run sent (the bot's logs), if there is one.
    [string]$BotDoor = "",
    # With -Auto: don't press Enter in the game's window while it loads.
    [switch]$NoEnter,
    # The unattended phone probe (implies -Install).
    [switch]$PhoneProbe,
    # With -PhoneProbe: the log lines to print (a regular expression).
    [string]$ProbeLines = "Test 4[0-9]|phoneprobe"
)

$ErrorActionPreference = "Continue"
if ($AutoGuest) { $Auto = $true }
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# With VISE installed beside vodka.exe, the mod lives in VISE's plugins
# folder and keeps its settings and logs in a bc_coop folder beside
# ViceHook.dll, which is then beside vodka.exe too.
$vodkaRoot = Split-Path -Parent $VodkaMods
$vodkaVise = Join-Path $vodkaRoot "vise_core.dll"
$dataDir = if (Test-Path $vodkaVise) { Join-Path $vodkaRoot "bc_coop" } else { Join-Path $VodkaMods "bc_coop" }

$results = New-Object System.Collections.Generic.List[object]
function Add-Result([string]$Step, [string]$Result, [string]$Note) {
    $results.Add([pscustomobject]@{ Step = $Step; Result = $Result; Note = $Note })
    $color = "Green"
    if ($Result -eq "FAIL") { $color = "Red" } elseif ($Result -ne "PASS") { $color = "Yellow" }
    Write-Host ("[{0}] {1} {2}" -f $Result, $Step, $Note) -ForegroundColor $color
}

function Write-Table {
    Write-Host ""
    Write-Host "==================== results ====================" -ForegroundColor Cyan
    $results | Format-Table -AutoSize -Wrap | Out-String -Width 200 | Write-Host
    $failed = @($results | Where-Object { $_.Result -eq "FAIL" })
    if ($failed.Count -gt 0) {
        Write-Host ("FAIL: {0} of {1} steps failed" -f $failed.Count, $results.Count) -ForegroundColor Red
    } else {
        Write-Host ("PASS: all {0} steps" -f $results.Count) -ForegroundColor Green
    }
    return $failed.Count
}

# Runs a command, shows its output as it comes, and gives its exit code and
# the lines it wrote (stderr included).
function Invoke-Step([string]$Exe, [string[]]$Arguments) {
    Write-Host ""
    Write-Host ("> {0} {1}" -f $Exe, ($Arguments -join " ")) -ForegroundColor Cyan
    $lines = New-Object System.Collections.Generic.List[string]
    # cmd /c merges stderr into stdout without PowerShell 5.1 turning each
    # stderr line into an error record.
    $quoted = ($Arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join " "
    & cmd.exe /c "$Exe $quoted 2>&1" | ForEach-Object {
        $lines.Add([string]$_)
        Write-Host $_
    }
    return [pscustomobject]@{ Code = $LASTEXITCODE; Lines = $lines }
}

function Test-GameRunning {
    # The game, not its launcher: a launcher left open holds none of the mod's files.
    $names = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { ($_.ProcessName -like "vodka*" -or $_.ProcessName -like "larp*") -and $_.ProcessName -notlike "*launcher*" } | ForEach-Object { $_.ProcessName })
    return $names
}

# ---------------------------------------------------------------- build

$r = Invoke-Step "cargo" @("build", "--workspace")
if ($r.Code -ne 0) {
    Add-Result "build" "FAIL" "cargo build --workspace failed: nothing else can run"
    $null = Write-Table
    exit 1
}
Add-Result "build" "PASS" ""

# ---------------------------------------------------------------- test

# --no-fail-fast: every crate's tests run, even after one fails.
$r = Invoke-Step "cargo" @("test", "--workspace", "--no-fail-fast")
$passed = 0
$failedTests = 0
foreach ($l in $r.Lines) {
    if ($l -match "test result: \w+\. (\d+) passed; (\d+) failed") {
        $passed += [int]$Matches[1]
        $failedTests += [int]$Matches[2]
    }
}
if ($r.Code -eq 0) {
    Add-Result "test" "PASS" "$passed passed"
} else {
    # The link tests time real sockets; with the game running on this PC one
    # can miss its window. The names that failed, then one more full run.
    $names = @($r.Lines | Where-Object { $_ -match "^test (\S+) \.\.\. FAILED" } | ForEach-Object { $Matches[1] })
    Write-Host "test: $failedTests failed ($($names -join ', ')): running the tests once more" -ForegroundColor Yellow
    $again = Invoke-Step "cargo" @("test", "--workspace", "--no-fail-fast")
    if ($again.Code -eq 0) {
        Add-Result "test" "WARN" "passed on a second run; flaky the first time: $($names -join ', ')"
    } else {
        Add-Result "test" "FAIL" "$passed passed, $failedTests failed twice (or a test did not build): $($names -join ', ')"
    }
}

# ---------------------------------------------------------------- clippy

$r = Invoke-Step "cargo" @("clippy", "--workspace", "--all-targets")
$ours = New-Object System.Collections.Generic.List[string]
$theirs = 0
$current = $null
foreach ($l in $r.Lines) {
    if ($l -match "^(warning|error)(\[\w+\])?: (.*)$") {
        $current = $l
        continue
    }
    if ($current -and $l -match "^\s*-->\s*(\S+?):\d+") {
        $file = $Matches[1] -replace "/", "\"
        if ($file -match "^(mods|crates)\\") {
            $ours.Add("$file : $current")
        } else {
            $theirs += 1
        }
        $current = $null
    }
}
if ($r.Code -ne 0) {
    Add-Result "clippy" "FAIL" "clippy failed to run or found errors ($($ours.Count) in mods\ or crates\)"
} elseif ($ours.Count -gt 0) {
    Add-Result "clippy" "FAIL" "$($ours.Count) warning(s) in mods\ or crates\"
    $ours | Select-Object -Unique | ForEach-Object { Write-Host "    $_" -ForegroundColor Red }
} else {
    $note = ""
    if ($theirs -gt 0) { $note = "($theirs in vendor\, ignored)" }
    Add-Result "clippy" "PASS" $note
}

# ---------------------------------------------------------------- release

$r = Invoke-Step "cargo" @("build", "--release", "-p", "bc_coop", "-p", "bc_coop_bot")
$releaseOk = $r.Code -eq 0
if ($releaseOk) {
    Add-Result "release" "PASS" "target\release\bc_coop.dll, bc_coop_bot.exe"
} else {
    Add-Result "release" "FAIL" "cargo build --release failed"
}

# ---------------------------------------------------------------- check_log

$r = Invoke-Step "python" @("tools\check_log.py", "--selftest")
if ($r.Code -eq 0) { Add-Result "check_log" "PASS" "self-test" } else { Add-Result "check_log" "FAIL" "self-test failed" }

# ---------------------------------------------------------------- install

if ($Auto -or $PhoneProbe) {
    $Install = $true
    $running = Test-GameRunning
    if ($running.Count -gt 0 -and $CloseGame) {
        Write-Host ("closing the game ({0}) for the unattended test" -f (($running | Select-Object -Unique) -join ", ")) -ForegroundColor Yellow
        Get-Process -ErrorAction SilentlyContinue | Where-Object { ($_.ProcessName -like "vodka*" -or $_.ProcessName -like "larp*") -and $_.ProcessName -notlike "*launcher*" } | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 5
    }
}

if ($Install) {
    $running = Test-GameRunning
    if (-not $releaseOk) {
        Add-Result "install" "FAIL" "no release build to install"
    } elseif ($running.Count -gt 0) {
        Add-Result "install" "FAIL" ("the game is running ({0}): close it first, its files are in use" -f (($running | Select-Object -Unique) -join ", "))
    } else {
        $dll = Join-Path $root "target\release\bc_coop.dll"
        $pdb = Join-Path $root "target\release\bc_coop.pdb"
        $notes = New-Object System.Collections.Generic.List[string]
        $ok = $true
        try {
            if (-not (Test-Path $VodkaMods)) { throw "no VODKA mods folder at $VodkaMods (-VodkaMods)" }
            # With VISE, plugins go in its plugins folder, on its ViceHook.
            $into = if (Test-Path $vodkaVise) { Join-Path $vodkaRoot "plugins" } else { $VodkaMods }
            $asi = Join-Path $into "bc_coop.asi"
            if (Test-Path $asi) { Copy-Item $asi "$asi.bak" -Force -ErrorAction Stop }
            Copy-Item $dll $asi -Force -ErrorAction Stop
            if (Test-Path $pdb) { Copy-Item $pdb (Join-Path $into "bc_coop.pdb") -Force -ErrorAction Stop }
            if ((Test-Path $vodkaVise) -and (Test-Path (Join-Path $VodkaMods "ViceHook.dll"))) {
                $notes.Add("WARNING: mods\ViceHook.dll is back beside VISE; move it to mods_disabled_external")
            }
            $notes.Add("VODKA: $asi (old one in bc_coop.asi.bak)")
        } catch {
            $ok = $false
            $notes.Add("VODKA: $_")
        }
        if (Test-Path $LarpMods) {
            try {
                Copy-Item $dll (Join-Path $LarpMods "bc_coop.dll") -Force -ErrorAction Stop
                if (Test-Path $pdb) { Copy-Item $pdb (Join-Path $LarpMods "bc_coop.pdb") -Force -ErrorAction Stop }
                $notes.Add("Larp: $LarpMods\bc_coop.dll")
            } catch {
                $ok = $false
                $notes.Add("Larp: $_")
            }
        } else {
            $notes.Add("Larp: no folder at $LarpMods, skipped")
        }
        if ($ok) { Add-Result "install" "PASS" ($notes -join "; ") } else { Add-Result "install" "FAIL" ($notes -join "; ") }
    }
}

# ---------------------------------------------------------------- auto

# Reads the mod's settings.txt (key = value lines) into a hashtable.
function Read-CoopSettings([string]$Path) {
    $set = @{}
    if (Test-Path $Path) {
        foreach ($l in Get-Content -Path $Path) {
            if ($l -match '^\s*(\w+)\s*=\s*(.*?)\s*$') { $set[$Matches[1]] = $Matches[2] }
        }
    }
    return $set
}

# Brings a window forward and presses Enter in it (the game reads real
# key presses, so it has to be the foreground window).
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class CoopKeys {
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    const byte VK_MENU = 0x12, VK_RETURN = 0x0D;
    const uint KEYUP = 2;
    public static void Enter(IntPtr h) {
        if (IsIconic(h)) ShowWindow(h, 9);
        // A tap of Alt lets this process move the focus.
        keybd_event(VK_MENU, 0, 0, UIntPtr.Zero);
        keybd_event(VK_MENU, 0, KEYUP, UIntPtr.Zero);
        SetForegroundWindow(h);
        Thread.Sleep(300);
        keybd_event(VK_RETURN, 0x1C, 0, UIntPtr.Zero);
        Thread.Sleep(80);
        keybd_event(VK_RETURN, 0x1C, KEYUP, UIntPtr.Zero);
    }
}
"@ -ErrorAction SilentlyContinue

# Saves what the game window shows (copied from the screen, so the window
# has to be in front) as a PNG: the phone probe's eyes.
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class CoopShot {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    public static string Save(IntPtr h, string path) {
        Rect r;
        if (!GetWindowRect(h, out r) || r.R - r.L < 16 || r.B - r.T < 16) return "no window rectangle";
        SetForegroundWindow(h);
        using (var bmp = new Bitmap(r.R - r.L, r.B - r.T))
        using (var g = Graphics.FromImage(bmp)) {
            g.CopyFromScreen(r.L, r.T, 0, 0, bmp.Size);
            bmp.Save(path, ImageFormat.Png);
        }
        return "ok";
    }
}
"@ -ErrorAction SilentlyContinue

$autoBotLog = $null
if ($Auto) {
    $botExe = Join-Path $root "target\release\bc_coop_bot.exe"
    $cfgPath = Join-Path $env:APPDATA "app.skuza.vodka\launcher-config.json"
    $vodkaExe = Join-Path $vodkaRoot "vodka.exe"
    $installed = @($results | Where-Object { $_.Step -eq "install" -and $_.Result -eq "PASS" }).Count -gt 0
    $cfg = $null
    if (Test-Path $cfgPath) { $cfg = Get-Content -Path $cfgPath -Raw | ConvertFrom-Json }
    if (-not $installed) {
        Add-Result "auto" "FAIL" "the build is not installed (see install)"
    } elseif ((Test-GameRunning).Count -gt 0) {
        Add-Result "auto" "FAIL" "the game is running: close it, or pass -CloseGame"
    } elseif (-not $cfg) {
        Add-Result "auto" "FAIL" "no VODKA launcher settings at $cfgPath (start the game once from the launcher)"
    } elseif (-not (Test-Path $vodkaExe)) {
        Add-Result "auto" "FAIL" "no $vodkaExe"
    } else {
        $set = Read-CoopSettings (Join-Path $dataDir "settings.txt")
        $port = if ($set["port"]) { $set["port"] } else { "30140" }
        $car = $BotCar
        if (-not $car) {
            foreach ($k in @("test_car", "test_police")) {
                if ($set[$k] -and $set[$k] -notmatch '^(0x)?0+$') { $car = $set[$k]; break }
            }
        }

        # The ask: the mod reads it when it loads, and deletes it.
        New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
        $askFile = Join-Path $dataDir "autotest.txt"
        $resultFile = Join-Path $dataDir "autotest-result.txt"
        Remove-Item -Path $resultFile -ErrorAction SilentlyContinue
        $ask = @("world_minutes $WorldMinutes", "join_minutes $WorldMinutes", "minutes $AutoMinutes", "run objects booms on", "run objects fires on", "run crowd on", "run objects on", "run doors on", "run sync air on")
        if ($AutoGuest) { $ask += "join 127.0.0.1:$port" }
        Set-Content -Path $askFile -Value $ask -Encoding ascii
        # The test turns switches on and may join an address, and the mod keeps
        # both (extras.txt, settings.txt): the files are put back (or removed,
        # if there were none) once the game is closed.
        $kept = @{}
        foreach ($f in @("extras.txt", "settings.txt")) {
            $p = Join-Path $dataDir $f
            $kept[$p] = if (Test-Path $p) { [IO.File]::ReadAllBytes($p) } else { $null }
        }

        # The bot: keeps trying to join until the game hosts, or hosts and
        # waits for the game.
        $botLogs = Join-Path $root "bot-logs"
        New-Item -ItemType Directory -Force -Path $botLogs | Out-Null
        $noInput = Join-Path $botLogs "auto-no-input.txt"
        Set-Content -Path $noInput -Value "" -Encoding ascii
        $verb = if ($AutoGuest) { @("host", $port) } else { @("join", "127.0.0.1:$port") }
        $botArgs = $verb + @("--auto", "$AutoMinutes", "--log", "`"$botLogs`"")
        if ($set["code"]) { $botArgs += @("--code", "`"$($set["code"])`"") }
        if ($car) { $botArgs += @("--car", $car) }
        if ($AutoGuest) {
            $door = $BotDoor
            if (-not $door) {
                foreach ($l in (Get-ChildItem -Path $botLogs -Filter "bc_coop_bot-*.log" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending)) {
                    $hit = Select-String -Path $l.FullName -Pattern 'a door: model ([0-9a-f]{16}) at \((-?[\d.]+), (-?[\d.]+), (-?[\d.]+)\)' | Select-Object -First 1
                    if ($hit) { $door = ($hit.Matches[0].Groups[1..4] | ForEach-Object { $_.Value }) -join ","; break }
                }
            }
            if ($door) { $botArgs += @("--door", $door); Write-Host "  the bot opens the door $door" }
        }
        $started = Get-Date
        $botProc = Start-Process -FilePath $botExe -ArgumentList $botArgs -WorkingDirectory $root -NoNewWindow -PassThru `
            -RedirectStandardInput $noInput -RedirectStandardOutput (Join-Path $botLogs "auto-bot-console.txt") -RedirectStandardError (Join-Path $botLogs "auto-bot-errors.txt")

        # The game, as the launcher starts it (its settings file has the paths).
        $envs = @{}
        foreach ($p in @(@("LARP_GAME_DIR", $cfg.paths.gameDir), @("LARP_DATA_DIR", $cfg.paths.dataDir), @("LARP_CACHE_DIR", $cfg.paths.cacheDir), @("LARP_MODS_DIR", $cfg.paths.modsDir), @("LARP_RESOLUTION", $cfg.launch.resolution))) {
            if ($p[1]) { $envs[$p[0]] = [string]$p[1] }
        }
        if ($cfg.launch.disableNativeMods) { $envs["LARP_NO_MODS"] = "1" }
        foreach ($p in @(@("LARP_DLSS_PATH", "dlss"), @("LARP_STREAMLINE_DIR", "streamline"), @("LARP_FSR_PATH", "fsr"))) {
            $d = Join-Path $vodkaRoot $p[1]
            if (Test-Path $d) { $envs[$p[0]] = $d }
        }
        $mfg = Join-Path $vodkaRoot "mfg\MFGUnlocker.dll"
        if ($cfg.launch.useMfgUnlocker -and (Test-Path $mfg)) { $envs["LARP_MFG_UNLOCKER"] = $mfg }
        $before = @{}
        foreach ($k in $envs.Keys) {
            $before[$k] = [Environment]::GetEnvironmentVariable($k)
            [Environment]::SetEnvironmentVariable($k, $envs[$k])
        }
        $console = if ($cfg.launch.console) { $cfg.launch.console } else { "series-x" }
        $gameExe = Join-Path $cfg.paths.gameDir "game_scarlett_master.exe"
        Write-Host ""
        Write-Host "> $vodkaExe run `"$gameExe`" --execute --console $console" -ForegroundColor Cyan
        $game = Start-Process -FilePath $vodkaExe -ArgumentList @("run", "`"$gameExe`"", "--execute", "--console", $console) -WorkingDirectory $vodkaRoot -PassThru `
            -RedirectStandardOutput (Join-Path $botLogs "auto-game-console.txt") -RedirectStandardError (Join-Path $botLogs "auto-game-errors.txt")
        foreach ($k in $before.Keys) { [Environment]::SetEnvironmentVariable($k, $before[$k]) }

        # Wait for the mod's verdict, a crash, or the time to run out.
        $deadline = $started.AddMinutes($AutoMinutes + 5)
        $outcome = "timeout"
        Write-Host "waiting for the unattended test (up to $($AutoMinutes + 5) min): the game loads, $(if ($AutoGuest) { "joins the bot, which" } else { "hosts, the bot joins and" }) runs its tour" -ForegroundColor Cyan
        $lastSay = Get-Date
        # The game stops on a screen (ACCOUNT PICKER / PLAYER) until Enter
        # is pressed: Enter goes to its window every few seconds, until the
        # mod's log says this player stands in the world.
        $inWorld = $false
        $modLogs = Join-Path $dataDir "logs"
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 5
            if (Test-Path $resultFile) { $outcome = "result"; break }
            if (-not $inWorld) {
                $modLog = Get-ChildItem -Path $modLogs -Filter "bc_coop-*.log" -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
                if ($modLog -and (Select-String -Path $modLog.FullName -SimpleMatch -Quiet -Pattern "this player stands in the world")) {
                    $inWorld = $true
                    Write-Host "  the player stands in the world: no more Enter presses"
                } elseif (-not $NoEnter) {
                    $game.Refresh()
                    if ($game.MainWindowHandle -ne [IntPtr]::Zero) { [CoopKeys]::Enter($game.MainWindowHandle) }
                }
            }
            if ($game.HasExited) { $outcome = "game"; break }
            if (((Get-Date) - $lastSay).TotalSeconds -ge 60) {
                $lastSay = Get-Date
                $bs = if ($botProc.HasExited) { "exited ($($botProc.ExitCode))" } else { "running" }
                $ws = if ($inWorld) { "in the world" } else { "loading or on a menu" }
                Write-Host ("  {0:N0} min: game {1}, bot {2}" -f ((Get-Date) - $started).TotalMinutes, $ws, $bs)
            }
        }
        if ($outcome -eq "result") {
            # The bot leaves a few seconds after its tour.
            for ($i = 0; $i -lt 30 -and -not $botProc.HasExited; $i++) { Start-Sleep -Seconds 1 }
        }
        if (-not $game.HasExited) { Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue }
        if (-not $botProc.HasExited) { Stop-Process -Id $botProc.Id -Force -ErrorAction SilentlyContinue }
        Remove-Item -Path $askFile -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 3
        foreach ($p in $kept.Keys) {
            if ($null -ne $kept[$p]) { [IO.File]::WriteAllBytes($p, $kept[$p]) } else { Remove-Item -Path $p -ErrorAction SilentlyContinue }
        }

        $autoBotLog = Get-ChildItem -Path $botLogs -Filter "bc_coop_bot-*.log" -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        $botCode = if ($botProc.HasExited) { $botProc.ExitCode } else { "killed" }
        switch ($outcome) {
            "result" {
                $lines = Get-Content -Path $resultFile
                Write-Host ""
                Write-Host "unattended test, check by check:" -ForegroundColor Cyan
                foreach ($l in $lines) {
                    if ($l -match '^check (PASS|WARN|SKIP|FAIL) (.*)$') {
                        $c = @{ PASS = "Green"; WARN = "Yellow"; SKIP = "DarkGray"; FAIL = "Red" }[$Matches[1]]
                        Write-Host ("  [{0}] {1}" -f $Matches[1], $Matches[2]) -ForegroundColor $c
                    }
                }
                $n = @{}
                foreach ($w in @("PASS", "WARN", "SKIP", "FAIL")) { $n[$w] = @($lines | Where-Object { $_ -match "^check $w " }).Count }
                $note = "{0} passed, {1} warned, {2} skipped, {3} failed; bot exit {4}" -f $n["PASS"], $n["WARN"], $n["SKIP"], $n["FAIL"], $botCode
                $verdict = if (@($lines | Where-Object { $_ -eq "result PASS" }).Count -gt 0) { "PASS" } else { "FAIL" }
                Add-Result "auto" $verdict $note
                # What the bot, as the guest, heard of this game's world.
                if ($autoBotLog -and -not $AutoGuest) {
                    $heard = @(Select-String -Path $autoBotLog.FullName -CaseSensitive -Pattern 'HEARD (PASS|WARN|FAIL) (.*)$' | ForEach-Object { $_.Matches[0] })
                    foreach ($h in $heard) {
                        $c = @{ PASS = "Green"; WARN = "Yellow"; FAIL = "Red" }[$h.Groups[1].Value]
                        Write-Host ("  [{0}] {1}" -f $h.Groups[1].Value, $h.Groups[2].Value) -ForegroundColor $c
                    }
                    $bad = @($heard | Where-Object { $_.Groups[1].Value -eq "FAIL" }).Count
                    Add-Result "sent" $(if ($heard.Count -gt 0 -and $bad -eq 0) { "PASS" } else { "FAIL" }) "the host's world as the bot heard it: $($heard.Count) parts, $bad failed"
                }
                $logLine = $lines | Where-Object { $_ -match '^log (.+)$' } | Select-Object -First 1
                if ($logLine -and $logLine -match '^log (.+)$' -and (Test-Path $Matches[1])) { $Log = $Matches[1] } else { $LatestLog = $true }
            }
            "game" {
                # The layer prints the title's crashes on stderr.
                $crash = Select-String -Path (Join-Path $botLogs "auto-game-errors.txt") -Pattern "unhandled exception" -ErrorAction SilentlyContinue | Select-Object -Last 1
                $last = if ($modLog) { (Get-Content -Path $modLog.FullName -Tail 1) -replace '^\S+ \+[\d.]+ ', '' } else { "no mod log" }
                $why = if ($crash) { "the game CRASHED ($($crash.Line.Trim()))" } else { "the game closed before the test ended" }
                Add-Result "auto" "FAIL" "$why; the mod's last line: $last; bot exit $botCode (see bot-logs\auto-game-errors.txt)"
                $LatestLog = $true
            }
            default {
                Add-Result "auto" "FAIL" "no verdict in $($AutoMinutes + 5) min (did the mod load? see bot-logs\auto-game-console.txt); bot exit $botCode"
                $LatestLog = $true
            }
        }
    }
}

# ---------------------------------------------------------------- phoneprobe

if ($PhoneProbe) {
    $cfgPath = Join-Path $env:APPDATA "app.skuza.vodka\launcher-config.json"
    $vodkaExe = Join-Path $vodkaRoot "vodka.exe"
    $installed = @($results | Where-Object { $_.Step -eq "install" -and $_.Result -eq "PASS" }).Count -gt 0
    $cfg = $null
    if (Test-Path $cfgPath) { $cfg = Get-Content -Path $cfgPath -Raw | ConvertFrom-Json }
    if (-not $installed) {
        Add-Result "phoneprobe" "FAIL" "the build is not installed (see install)"
    } elseif ((Test-GameRunning).Count -gt 0) {
        Add-Result "phoneprobe" "FAIL" "the game is running: close it, or pass -CloseGame"
    } elseif (-not $cfg) {
        Add-Result "phoneprobe" "FAIL" "no VODKA launcher settings at $cfgPath (start the game once from the launcher)"
    } else {
        New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
        $askFile = Join-Path $dataDir "phoneprobe.txt"
        $resultFile = Join-Path $dataDir "phoneprobe-result.txt"
        Remove-Item -Path $resultFile -ErrorAction SilentlyContinue
        Set-Content -Path $askFile -Value "probe" -Encoding ascii
        $botLogs = Join-Path $root "bot-logs"
        New-Item -ItemType Directory -Force -Path $botLogs | Out-Null

        # The game, as the launcher starts it (as -Auto does).
        $envs = @{}
        foreach ($p in @(@("LARP_GAME_DIR", $cfg.paths.gameDir), @("LARP_DATA_DIR", $cfg.paths.dataDir), @("LARP_CACHE_DIR", $cfg.paths.cacheDir), @("LARP_MODS_DIR", $cfg.paths.modsDir), @("LARP_RESOLUTION", $cfg.launch.resolution))) {
            if ($p[1]) { $envs[$p[0]] = [string]$p[1] }
        }
        if ($cfg.launch.disableNativeMods) { $envs["LARP_NO_MODS"] = "1" }
        foreach ($p in @(@("LARP_DLSS_PATH", "dlss"), @("LARP_STREAMLINE_DIR", "streamline"), @("LARP_FSR_PATH", "fsr"))) {
            $d = Join-Path $vodkaRoot $p[1]
            if (Test-Path $d) { $envs[$p[0]] = $d }
        }
        $mfg = Join-Path $vodkaRoot "mfg\MFGUnlocker.dll"
        if ($cfg.launch.useMfgUnlocker -and (Test-Path $mfg)) { $envs["LARP_MFG_UNLOCKER"] = $mfg }
        $before = @{}
        foreach ($k in $envs.Keys) {
            $before[$k] = [Environment]::GetEnvironmentVariable($k)
            [Environment]::SetEnvironmentVariable($k, $envs[$k])
        }
        $console = if ($cfg.launch.console) { $cfg.launch.console } else { "series-x" }
        $gameExe = Join-Path $cfg.paths.gameDir "game_scarlett_master.exe"
        $started = Get-Date
        Write-Host ""
        Write-Host "> $vodkaExe run `"$gameExe`" --execute --console $console" -ForegroundColor Cyan
        $game = Start-Process -FilePath $vodkaExe -ArgumentList @("run", "`"$gameExe`"", "--execute", "--console", $console) -WorkingDirectory $vodkaRoot -PassThru `
            -RedirectStandardOutput (Join-Path $botLogs "probe-game-console.txt") -RedirectStandardError (Join-Path $botLogs "probe-game-errors.txt")
        foreach ($k in $before.Keys) { [Environment]::SetEnvironmentVariable($k, $before[$k]) }

        $deadline = $started.AddMinutes(15)
        $outcome = "timeout"
        $inWorld = $false
        $modLogs = Join-Path $dataDir "logs"
        $modLog = $null
        Write-Host "waiting for the phone probe (up to 15 min): the game loads, the mod takes the phone out and opens Settings" -ForegroundColor Cyan
        $shotsTaken = @{}
        Get-ChildItem -Path $botLogs -Filter "probe-shot-*.png" -ErrorAction SilentlyContinue | Remove-Item -ErrorAction SilentlyContinue
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds $(if ($inWorld) { 1 } else { 5 })
            if (Test-Path $resultFile) { $outcome = "result"; break }
            if ($game.HasExited) { $outcome = "game"; break }
            # The mod asks for a picture with a "phoneprobe shot <name>" line.
            if ($inWorld -and $modLog) {
                foreach ($m in @(Select-String -Path $modLog.FullName -Pattern "phoneprobe +shot (\S+)")) {
                    $name = $m.Matches[0].Groups[1].Value
                    if ($shotsTaken.ContainsKey($name)) { continue }
                    $shotsTaken[$name] = $true
                    $game.Refresh()
                    $png = Join-Path $botLogs "probe-shot-$name.png"
                    $r = try { [CoopShot]::Save($game.MainWindowHandle, $png) } catch { $_.Exception.Message }
                    Write-Host "  picture '$name': $r ($png)"
                }
            }
            if (-not $inWorld) {
                $modLog = Get-ChildItem -Path $modLogs -Filter "bc_coop-*.log" -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
                if ($modLog -and (Select-String -Path $modLog.FullName -Quiet -Pattern "phoneprobe +ok the player stood in the world")) {
                    $inWorld = $true
                    Write-Host "  the player stands in the world: the probe is running"
                } elseif ($modLog -and (Select-String -Path $modLog.FullName -Quiet -Pattern "phoneprobe +the player is in the world")) {
                    # In the world, settling: no more Enter presses.
                } elseif (-not $NoEnter) {
                    $game.Refresh()
                    if ($game.MainWindowHandle -ne [IntPtr]::Zero) { [CoopKeys]::Enter($game.MainWindowHandle) }
                }
            }
        }
        if (-not $game.HasExited) { Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue }
        Remove-Item -Path $askFile -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 3

        $logPath = $null
        if ($outcome -eq "result") {
            $lines = Get-Content -Path $resultFile
            Write-Host ""
            Write-Host "phone probe, step by step:" -ForegroundColor Cyan
            foreach ($l in $lines) { if ($l -match '^note (.*)$') { Write-Host "  $($Matches[1])" } }
            $failed = @($lines | Where-Object { $_ -match '^note FAIL' }).Count -gt 0
            $logLine = $lines | Where-Object { $_ -match '^log (.+)$' } | Select-Object -First 1
            if ($logLine -and $logLine -match '^log (.+)$') { $logPath = $Matches[1] }
            Add-Result "phoneprobe" $(if ($failed) { "FAIL" } else { "PASS" }) ("{0} steps noted" -f @($lines | Where-Object { $_ -match '^note ' }).Count)
        } elseif ($outcome -eq "game") {
            $crash = Select-String -Path (Join-Path $botLogs "probe-game-errors.txt") -Pattern "unhandled exception" -ErrorAction SilentlyContinue | Select-Object -Last 1
            $why = if ($crash) { "the game CRASHED ($($crash.Line.Trim()))" } else { "the game closed before the probe ended" }
            Add-Result "phoneprobe" "FAIL" $why
        } else {
            Add-Result "phoneprobe" "FAIL" "no result in 15 min (see bot-logs\probe-game-console.txt)"
        }
        if (-not $logPath -and $modLog) { $logPath = $modLog.FullName }
        if (-not $logPath) {
            $newest = Get-ChildItem -Path $modLogs -Filter "bc_coop-*.log" -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
            if ($newest) { $logPath = $newest.FullName }
        }
        if ($logPath -and (Test-Path $logPath)) {
            $hits = Select-String -Path $logPath -Pattern $ProbeLines
            Write-Host ""
            Write-Host ("{0}: {1} lines match '{2}'" -f $logPath, @($hits).Count, $ProbeLines) -ForegroundColor Cyan
            $hits | Select-Object -First 60 | ForEach-Object { Write-Host ("  " + ($_.Line -replace '^\S+ ', '')) }
        }
    }
}

# ---------------------------------------------------------------- log

if ($LatestLog -and -not $Log) {
    $logs = Join-Path $dataDir "logs"
    $newest = Get-ChildItem -Path $logs -Filter "bc_coop-*.log" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($newest) {
        $Log = $newest.FullName
    } else {
        Add-Result "log" "FAIL" "no bc_coop-*.log in $logs"
    }
}
if ($Log) {
    if (-not (Test-Path $Log)) {
        Add-Result "log" "FAIL" "no log at $Log"
    } else {
        $r = Invoke-Step "python" @("tools\check_log.py", $Log)
        $verdict = ($r.Lines | Where-Object { $_ -match "^RESULT: " } | Select-Object -Last 1)
        if ($r.Code -eq 0) { Add-Result "log" "PASS" "$verdict ($Log)" } else { Add-Result "log" "FAIL" "$verdict ($Log)" }

        # The newest crash, if it came after the log began.
        $first = Get-Content -Path $Log -TotalCount 1
        $logStart = $null
        if ($first -match "^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)") {
            $logStart = [datetime]::ParseExact($Matches[1], "yyyy-MM-ddTHH:mm:ss", [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]::AssumeUniversal -bor [Globalization.DateTimeStyles]::AdjustToUniversal)
        }
        if (Test-Path $CrashLog) {
            # Each entry starts with its "unix time" line; nothing else parts them.
            $entries = ((Get-Content -Path $CrashLog -Raw) -split "(?m)(?=^unix time \d+)") | Where-Object { $_ -match "unix time (\d+)" }
            $last = $entries | Select-Object -Last 1
            if ($last -and $last -match "unix time (\d+)") {
                $crashAt = ([datetime]"1970-01-01T00:00:00Z").ToUniversalTime().AddSeconds([double]$Matches[1])
                if ($logStart -and $crashAt -ge $logStart) {
                    Write-Host ""
                    Write-Host ("The game crashed at {0:u} (after this log began):" -f $crashAt) -ForegroundColor Red
                    Write-Host $last.Trim()
                    Add-Result "crash" "FAIL" ("crash at {0:u} in {1}" -f $crashAt, $CrashLog)
                } else {
                    Add-Result "crash" "PASS" ("no crash since the log began (last one {0:u})" -f $crashAt)
                }
            } else {
                Add-Result "crash" "PASS" "the crash log has no entries"
            }
        } else {
            Add-Result "crash" "PASS" "no crash log at $CrashLog"
        }
    }
}

# ---------------------------------------------------------------- merge

if ($Auto -and $Log -and $autoBotLog -and (Test-Path $Log)) {
    $merged = Join-Path $root "bot-logs\auto-merged.log"
    $r = Invoke-Step "python" @("tools\merge_logs.py", $Log, $autoBotLog.FullName, "--out", $merged)
    if ($r.Code -eq 0) { Add-Result "merge" "PASS" $merged } else { Add-Result "merge" "WARN" "merge_logs.py failed" }
}

# ---------------------------------------------------------------- bot

if ($Bot) {
    $exe = Join-Path $root "target\release\bc_coop_bot.exe"
    if (-not (Test-Path $exe)) {
        Add-Result "bot" "FAIL" "no $exe (the release build failed?)"
    } else {
        $botLogs = Join-Path $root "bot-logs"
        Start-Process -FilePath $exe -ArgumentList @("host", "--crowd", "$Crowd", "--log", "`"$botLogs`"") -WorkingDirectory $root
        Add-Result "bot" "STARTED" "bc_coop_bot host --crowd $Crowd in a new window (log in bot-logs)"
        Write-Host ""
        Write-Host "In the game:" -ForegroundColor Cyan
        Write-Host "  1. Load your save and stand somewhere with people and traffic about."
        Write-Host "  2. Open the phone and the Co-op app on it (with VISE; F1 without it), choose Join an address... and type 127.0.0.1."
        Write-Host "     Backspace at the top of the app goes back to the phone's home screen; putting the phone away closes the app."
        Write-Host "  3. Get in a car once and out again: the bot uses its model for the crowd's cars."
        Write-Host "  4. Watch the street: $Crowd copies (cars with drivers and people walking) 30-80 m round you, and none of your own."
        Write-Host "  5. Shoot one of the walking copies: the bot's window prints IMPACT, and it falls dead."
        Write-Host "  6. In the bot window type tour for every feature in turn (crowd steps included), or crowd kill / crowd cops."
        Write-Host "  7. Drive fast for a minute: the crowd should keep up (it moves to you past 150 m) and your street stay hidden."
        Write-Host "  8. Press Home when something looks wrong. Then leave the session from the menu, and close the game."
        Write-Host "  9. Run: tools\test.ps1 -LatestLog   (and send the log and the bot's log from bot-logs)"
    }
}

$failedCount = Write-Table
if ($failedCount -gt 0) { exit 1 }
exit 0
