# Play Bonnie & Clyde with a friend

[Install or upgrade](install.md) · [Connection fixes](#connection-troubleshooting) · [Resync](#recover-sync-without-leaving) · [Feedback](#report-a-problem)

**One person hosts. The other joins.** Start with the same ZIP. RC2 shows the version and protocol together in the menu footer. A matching protocol alone does not guarantee identical builds. v0.3.0 uses protocol 10 and v0.4.0 uses protocol 11. Update both PCs together.

## First game

### 1. Get both PCs ready

- Back up both saves. Install the **same mod ZIP** on both PCs using the [installation steps](install.md). Use matching game and runner versions while troubleshooting.
- Load a save where you can walk around freely. Stay away from missions. Open the menu with **F1** on VODKA, **F6** on WingVIn or **F7** on Larp.
- Open **Connect** on both PCs. Free Roam is automatic. Choose the same private **Session code**. You choose this code together. Capital letters matter. Use a fresh code you do not use anywhere else.

### 2. Pick the row that fits you

| Where are you playing? | What both friends do | Which address the host sends |
|---|---|---|
| In the same home | Connect to the same home network. One PC can use a cable. Avoid guest Wi-Fi. | The **Wi-Fi** or **Ethernet** row for that network |
| In different homes with Radmin VPN | Open Radmin VPN. One friend creates a private network and shares its name and password privately. The other joins that network. Check that you both appear online to each other. | The **Radmin** row or the host's address shown in Radmin VPN |
| In different homes with a game connection already set up on the router | Use the host's existing public address and game port. | The host's public address, not the home Wi-Fi row |

The Radmin password gets you into the network. The session code gets you into the game. **Join a friend** asks for the host's address.

### 3. Start the session

| Host | Friend |
|---|---|
| Choose **Connect → Host a session** and wait for **Waiting for friend**. | Stay in **Connect** until your friend is hosting. |
| Open **Address to share**. Find the row from step 2 and send its value privately. Leave the session running. | Choose **Join a friend**. Type the full address you received and press **Enter**. |

For example, if the host sees `Wi-Fi   192.168.1.24:30140`, the friend types **`192.168.1.24:30140`**. Use the host's actual numbers. Copy the colon and everything after it. If you only have an address from Radmin and the host kept the default settings, the address alone works.

**Success looks like this.** Both menus say **Connected** and show the other player's name on the main screen. Meet within 250 metres and check **Diagnostics → World sync** before trying a robbery. A distant map marker alone does not mean the nearby world is shared.

## Connection troubleshooting

Start with the symptom that matches your screen. Try one change at a time.

| What happened? | Try this first | If that doesn't work |
|---|---|---|
| Menu does not open | Try F1 on VODKA, F6 on WingVIn or F7 on Larp. Check your saved key. Check [where the plugin belongs](install.md). | Close the game, check for duplicate co-op plugins and restart. On ViceHook, check whether `ViceHook.log` mentions `bc_coop.asi`. |
| The footer shows a different version or no protocol | Check the archive name and both plugin directories. RC1 and older menus may lack the protocol label. | Exit fully and update from the same ZIP on both PCs. |
| Switching loaders reset my controls | Check the new data directory and saved menu key. | Follow [move settings safely](install.md#switch-loaders-or-move-to-another-game-installation). |
| The menu looks different on the other PC | The loader supplies the drawing interface. Compare the version and protocol instead of the artwork. | Check **Customization → Interface**. Some options depend on rendering support. |
| We are both waiting | Both players may have chosen Host. | One player stays hosting. The other selects **Disconnect** and then **Join a friend**. |
| No Radmin address appears | Check that both friends are online in the same Radmin network. Choose **Address to share → Refresh addresses**. | Read the host's address directly in Radmin. If you started Radmin after the game, restart the session with Radmin already connected. |
| Joining counts down, then fails or says no reply | Check that the host is still waiting. Compare every digit with the host's current address. If it changed, enter it again instead of retrying the old one. | On the same network, leave guest Wi-Fi and check the game is allowed through the host's firewall on the trusted network. In different homes, try the Radmin steps above. |
| It says unreachable | Ask the host to start hosting again and resend the full address. Check the number after the colon. | Swap who hosts and use the new host's address. If only one direction works, report which PC could host. |
| Wrong session code | The host answered. Check spelling and capitalization on both PCs. | Disconnect, clear the old code completely on both PCs, set the same new code, then host again. |
| Different protocol or build | Compare the ZIP filenames, including any build suffix. | Close both games and reinstall from the same archive. Check that there is only one copy of the plugin on each PC. |
| Session full | Only two players can connect. Ask the previous guest to leave. | Have the host disconnect and start a fresh session. |
| Port busy or denied | Close any extra copy of the game or test bot and try hosting again. | The host can change **Connect → Advanced → Local UDP port** before hosting. Send the updated address including the new number. |
| Connected but no partner or shared traffic | Check **Diagnostics → World sync**. Compare **Partner here** with **You on their PC**. Meet within 250 metres for shared traffic. | Open **Diagnostics → Recovery and feedback → Resync tools** and try **Refresh partner on foot** or **Resync nearby world** if available. |
| A player disappears while loading | Let the game finish loading. Give the connection time to recover. | If the session ends, check that the host is still waiting. Retry the last address only if it hasn't changed. |
| The session ends near a mission | Move both players away from story triggers. Older versions can disconnect. Return to free roam and wait for sync to resume. | Load a free-roam save on both PCs and try again away from the mission. |
| The host's game closes when a friend joins | Keep existing logs private. Save a report on the other PC if it is still running. Record whether either player saw **Connected**. | Compare game, runner and mod builds. Remove other multiplayer plugins for the test. If it repeats, stop and report the crash. Changing network settings alone may not help. |

**Spawned** means the other PC reported an active replica. **No report** can mean an older build, a stale connection or a character still loading. **Replica problem** indicates a missing, hidden, disabled or misplaced replica. If it persists, stand on foot outside a cutscene, mark the same moment on both PCs and save both diagnostics.

Open **Connect → Details (may show IP)** for the full message. **Try this** gives a short suggestion. For players managing their own router or coordinator, see [advanced network setup](p2-network.md).

## Session compatibility

Open **Diagnostics → Session compatibility** before joining to check your setup. While connected you can also open **Connect → Session compatibility**. Allow a few seconds for the other PC to reply.

| What you see | What to check |
|---|---|
| Different mod builds | Compare the complete build IDs. Install the same ZIP on both PCs, even if the version in the footer matches. A protocol mismatch still prevents joining. |
| Game or ViceHook versions differ | Compare **Your setup** with **Partner setup**. Match versions when troubleshooting. ViceHook reports its API version and the game build. Check VODKA versions separately. Larp does not provide these build numbers here. |
| Same character | Choose different protagonists. Check the active save and character selection on both PCs. |
| Peer did not offer / Off here | Compare **Sync differences** on both PCs. Review **Advanced → Synchronization** before the next session. Some features require another channel, such as objects for robbery sites. |
| Unavailable | Check the relevant API or scanner on the indicated PC. Missing natives can include optional functions. Available APIs do not guarantee every outfit, part or object will work. |
| No current report / Awaiting fresh state | Check **Diagnostics → Network**. A loading screen, an older build or a delayed reply can leave some checks unknown. |
| Move closer / Paused | Meet within 250 m or resolve the mission hold first. Negotiated means both PCs agreed on a feature. Verify its actual behavior in game. |

The guest decides whether to follow host weather and wind. The report shows that preference separately from shared channels. Matching settings are not required for every option.

Both updated PCs share numeric ViceHook and game build information when available, API and scanner availability, weather preferences and effect switches in existing ping replies. The report does not send an extra packet or change connection rules. The local report includes fixed comparison labels instead of the partner's free-text build string. After disconnect, a saved compatibility section marked `last_sample` describes the previous pairing. Export before starting a new session.


## Recover sync without leaving

Open **Diagnostics → Recovery and feedback → Resync tools** on the PC showing the problem. Wait for fresh player updates and finish loading or boarding first. Use matching builds for two-way snapshot requests.

| Action | When to use it |
|---|---|
| Refresh partner on foot | If the partner is missing or misplaced, meet within 120 m on foot. This rebuilds the local stand-in. Automatic and manual character repairs share a ten-second cooldown. |
| Refresh partner vehicle | Stop within 120 m. The partner must drive their own vehicle with no other occupants in the local copy. The mod retries seat, plate and vehicle state on that copy without replacing it. Shared, parked or missing cars stay under normal lifecycle management. |
| Resync outfits and parts | With appearance sync negotiated, meet within 120 m. Recheck the local replica and request the partner's current outfit and vehicle parts. |
| Resync nearby world | Meet within the shared street. Request fresh host data and replay eligible site changes. Existing pickup ownership, loot and payments are preserved. |
| Resync everything | Try each eligible action once. On foot the vehicle action is normally skipped. In a vehicle the character rebuild is skipped. |

A five-second cooldown follows accepted manual requests. Incoming snapshot requests have a separate five-second limit. The result lists scheduled work. It cannot confirm delivery or a successful in-game repair. If a problem persists, mark the moment and export diagnostics from both PCs.

## Synchronization

Open **Advanced → Synchronization** before connecting. Both players can choose which features to share. During a session the shared rows show what the two PCs agreed to use. NPC damage needs street traffic and NPCs. Robbery sites need objects and pickups.

- **Environment** controls the host’s time and weather, rain and wind, explosions, fires and projectiles. These start on for fresh installs. Rain and wind require time and weather. If you notice stutter during fights, try disabling fires and explosions on both PCs first.
- **Street details** includes experimental NPC controls. Leave weapon assignment, shot replay and its local damage option off during normal play. They can cause crashes or inconsistent damage.
- **Restore sync defaults** applies the new profile after upgrading. Otherwise saved preferences take priority. This button leaves money settings and host rules alone. Automatic fence credits require both players to opt in each run.

Use a backup save for experimental testing. To check preferences, disable one shared feature, restart the game and confirm the switch stayed off. Reconnect with your friend and check both menus.

## Connect and capture

- Host a game and select a row in **Address to share** to copy it. Send it privately. For Radmin, pick the Radmin row.
- Choose **Paste address and review**, check the address, then press **Enter** to join. Ctrl+V also replaces the address in direct and NAT fields. Copy only one IPv4 address, optionally followed by a colon and port. Type hostnames manually.
- **Reconnect to last host** retries immediately. **Recent hosts** remembers up to five successful direct or NAT joins locally by numeric address and method. An older numeric last attempt can appear after upgrading. Check with the host if the address has changed.
- History is on by default. Forget one entry, clear all, or disable **Remember hosts locally** to clear and stop saving. Addresses are plain text in settings. Clearing history leaves clipboard contents and logs alone.
- Before recording, close address, details and diagnostic pages. Recent rows hide part of the IP. The editor and copy pages show it. Check a short clip for the menu and partner tag. If missing and the option is available, turn on **Customization > Interface > Basic overlay** and try again. This uses simple text and rectangles for the menu and tag, preserving your theme for when you switch back. If both modes fail, try display capture on a private desktop. A recorder can capture before ViceHook draws.
- Alt+Tab keeps the last valid overlay size while the game renders. A minimized or suspended game may stop producing frames.

## Default controls

| Action | Input |
|---|---|
| Open or close the menu | F1 on VODKA, F6 on WingVIn, F7 on Larp, or right shoulder + D-pad left |
| Navigate and confirm | Arrow keys and Enter, or D-pad and A |
| Back | Backspace or B |
| Revive, ride or accept | H |
| Ping | J |
| Mark a problem in both logs | Home on VODKA and WingVIn, F8 on Larp |

The menu requests exclusive gameplay input while open, including text entry. **The world keeps running.** Find cover before opening it during combat. Bindings are under **Advanced → Settings and controls**.

### Loot and fencing

In **Partner actions → Loot and fencing**, choose **Set my bag count and value**. Each carrier records their **own current total**. For two bags worth $3,000 combined, enter `2 3000`. Enter `0 0` to clear your bags. The console equivalent is `mod coop loot bags 2 3000`. Repeating this replaces your previous entry. Both players see the combined total.

**Automatic fence credits are off by default.** The mod counts balance changes for diagnostics. A balance change alone does not identify a sale. For a first test, leave credits and ordinary earnings splitting off. Compare both balances with the actual notification.

For a payout test on separate saves, both players must enable **Advanced → Synchronization → Automatic fence credits** before connecting. Fence your bags in-game and select **Watch my fence payment** (`mod coop loot fence`) before the game pays you. The mod watches for a single matching increase in your character's money. If detected, the intended result is $3,000 each. Declaring bags alone does not award cash. Only one batch per carrier can be pending.

Check **Combined** or use `mod coop loot status` to check totals or **Cancel payment watch** (`mod coop loot cancel`) to stop watching an unmatched deposit. Fees, spending, equal unrelated earnings or a separate bank balance can cause missed or incorrect credits. The ledger does not transfer physical bags. After a link loss, check **Last interrupted loot** in Recovery and feedback. This local reminder expires when the session ends. Verify both balances before re-entering totals. Deposits are never automatically restored after disconnect. Read the [robbery and payment notes](p2-robberies.md) before testing.


## Report a problem

1. On each PC open **Diagnostics → Network**. Note whether the connection stalled or just felt delayed. High round-trip time alone does not prove packet loss.
2. Open **Diagnostics → Recovery and feedback → What gets exported?** Then choose **Save local diagnostics**. In v0.3.0 the button is **Export anonymous report**. No upload occurs.
3. Look in the [loader’s data folder](install.md#switch-loaders-or-move-to-another-game-installation) under `logs`. The first file is `bc_coop_diagnostics.txt`. Later exports use numbered filenames. Export after a disconnect before starting another session or closing the game. An unsaved snapshot may be lost in a crash.
4. Review both files. Label them host and guest outside the files. Submit a [playtest report](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with each loader version, the archive name, connection method, steps, both views and whether swapping hosts helped.

Never post codes, addresses, raw logs, crash dumps, personal paths or saves. Reports contain aggregate traffic and timing data. RTT percentiles cover up to 128 recent samples. The game cannot always distinguish a VPN from another UDP route.
