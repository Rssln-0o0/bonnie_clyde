# WingVIn W2 development adapter

> **Developer archive.** For regular play use the [current installation guide](../../docs/install.md). Keep probes and old test plugins disabled when running a candidate.

Private v0.4.0 development build for WingVIn 0.1.21 on Windows x64. The W0 probe established loader feasibility. W2 connects the shared co-op core and can change the running game. Use backup saves and trusted peers. Keep the probe and all other copies of B&C disabled. A native DLL runs with the game's permissions.

## Installation for a planned live test

1. Close the game. Disable the W0 probe. Place only the bonnie-clyde folder in the launcher's configured Mods directory. Keep its folder name to retain the data location.
2. Enable **Bonnie & Clyde** in the launcher. Do not install ViceHook for this DLL. Avoid enabling another ASI or native copy alongside it. Only builds carrying the same process guard can detect one another.
3. Enter free roam and wait for the player to appear. Open the menu with **F6** or right shoulder plus D-pad left. **Home** marks the log. Unlike the W0 probe, W2 has no loading-screen marker.
4. Inspect **Diagnostics → WingVIn runtime**. Expect **Resolved** and a 37/37 count in .pengvin/logs/bonnie-clyde.log. W2 verifies the full catalog name or a registered short alias against the shared ID and requires a callable handler. **Name missing** means the handler exists without a recognized name. **ID mismatch** means the registered name returned another ID. **No handler** means the runtime cannot call the expected ID. Each blocks hosting and joining. Exit without attempting to force unavailable features.
5. Test the menu, close it, switch windows and verify game input returns. Check size at 75%, 100% and 125%. Compare idle frame times with the mod disabled. With no peer, verify hosting and leaving, then exit normally.
6. The shared settings and logs belong under the host's .pengvin/data/bonnie-clyde directory. The launcher owns enablement separately. Keep full logs private. Review diagnostic exports before sharing. Disable the plugin in the launcher to roll back.

## W2 live checks

On 0.1.21 W1 passed a solo hosting cycle. W2 adds entity type checks before seating and cleanup. Look for 37/37 required natives and an optional channel mask of 0x0000. A nonzero mask limits specific features. See Diagnostics > WingVIn runtime and the plugin log. Preferences remain intact.

1. Keep the existing package folder name and back up its settings before updating. Verify F6 and the version footer. Change theme and scale, restart and verify persistence. Confirm the launcher kept the same enablement and data directory.
2. In free roam host, leave and host again. Try keyboard, controller and Alt+Tab while editing a field. Confirm the menu survives focus loss and control returns after closing. Check a short recording with game and display capture separately. Recording depends on the capture path.
3. Test WingVIn with WingVIn, then WingVIn with ASI in both host directions. Use the same paired build. Check both compatibility reports, roles, visible characters, distance, health and ping. Verify outfit sync stays unavailable with WingVIn.
4. Switch drivers, try a passenger seat and a parked personal car. Check doors, engine, exit, long-distance reunion, resync and cleanup without deleting occupied cars.
5. Compare suppressed shots, wanted state, NPC reactions, a raid, pickups, nearby doors and weather on both screens. Verify story detection pauses sync and return to free roam restores it. Disconnect, reconnect and check for stale replicas.
6. Keep full logs private. Record which loader hosted, enabled channels and observed results. No automatic save transfer. Do not use valuable saves for testing.

## Feature inventory

| Area | W2 behavior | Evidence still required |
| --- | --- | --- |
| Entry and exit | Native ABI 1 callbacks with the pinned SDK. Requires the full v1.10 layout. No ASI registration. Scope-limited host access, instance guard, input release and transport closure. | W2 launcher lifecycle, normal exit during a session and shutdown during a load. |
| Configuration and diagnostics | Per-package settings, rolling logs, menu version, readiness inventory and aggregate reports. | Retention through a launcher update and real report review. |
| Commands | Optional mod.bonnie-clyde.coop command with a single command string. Queues up to eight commands for the script tick. Menu remains independent. | Actual console syntax, replies and notification visibility. |
| Rendering | Shared menu rows, HUD, labels, health bars and tag scale are copied into owned frames. The compositor never calls game natives. The SDK supplies toasts. | Typography, clipping, DPI, recording, foreground changes and gamepad focus. Sunset, Lagoon, High contrast and Basic styling use the same WingVIn compositor. Basic mode cannot change which layers a recorder captures. |
| Input | Keyboard edges, US-layout text including address punctuation, paste, controller buttons, focus and per-frame title input blocking. | Game input suppression, focus denial and controller reconnect under the real loader. |
| Networking | Existing protocol 11, threaded session driver, optional WingVIn ABI metadata. No hosted service. | Direct peer UDP, Radmin, reconnect and mixed-loader sessions. W0 established local loopback only. |
| Player and vehicles | Checks registered native names and hashes before start. Validates the live player, current model and occupied seat before joining. Guards queued creation, placement and deletion. | Real entity creation, streaming under load, cleanup and ownership across both host directions. No disposable entities are created during preflight. |
| Shared gameplay | Existing free roam, weapons, rewind, team, street, police, raid, pickup, object, door, weather, signal and recovery logic use the shared core. | Gameplay parity and authority have not been demonstrated on WingVIn. |
| Limited features | No ViceHook outfit keys, vehicle upgrades or custom plate bridge. No strict script-start interception. Story detection pauses synchronization when enabled. Save transfer is unavailable. | Separate, verified SDK mappings before enabling these capabilities. |

## Build and checks

Use Windows x64 MSVC Rust 1.98 or newer, Python 3, PowerShell and Git. Restore the main Cargo dependencies before the offline build. From the repository root, use a clean checkout of [the pinned upstream release](https://git.gtahub.st/wingvindev/WingVIn/commit/602a0a24fba9b6c0b42326d4a5790169b5b941bc).

~~~powershell
git clone --filter=blob:none --no-checkout https://git.gtahub.st/wingvindev/WingVIn.git ./target/wingvin-sdk
git -C ./target/wingvin-sdk sparse-checkout set crates/pengvin-mod
git -C ./target/wingvin-sdk checkout --detach 602a0a24fba9b6c0b42326d4a5790169b5b941bc
./tools/wingvin-w1/build.ps1 -Upstream ./target/wingvin-sdk -Out ./target/w1-check
~~~

Use a new output directory each time. The isolated manifest compiles the same Rust source with the WingVIn adapter selected. The build runs tests, checks the local DLL's exports and stages a disabled development folder. No install, launch or public release is performed.

The real ABI entry is tested with invalid headers. The gameplay tests use deterministic native responses and synthetic input. These establish core behavior without proving the game supplies compatible argument layouts or correct live results. The 300-frame idle check counts native invocations in the shared tick. It does not measure CPU, FPS, input polling or compositor cost. The original W0 lifecycle evidence remains separate. Keep the W2 two-player matrix and extended shutdown checks open.

B&C remains GPL-3.0-or-later. The PengVIn mod SDK is MIT licensed. Keep its notice, the project license, attribution and corresponding source with any distribution.

## Private paired builds

With PowerShell 7 (pwsh) and MSVC dumpbin installed, run `python tools/wingvin-w1/pair.py SDK_CHECKOUT NEW_OUTPUT_DIRECTORY` from the source root. Use an output folder outside the repository. Both debug builds share a timestamp and source fingerprint. Only the two verified ZIPs and checksum file in dist are test deliverables. For a release, start from a clean reviewed commit and complete the two-player matrix first.
