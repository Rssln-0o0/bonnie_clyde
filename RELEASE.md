# Bonnie & Clyde v0.4.0 RC2

**Release candidate for two-player free roam.** Both players need the same archive and protocol 11. v0.3.0 uses protocol 10. Back up saves and settings and test with a trusted friend. The game may autosave changes.

## Choose one download

- **VODKA with ViceHook** — download **Bonnie-Clyde-v0.4.0-RC2-ViceHook.zip**.
- **WingVIn, standalone VODKA or Larp** — download **Bonnie-Clyde-v0.4.0-RC2-Universal.zip**. Use Universal on both PCs for mixed-loader tests.
- The source archives are for developers. SHA256SUMS.txt covers the three project ZIPs.

RC2 passed automated and mock-loader checks. Two-player validation is still open. Keep a backup of your working version.

## What changed

- The menu footer shows the mod version and protocol side by side. On RC2 look for `v0.4.0-rc.2 | Protocol 11`. The ViceHook key picker retains its original choices.
- Movement uses a bounded history of recent updates. Network profiles adapt to delivery conditions. Combat can use recent position history for firearms, melee and explosions. Long routes still add delay.
- Standalone VODKA, WingVIn and Larp can process incoming traffic between game frames. ViceHook keeps frame-based polling for reload safety.
- The two PCs compare available outfit, vehicle part and plate capabilities. Support depends on the loader, game build and individual item.
- Local diagnostic reports separate network reconnects from synchronization repairs. Export still works after an ordinary disconnect, even with logging off.

## Install or update

Find the package that matches your loader. The dedicated ViceHook ZIP contains `bc_coop.asi`. The universal ZIP contains the DLL and launcher files. Use only one copy. Keep your data folder when replacing the plugin. Read the [installation and migration guide](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/docs/install.md) or the instructions inside your ZIP.

## First session

Open F1 on VODKA, F6 on WingVIn or F7 on Larp, unless you changed the key. Under **Connect** agree on a private session code. One player chooses **Host a session** and sends the correct address from **Address to share** privately. The other uses **Join a friend**. [Connection help](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/docs/guide.md)

## Known limits

Stay away from story triggers. Detection can pause synchronization and cannot protect saves. Shared traffic is local to the players. A scripted safe, NPC response, cosmetic or delayed payout can differ between games. Leave experimental credits off. Real loader combinations, long sessions and recording need community confirmation.

## Feedback

Use **Diagnostics → Recovery and feedback → Save local diagnostics** on both PCs. Review the files before [opening a playtest issue](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose). Include the package, both loaders, host, connection method and the first step where the players saw different results. Keep personal information and raw logs private.

Based on [Wanted Together](https://github.com/TalonEye/gta6coop) by TalonEye and contributors. Maintained by Rssln-0o0. See the accompanying attribution and GPL license.
