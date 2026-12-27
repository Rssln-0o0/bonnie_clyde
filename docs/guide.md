# Play Bonnie & Clyde v0.2.6 with a friend

**One person hosts. The other joins.** If you play in different homes and neither of you has set up your router for the game, try Radmin VPN together first. If you already share a home network, skip the VPN.

[First game](#first-game) · [Already on v0.2.0?](#playing-on-v020) · [Something went wrong](#connection-troubleshooting) · [Report a problem](#report-a-problem)

## First game

### 1. Get both PCs ready

- Back up both saves. Install the **same mod ZIP** on both PCs using the [installation steps](../README.md#installation). Use matching game and runner versions while troubleshooting.
- Load a save where you can walk around freely. Stay away from missions. Open the menu with **F1** on VODKA or **F7** on Larp.
- Open **Connect** on both PCs. Turn **Free Roam** on and choose the same private **Session code**. You choose this code together. Capital letters matter. Use a fresh code you do not use anywhere else.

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
- **Address to share**, the new connection hints and coordinator options are available in v0.2.5. Both players should use the same build.

## Connection troubleshooting

Start with the symptom that matches your screen. Try one change at a time.

| What happened? | Try this first | If that doesn't work |
|---|---|---|
| F1 does nothing | Load a playable save. On Larp use F7. Check [where the plugin belongs](../README.md#installation). | Close the game, check for duplicate co-op plugins and restart. On ViceHook, check whether `ViceHook.log` mentions `bc_coop.asi`. |
| We are both waiting | Both players may have chosen Host. | One player stays hosting. The other selects **Disconnect** and then **Join a friend**. |
| No Radmin address appears | Check that both friends are online in the same Radmin network. Choose **Address to share → Refresh addresses**. | Read the host's address directly in Radmin. If you started Radmin after the game, restart the session with Radmin already connected. |
| Joining counts down, then fails or says no reply | Check that the host is still waiting. Compare every digit with the host's current address. If it changed, enter it again instead of retrying the old one. | On the same network, leave guest Wi-Fi and check the game is allowed through the host's firewall on the trusted network. In different homes, try the Radmin steps above. |
| It says unreachable | Ask the host to start hosting again and resend the full address. Check the number after the colon. | Swap who hosts and use the new host's address. If only one direction works, report which PC could host. |
| Host has codes off | The guest supplied a code. Agree on a private code together and have the host restart the session with it set. | If you intended to play without a code, clear the guest’s **Session code** and retry. |
| Host requires a code | Enter the host’s code under **Connect → Session code**. | Check capitalization and retry. |
| Wrong session code | The host answered. Check spelling and capitalization on both PCs. | Disconnect, clear the old code completely on both PCs, set the same new code, then host again. |
| Different protocol or build | Compare the ZIP filenames, including any build suffix. | Close both games and reinstall from the same archive. Check that there is only one copy of the plugin on each PC. |
| Session full | Only two players can connect. Ask the previous guest to leave. | Have the host disconnect and start a fresh session. |
| Port busy or denied | Close any extra copy of the game or test bot and try hosting again. | In v0.2.5, the host can change **Connect → Advanced → Local UDP port** before hosting. Send the updated address including the new number. |
| Connected but no partner or shared traffic | Check that both players enabled Free Roam. Meet within 250 metres and check **Diagnostics → World sync**. | Open **Diagnostics → Recovery and feedback** and try **Refresh partner on foot** or **Resync nearby world** if available. |
| A player disappears while loading | Let the game finish loading. Give the connection time to recover. | If the session ends, check that the host is still waiting. Retry the last address only if it hasn't changed. |
| Story warning and sync paused | Both players should return to free roam. Wait for a clear script scan. | If it persists, compare both logs for `sync paused for story script` and confirm both PCs have v0.2.6. |
| Mission monitor offline | The affected player should restart the game and load a free-roam save. | If it happens again, save both logs and check the runner and hook versions. |
| The host's game closes when a friend joins | Save both logs before another attempt. Record whether either player saw **Connected**. | Compare game, runner and mod builds. Remove other multiplayer plugins for the test. If it repeats, stop and report the crash. Changing network settings alone may not help. |

In v0.2.5, open **Connect → Last connection error** for the full message. **Try this** gives a short suggestion. For players managing their own router or coordinator, see [advanced network setup](p2-network.md).

## Report a problem

On both PCs open **Diagnostics → Recovery and feedback → Export anonymous report** before starting another session. Look for `bc_coop_diagnostics.txt` beside the logs. Version 0.2.5 keeps the latest network summary after a disconnect. If the game crashed, save the existing logs instead.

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
