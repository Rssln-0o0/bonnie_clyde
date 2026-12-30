# Bonnie & Clyde v0.4.0 | Universal candidate

One Windows x64 DLL. This is a public release candidate for offline story-mode free roam with a trusted partner. Back up saves and mod settings, close the game and keep your working build outside the mods directory. A crash can affect persistent state. Never load two copies of B&C, W0, Wanted Together or SixM together.

## Install one copy

| Environment | Copy from the ZIP | Menu |
| --- | --- | --- |
| WingVIn 0.1.21 | Entire bonnie-clyde folder into the launcher’s configured Mods directory. Enable Bonnie & Clyde in the launcher. | F6 |
| VODKA | Only bonnie-clyde/bc_coop.dll into the mods directory beside vodka.exe or vodka-znver5.exe. No ViceHook installation required. Use borderless or windowed mode. | F1 |
| Larp | Only bonnie-clyde/bc_coop.dll into the runner’s mods directory, usually bin/mods. Enable mods. | F7 |
| Optional legacy ViceHook | Only if ViceHook is installed, use the same binary renamed bc_coop.asi in its ASI folder instead of the DLL. | F1 |

Existing key settings override defaults. Before switching, move the previous plugin out of every loader directory, including plugins. Leave settings and logs in place. WingVIn stores its data under .pengvin/data/bonnie-clyde. VODKA uses mods/bc_coop and can copy a prior settings.txt from bc_coop beside the executable only when none exists in the new location. Restart after changing loaders. The standalone host stays loaded for the life of VODKA. Do not hot reload it.

## Update or switch loaders

Back up your plugin and data separately. Keep the existing data folder when updating the same loader. For a different loader start once, exit and locate its new data folder. If the locations differ you may copy your own settings.txt and extras.txt after backing up the destination. Keep settings private. Check for saved keys, codes and recent addresses. To roll back, close the game and restore the earlier plugin and matching settings together.

Compare both menus. RC2 displays v0.4.0-rc.2 and Protocol 11 side by side. Use the same ZIP, even when the protocol matches. v0.3.0 uses protocol 10 and cannot join. See docs/install.md and docs/guide.md inside this archive for step-by-step help.

## First test

1. Open Diagnostics. Check the current runtime in Customization. WingVIn also has a runtime page. Check for missing required functions before attempting a connection. A failure should identify the missing feature.
2. Optional solo check on a backup save only. In free roam select Diagnostics > Customization > Check local look and car, first on foot and then in the driver seat. With Built-in 1.0.2.1, record the count of keys rebuilt for both protagonists. A mismatch means some items may be skipped. With no outfit provider this check can request, copy and release a temporary local collection. It never equips an item. A positive local copy does not establish portable item keys. A plate type does not identify the text. Stop testing and restart if release fails.
3. Open the menu, try a controller, switch windows and return. Check tag scale, theme and notifications. VODKA’s desktop overlay can be hidden by exclusive fullscreen or game capture. Test display capture with private windows closed.
4. Host, leave and rehost. Check performance with the menu closed before asking a partner to join. Each player should use the same archive. Host and join using the trusted peer’s address, or the virtual address on a shared VPN. UDP 30140 is the default. Allow the selected game on the intended Windows network profile. Do not disable the firewall.
5. Test both host directions. Verify visibility, controls, driver/passenger swaps, parked vehicles, suppressors, pursuits, door and loot states, separation, reconnect, and resync after a story hold. Both peers need a working outfit provider and outfit sync enabled. Test a single accessory change first. The built-in provider is experimental and restricted to game build 1794606036. Check Parts provider and Plate provider separately. Try a supported upgrade with the replica stopped and no local passengers. Some layers and late plates may be skipped. Your driver plate is shared with a compatible partner when car sync is active. Use a trusted peer. No phone app, automatic save transfer or hosted service.
6. Exit normally and check settings retention. Keep logs private. Report loader versions, runtime choice, which side hosted, steps, observed result and reviewed local reports from Diagnostics → Recovery and feedback → Save local diagnostics.

## Rollback

Close the game. Remove the test DLL or its ASI copy. Restore your previous plugin and the backup of settings if needed. Never replace a save as part of plugin rollback.

Bonnie & Clyde builds on Wanted Together by TalonEye and contributors. See ATTRIBUTION.md, UPSTREAM.md and the included licenses. Keep this test build private. Provide matching source and notices with any future public distribution.
