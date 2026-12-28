# Play Bonnie & Clyde with a friend

**One person hosts. The other joins.** If you play in different homes and neither of you has set up your router for the game, try Radmin VPN together first. If you already share a home network, skip the VPN.

[First game](#first-game) · [Already on v0.2.0?](#playing-on-v020) · [Something went wrong](#connection-troubleshooting) · [Report a problem](#report-a-problem)

Compare the version at the bottom of each menu. In 0.3.0, open **Diagnostics → Session compatibility** to compare both build identifiers.

## Synchronization in 0.3.0

Open **Advanced → Synchronization** before connecting. Both players can choose which features to share. During a session the shared rows show what the two PCs agreed to use. NPC damage needs street traffic and NPCs. Robbery sites need objects and pickups.

- **Environment** controls the host’s time and weather, rain and wind, explosions, fires and projectiles. These start on for fresh installs. Rain and wind require time and weather. If you notice stutter during fights, try disabling fires and explosions on both PCs first.
- **Street details** includes experimental NPC controls. Leave weapon assignment, shot replay and its local damage option off during normal play. They can cause crashes or inconsistent damage.
- **Restore sync defaults** applies the new profile after upgrading. Otherwise saved preferences take priority. This button leaves money settings and host rules alone. Automatic fence credits require both players to opt in each run.

Use a backup save for experimental testing. To check preferences, disable one shared feature, restart the game and confirm the switch stayed off. Reconnect with your friend and check both menus.

## Connect and capture in 0.3.0

- Host a game and select a row in **Address to share** to copy it. Send it privately. For Radmin, pick the Radmin row.
- Choose **Paste address and review**, check the address, then press **Enter** to join. Ctrl+V also replaces the address in direct and NAT fields. Copy only one IPv4 address, optionally followed by a colon and port. Type hostnames manually.
- **Reconnect to last host** retries immediately. **Recent hosts** remembers up to five successful direct or NAT joins locally by numeric address and method. An older numeric last attempt can appear after upgrading. Check with the host if the address has changed.
- History is on by default. Forget one entry, clear all, or disable **Remember hosts locally** to clear and stop saving. Addresses are plain text in settings. Clearing history leaves clipboard contents and logs alone.
- Before recording, close address, details and diagnostic pages. Recent rows hide part of the IP. The editor and copy pages show it. Check a short clip for the menu and partner tag. If missing, turn on **Customization > Interface > Basic overlay** and try again. This uses simple text and rectangles for the menu and tag, preserving your theme for when you switch back. If both modes fail, try display capture on a private desktop. A recorder can capture before ViceHook draws.
- Alt+Tab keeps the last valid overlay size while the game renders. A minimized or suspended game may stop producing frames.

## First game

### 1. Get both PCs ready

- Back up both saves. Install the **same mod ZIP** on both PCs using the [installation steps](../README.md#installation). Use matching game and runner versions while troubleshooting.
- Load a save where you can walk around freely. Stay away from missions. Open the menu with **F1** on VODKA or **F7** on Larp.
- Open **Connect** on both PCs. Free Roam is automatic in 0.3.0. If an older build shows a **Free Roam** switch, enable it on both PCs. Choose the same private **Session code**. You choose this code together. Capital letters matter. Use a fresh code you do not use anywhere else.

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

## Playing on v0.2.0

The released v0.2.0 ZIP has earlier labels. You can still follow the same steps.

- **Host** chooses **Host a session**. On the same home network, look for **LAN address** while waiting. For Radmin, read the host's address directly from the Radmin VPN window.
- **Friend** chooses **Join by address...** and enters the host's address. Use **Rejoin** only if it hasn't changed.
- **Direct connection (NAT punch)** is a separate method where both players need to enter addresses. Skip it for home networks and Radmin.
- **Address to share**, the new connection hints and coordinator options are available in v0.3.0. Both players should use the same build.

## Connection troubleshooting

Start with the symptom that matches your screen. Try one change at a time.

| What happened? | Try this first | If that doesn't work |
|---|---|---|
| F1 does nothing | Load a playable save. On Larp use F7. Check [where the plugin belongs](../README.md#installation). | Close the game, check for duplicate co-op plugins and restart. On ViceHook, check whether `ViceHook.log` mentions `bc_coop.asi`. |
| We are both waiting | Both players may have chosen Host. | One player stays hosting. The other selects **Disconnect** and then **Join a friend**. |
| No Radmin address appears | Check that both friends are online in the same Radmin network. Choose **Address to share → Refresh addresses**. | Read the host's address directly in Radmin. If you started Radmin after the game, restart the session with Radmin already connected. |
| Joining counts down, then fails or says no reply | Check that the host is still waiting. Compare every digit with the host's current address. If it changed, enter it again instead of retrying the old one. | On the same network, leave guest Wi-Fi and check the game is allowed through the host's firewall on the trusted network. In different homes, try the Radmin steps above. |
| It says unreachable | Ask the host to start hosting again and resend the full address. Check the number after the colon. | Swap who hosts and use the new host's address. If only one direction works, report which PC could host. |
| Wrong session code | The host answered. Check spelling and capitalization on both PCs. | Disconnect, clear the old code completely on both PCs, set the same new code, then host again. |
| Different protocol or build | Compare the ZIP filenames, including any build suffix. | Close both games and reinstall from the same archive. Check that there is only one copy of the plugin on each PC. |
| Session full | Only two players can connect. Ask the previous guest to leave. | Have the host disconnect and start a fresh session. |
| Port busy or denied | Close any extra copy of the game or test bot and try hosting again. | In v0.3.0, the host can change **Connect → Advanced → Local UDP port** before hosting. Send the updated address including the new number. |
| Connected but no partner or shared traffic | Check **Diagnostics → World sync**. Compare **Partner here** with **You on their PC**. Meet within 250 metres for shared traffic. | Open **Diagnostics → Recovery and feedback → Resync tools** and try **Refresh partner on foot** or **Resync nearby world** if available. |
| A player disappears while loading | Let the game finish loading. Give the connection time to recover. | If the session ends, check that the host is still waiting. Retry the last address only if it hasn't changed. |
| The session ends near a mission | Move both players away from story triggers. Older versions can disconnect. On 0.3.0, return to free roam and wait for sync to resume. | Load a free-roam save on both PCs and try again away from the mission. |
| The host's game closes when a friend joins | Save both logs before another attempt. Record whether either player saw **Connected**. | Compare game, runner and mod builds. Remove other multiplayer plugins for the test. If it repeats, stop and report the crash. Changing network settings alone may not help. |

In 0.3.0, **Spawned** means the other PC reported an active replica. **No report** can mean an older build, a stale connection or a character still loading. **Replica problem** indicates a missing, hidden, disabled or misplaced replica. If it persists, stand on foot outside a cutscene, mark the same moment on both PCs and save both diagnostics.

In v0.3.0, open **Connect → Details (may show IP)** for the full message. **Try this** gives a short suggestion. For players managing their own router or coordinator, see [advanced network setup](p2-network.md).

## Report a problem

On both PCs open **Diagnostics → Recovery and feedback → Export anonymous report** before starting another session. Look for `bc_coop_diagnostics.txt` beside the logs. Version 0.3.0 keeps the latest network summary after a disconnect. If the game crashed, save the existing logs instead.

Copy this into a [GitHub issue](https://github.com/Rssln-0o0/bonnie_clyde/issues). Attach the two reports labelled host and guest if available.

```text
Mod ZIP on each PC:
Game, runner and hook versions on each PC:
Same home network, Radmin, or another setup:
What the host saw:
What the friend saw:
Did either screen say Connected?
Last action before the problem:
What changed when you swapped hosts?
```

Remove addresses, codes, passwords, keys, player names and personal paths from screenshots or logs before posting. Never upload a save just to diagnose a connection.

For historical commands and older defaults, see the [original feature reference](legacy-guide.md).


## Session compatibility in 0.3.0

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

Both updated PCs share numeric ViceHook and game build information when available, API and scanner availability, weather preferences and effect switches in existing ping replies. The report does not send an extra packet or change connection rules. The anonymous export includes fixed comparison labels instead of the partner's free-text build string. After disconnect, a saved compatibility section marked `last_sample` describes the previous pairing. Export before starting a new session.


## Recover sync without leaving in 0.3.0

Open **Diagnostics → Recovery and feedback → Resync tools** on the PC showing the problem. Wait for fresh player updates and finish loading or boarding first. Use matching builds for two-way snapshot requests.

| Action | When to use it |
|---|---|
| Refresh partner on foot | If the partner is missing or misplaced, meet within 120 m on foot. This rebuilds the local stand-in. Automatic and manual character repairs share a ten-second cooldown. |
| Refresh partner vehicle | Stop within 120 m. The partner must drive their own vehicle with no other occupants in the local copy. The mod retries seat, plate and vehicle state on that copy without replacing it. Shared, parked or missing cars stay under normal lifecycle management. |
| Resync outfits and parts | With appearance sync negotiated, meet within 120 m. Recheck the local replica and request the partner's current outfit and vehicle parts. |
| Resync nearby world | Meet within the shared street. Request fresh host data and replay eligible site changes. Existing pickup ownership, loot and payments are preserved. |
| Resync everything | Try each eligible action once. On foot the vehicle action is normally skipped. In a vehicle the character rebuild is skipped. |

A five-second cooldown follows accepted manual requests. Incoming snapshot requests have a separate five-second limit. The result lists scheduled work. It cannot confirm delivery or a successful in-game repair. If a problem persists, mark the moment and export diagnostics from both PCs.
