# Bonnie & Clyde v0.4.5 RC1

**Prerelease for two-player free roam on Windows x64.** This update focuses on riding together, recovering from delayed movement, and keeping nearby activities consistent. Both players should install the same RC1 archive and check the menu footer for **v0.4.5-rc.1 | Protocol 11**. RC2 of v0.4.0 also uses protocol 11, but handles some door updates differently. Upgrade together.

> [!WARNING]
> Back up your saves, working plugin and settings. Use a disposable save and a trusted partner. The game can autosave changes. Stop if you see unintended driver takeover, repeated forced movement, instability or unexpected save changes. Removing the mod cannot undo changes already saved.

## Choose one download

| Setup | File and installation | Default menu |
|---|---|---|
| VODKA with ViceHook | **Bonnie-Clyde-v0.4.5-RC1-ViceHook.zip** · Place `bc_coop.asi` beside ViceHook.dll in the active mods folder. | F1 |
| WingVIn | **Bonnie-Clyde-v0.4.5-RC1-Universal.zip** · Copy the whole `bonnie-clyde` folder into Mods and enable the mod in the launcher. | F6 |
| Standalone VODKA | **Universal** · Copy only `bonnie-clyde/bc_coop.dll` into the mods folder beside the game launcher. Use windowed or borderless mode. | F1 |
| Larp | **Universal** · Copy only `bc_coop.dll` into the runner's mods directory, usually `bin/mods`. | F7 |

Close the game completely. Move previous co-op plugins outside all loader search folders. Install one copy per PC. Preserve your settings when upgrading the same loader. Saved menu keys take precedence. For mixed loaders use Universal on both PCs. The source archives are for developers. SHA256SUMS.txt covers the three project ZIPs.

Load free roam, open **Connect**, set a matching private session code and have one player host. Share the host address privately. The other player selects **Join a friend**. If direct joining fails, try the host's virtual address on a shared VPN. [Installation, migration and rollback](https://github.com/Rssln-0o0/bonnie_clyde/blob/rc-0.4.5-1/docs/install.md) · [Connection help](https://github.com/Rssln-0o0/bonnie_clyde/blob/rc-0.4.5-1/docs/guide.md)

## Changes since v0.4.0 RC2

### Passenger entry and vehicles

- **Ride as passenger** checks the original driver, vehicle and requested seat. Confirmation requires distinct updates. A timeout cancels entry without forcing placement. **Request driver swap** remains a separate action that requires approval.
- The ride hint shows your actual key, follows interface scale and theme, and gives brief confirmation or a cancellation reason. Boarding suppresses repeat requests. Normal exit controls remain available.
- Vehicle corrections pause during instability and wait for three distinct safe observations before resuming. Ownership checks, delayed provisional copies and protection for occupied vehicles aim to reduce duplicates, forced reseating and replacement during handoffs.
- Eligible parts can be checked again after a passenger exits. Matching models, supported upgrades, plates and paint are separate concerns. Paint and layered finishes can still differ.
- Driving prediction backs off when motion disagrees with incoming samples. Stale driver updates trigger a hold and passenger feedback. Focus mode and map interruptions can still pause local simulation or cause visible corrections.

### Movement and nearby activities

- On-foot replicas adapt gait and catch-up to distance, freshness and forward progress. Sprinting gets a bounded recovery window. Stops, turns, obstructions and stale samples limit prediction.
- Nearby guests can propose an observed unlock for a known locked door. The host checks identity, proximity and current lock state, then reads the result back. Explicit unlocks, relocking and cleanup receive separate handling. Ambiguous and mission-controlled targets are excluded.
- Door discovery and polling are spread across frames. Repeated scans and routine logging are reduced, with counters for scan cost and retries.
- Nearby and recently hit NPCs receive priority within the existing budgets. Health changes and repeated fatal events are handled separately. Broken and looted object states now have independent retry and verification budgets.

### Performance and troubleshooting

- Previous crash-history inspection reads bounded chunks and stops at the newest matching record. Session teardown cancels pending work. Timing reports separate initialization, idle callbacks, setup, polling, replica work and teardown from gaps between callbacks.
- **Paired diagnostics** is optional and off by default. Enable it on both PCs under **Diagnostics → Recovery and feedback**. Have one person press the configured mark key at each checkpoint. Save local diagnostics on both sides before leaving. The capture adds totals and the last 64 relative events for seating, authority, recovery, corrections, parts, doors and encounters. There is no automatic upload.
- The offline comparison tool reads both timelines, compares normalized movement rates and flags incomplete alignment. Matching markers cannot prove that two reports belong to the same run.

## Known limits and testing

This is a release candidate. Offline tests and loopback checks cannot establish live gameplay stability. Two-player validation is open. A crash reported during a pursuit in the previous candidate remains unresolved. This release makes no claim to fix it.

Story missions remain unsupported. Physical passage through scripted doors, cashier behavior, alarms, rewards and delayed banking can diverge. Lock-state readback alone cannot verify passage. Appearance depends on compatible providers. Network distance, packet loss and paused game frames still affect play. ViceHook processes networking on game ticks. The Universal runtime can receive between frames on supported loaders.

**Please try the [combined playtest route](https://github.com/Rssln-0o0/bonnie_clyde/blob/rc-0.4.5-1/docs/p5-v045.md)** and reverse hosting roles. Report the loader and build, host or guest role, steps, expected result and what each player saw through the [issue form](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose). Keep reports private. Never post raw logs, settings, screenshots with identifying details, usernames, addresses, session codes, saves or dumps.

Based on [Wanted Together by TalonEye and contributors](https://github.com/TalonEye/gta6coop). See the included attribution, upstream credits and licenses. Independent community project.
