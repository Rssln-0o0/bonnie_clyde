# Bonnie & Clyde v0.2.0 · Experimental

Play two-player free roam as Jason and Lucia. This release brings a standalone menu, a redesigned overhead HUD, and improvements to movement, vehicles and character customization.

> [!WARNING]
> Back up both saves. Crashes, desync and persistent changes to money or world objects are possible. Play with someone you trust. Both PCs need the same **protocol 10** build. Version 0.1.1 cannot join.

## What changed

- Open the standalone menu with F1 on ViceHook or F7 on Larp. Phone integration has been removed. Gameplay controls are blocked while the menu is open.
- See your partner’s name, distance and ping above their health bar within 120 metres.
- Sprint stops and gait changes respond faster. Nearby vehicle entry can play the door animation. Same-model cars have separate identities and a stationary replica can stay nearby for up to 90 seconds.
- On ViceHook 0.31.0, both players can enable **Advanced → Experimental features → Sync outfits & vehicle parts** in Free Roam. This option starts off.

## Installation

1. Download **bonnie-clyde-v0.2.0.zip** from Assets. The source archives do not contain the compiled plugin.
2. Close the game and back up your settings. Replace the old plugin with **bc_coop.asi** in **VODKA/mods** for ViceHook. For other loaders, follow INSTALL.txt. Load only one copy and disable other multiplayer mods. The bot is optional.
3. Load a free-roam save, choose your characters in Customization and enable Free Roam in Connect. Use the same private code. One player hosts and the other joins by address. The default port is UDP 30140.

## Known limits and feedback

The pause menu can interrupt play. Police and robbery outcomes can differ. Leave automatic fence credits off unless you understand the payment limits. Plates, outfits and parts may differ, and garage ownership stays local. Vehicle entry can fall back to direct seating.

[Report an issue](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with both players’ roles, connection method and steps to reproduce it. Redact IP addresses, session codes and personal paths. The [0.3.0 roadmap](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/ROADMAP.md) prioritizes networking, targeted sync fixes and menu improvements.

Based on [Wanted Together](https://github.com/TalonEye/gta6coop) by TalonEye and contributors. See ATTRIBUTION.md and LICENSE for credits and licensing.
