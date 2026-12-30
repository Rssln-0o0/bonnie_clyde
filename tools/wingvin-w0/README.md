# Bonnie & Clyde W0 native loader probe

> **Developer archive.** For regular play use the [current installation guide](../../docs/install.md). Keep probes and old test plugins disabled when running a candidate.

Private feasibility test for WingVIn 0.1.19. This DLL cannot host or join a game. It has no ViceHook dependency, co-op protocol, background worker, save writes or gameplay setters. It writes one diagnostic file per accepted load in its own host-provided data directory.

## Evidence and limits

The Windows release metadata and executable file version both report 0.1.19. The executable SHA-256 matched the installed update manifest. The [pinned upstream commit](https://git.gtahub.st/wingvindev/WingVIn/commit/12f49f4577ebb15386f9021e3c7775c4697507d4) identifies that release. The available game logs were from 0.1.16. The precise source revision of the installed binary still needs a fresh launcher log.

The [Rust SDK](https://git.gtahub.st/wingvindev/WingVIn/src/commit/12f49f4577ebb15386f9021e3c7775c4697507d4/crates/pengvin-mod) uses ABI v1 minor 10. The probe requires at least 1,768 bytes for HostApi, the complete pinned callbacks and overlay layouts, and every function pointer it uses. It declines older, shorter tables even where the SDK supports some older layouts. The MIT notice for pengvin-mod travels with the probe. B&C remains GPL-3.0-or-later. Keep the corresponding source and notices available for distribution. The launcher and game are excluded.

## Reproduce from this folder

Use Windows x64 MSVC Rust 1.98 or newer, Git, PowerShell and Python 3. The standalone build leaves the game and main Cargo workspace alone. Supply a new output directory for each run.

~~~powershell
git clone --filter=blob:none --no-checkout https://git.gtahub.st/wingvindev/WingVIn.git W0-sdk
git -C W0-sdk sparse-checkout set crates/pengvin-mod
git -C W0-sdk checkout --detach 12f49f4577ebb15386f9021e3c7775c4697507d4
./build.ps1 -Upstream ./W0-sdk -Out ./target/w0
python check_cycles.py ./target/w0/mock-logs --mock
~~~

The Windows harness loads the actual DLL ten times in one process, invokes callbacks on separate threads, and unloads it. It exercises invalid headers and absent slots, ready gating, F6 repeat filtering, drawing, stale callbacks before unload, file creation, direct local UDP and rebinding both ports. The native response and overlay are simulated. The harness does not reproduce the game's network restrictions, rendering, simultaneous callback scheduling, or shutdown guarantees.

## Live verification when approved

1. Close the game. Put only the bonnie-clyde-w0 folder under the configured Mods directory. Keep the launcher state and other packages intact. Never place the mock logs in the game data directory.
2. Confirm the launcher lists the correct name and icon and starts disabled on first discovery. Verify a disabled launch creates no probe log. Enable the probe in the launcher for the next run.
3. Start a fresh process. Record the version and commit from the new launcher log. Enter free roam. Look for the B&C W0 marker in the upper left and wait for Player + UDP OK. Press F6 once to hide it, then again to restore it. Input passes through. A key edge can be skipped if a callback is busy.
4. Exit normally. Check for a clean exit and a complete probe log under .pengvin/data/bonnie-clyde-w0 within Mods. Record the callback sequence, process and thread IDs and any launcher errors. Repeat for ten separate game processes. Check each run, including failed entries that never produced a log.
5. Run the following on the data directory. The script checks the newest ten logs. Missing logs, an incomplete shutdown, wrong-thread reports, missing milestones and reused process IDs need investigation.

~~~powershell
python check_cycles.py 'C:/Games/GTAVI/WingVIn/built-in/mods/.pengvin/data/bonnie-clyde-w0'
~~~

If native-unverified appears, verify the name and hash against the running title. If UDP fails, check the runtime restrictions before choosing a transport. Successful loopback alone cannot establish internet connectivity. No W1 integration until the real launcher, native, HUD, input and shutdown checks pass. Disable the probe after testing.
