# Bonnie & Clyde v0.3.0 · Free Roam and sync recovery

Download **bonnie-clyde-v0.3.0.zip** from Assets on both PCs. The source archives contain code only. This release uses protocol 10.

> [!WARNING]
> Back up both saves and use separate test saves. Play only with a trusted friend. Crashes, desync and permanent changes to money or world objects are possible. Avoid story missions and leave automatic fence credits off for your first session.

## What changed

- **Partner visibility and recovery.** The mod checks for missing partner replicas and retries recovery. If only one player can see the other, meet on foot within 120 m. On the affected PC, open **Diagnostics → Recovery and feedback → Resync tools → Refresh partner on foot**.
- **Shared world.** Free Roam is automatic. Synchronization work adapts to activity. You can request fresh nearby world, outfit and vehicle data without leaving the session. Compare both PCs in **Diagnostics** if a feature appears to be missing.
- **Easier connections.** Select an address to copy it. Your friend can paste and review it before joining. Recent hosts remembers up to five successful direct or NAT joins. Addresses are saved locally in plain text by default. Turn off **Remember hosts locally** to clear them and stop saving.
- **Standalone menu.** Adjust menu size, partner tag size, theme and notifications under **Customization → Interface**. Alt+Tab preserves the last valid overlay size. Try **Basic overlay** if a recorder misses the menu or partner tag.

## Installation

1. Close the game. Back up your existing plugin and settings. Remove older copies and disable other multiplayer mods.
2. Extract the ZIP. With ViceHook, place only `bc_coop.asi` in `VODKA\mods`. VISE users should use `VODKA\plugins` instead. For Larp, rename it to `bc_coop.dll` and install in `bin\mods`. Use one location only. The two EXEs are optional tools.
3. Load a free-roam save. Open **F1** on VODKA or **F7** on Larp. Confirm both menus show **0.3.0**. Choose different protagonists and use the same private session code.

## Connectivity checklist

- One player chooses **Connect → Host a session → Address to share**. Select the address for your shared network and send it privately.
- The other chooses **Connect → Paste address and review**, checks the address and presses **Enter**.
- If direct internet play fails, join the same private Radmin VPN network and use the host’s Radmin address. A VPN cannot guarantee lower ping. See the [connection guide](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/docs/guide.md#connection-troubleshooting).

## Known limits and feedback

Long-distance sessions can show delayed movement and corrections. Pausing, loading or suspending the game can interrupt networking. Recording software may miss both overlay modes. Story detection is incomplete. Police, loot, outfits and vehicle parts can differ between PCs. Garage ownership stays local.

[Report a problem](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with both players’ roles, runtime versions, connection method and steps to reproduce it. Export reports on both PCs under **Diagnostics → Recovery and feedback → Export anonymous report**. Check files for private information before sharing. Keep addresses, codes and full logs private.

Based on [Wanted Together](https://github.com/TalonEye/gta6coop) by TalonEye and contributors. See LICENSE, ATTRIBUTION.md and NATIVES-LICENSE for credits and licensing.
