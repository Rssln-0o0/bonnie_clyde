# Bonnie & Clyde v0.4.0 RC1 for VODKA with ViceHook

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

Private community test candidate. Use offline free roam with a trusted partner and a disposable save. Back up saves and the bc_coop settings directory first. Stop if the game hangs, crashes, changes a save unexpectedly or shows graphics instability. Do not use a machine with unresolved stability issues.

## Installation

1. Close the game. Use a working VODKA installation with ViceHook already installed. This package contains no loader or game files.
2. Move any previous B&C plugin out of all active mods and plugins directories. Keep the bc_coop settings directory in place. Check for a standalone bc_coop.dll as well as old ASI copies.
3. Copy only bc_coop.asi beside ViceHook.dll. The usual destination is VODKA\mods\bc_coop.asi. Keep the .asi extension. Do not load another copy or another co-op mod.
4. Start the game normally. Open the menu with F1. A saved binding overrides the default. Home is the default mark key. The bc_coop data folder remains beside ViceHook.dll.
5. Both PCs should show v0.4.0-rc.1 and use this same package. Protocol 11 cannot connect to v0.3.0 protocol 10. Either use a reachable direct address or a shared VPN. No managed service is required.

## One coordinated test round

Use two VODKA installations running this ASI through ViceHook. Record exact loader versions in a private run sheet. Test A hosting and B hosting separately. Repeat each direction on direct UDP and Radmin where available. Keep unreachable routes marked blocked. Avoid mixing transport results.

- Before joining, compare idle frame times with the plugin disabled and with v0.3.0 on the same settings. Check menu access, saved controls, input capture, ALT+TAB and the HUD. Confirm the plugin log identifies ViceHook.
- Join and compare both characters, outfits, health, distance, ping and suppressed shots. Some cosmetic features depend on optional ViceHook functions. Cross-check both views after changing outfits, entering a personal car, swapping seats, driving quickly, braking and exiting.
- Compare damage, explosions, police response, a display case, safe, raid and loot. Verify each reward once in both ledgers. Check a story guard warning, revival, a loading transition, brief connection loss, resync and deliberate leave. Stop immediately if damage or credits repeat.
- Save reports before leaving via Diagnostics > Recovery and feedback > Save local diagnostics. After a failed connection export before trying again. Check the numbered bc_coop_diagnostics files under bc_coop\logs. Review them before sharing. Keep codes, names, addresses, saves and raw logs private.
- For stability testing repeat 20 joins and leaves with alternating hosts. Run a separate two-hour session and record frame times, private memory, threads and handles every 15 minutes and again after leaving. ViceHook polls networking on script frames. Long stalls can interrupt traffic. Verify recovery on both PCs.

Record the first failed step, expected and actual behavior, and which view was affected. Real gameplay, performance, long-session stability and mixed-loader compatibility are still awaiting evidence.

## Rollback

Close the game, remove the candidate ASI and restore the previous plugin and its backed-up settings. Never replace a save during plugin rollback.

Based on Wanted Together by TalonEye and contributors. See ATTRIBUTION.md, UPSTREAM.md and the accompanying licenses. The matching source archive is provided separately.
