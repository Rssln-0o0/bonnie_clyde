# Bonnie & Clyde v0.2.6 · Free Roam stability hotfix

Download **bonnie-clyde-v0.2.6.zip** under Assets. Use the same archive on both PCs. This release uses protocol 10. The source archives do not contain the compiled plugin.

> [!WARNING]
> Back up both saves. Use separate test saves and play only with a trusted friend. Crashes, desync and persistent changes to money or world objects are possible. The reported host crash has no confirmed fix.

**Before connecting, both players must turn on Free Roam in Connect.** Check this after each game launch. If only one of you enables it, the session can connect while one player remains invisible. Disconnect, match the setting and reconnect. Keep **Advanced > Synchronization > Partner replica** on.

## What changed

- Both players stay connected when a monitored story script starts. An alert explains why gameplay sync paused. Return to Free Roam on both PCs to resume automatically after a clear scan.
- If mission monitoring fails, restart the affected game. Manual disconnects and network timeouts still work.
- An existing single `billionaireredintro` thread can continue through the join. New instances and manual mission tags still trigger protection.
- A session code mismatch now tells the guest when one player has codes turned off.

Story play remains unsupported. Temporary replicas and object tracking can reset on a pause. Check balances manually if a payment was pending.

## Install

Close the game. With ViceHook, replace the previous plugin with **bc_coop.asi** in **VODKA/mods**. Load one copy only. See INSTALL.txt for other loaders. Neither EXE is needed for ordinary play. Read the [player guide](https://github.com/Rssln-0o0/bonnie_clyde/blob/hotfix/v0.2.6/docs/guide.md) before connecting.

## Connectivity checklist

Use the same runner and hook versions on both PCs. Load free roam away from missions. Match Free Roam and a private session code. Keep experimental options off. Change one thing at a time.

1. **Baseline.** On the same home network use Wi-Fi or Ethernet. In different homes start with Radmin VPN. Host a session and share the full matching address privately. The friend chooses Join a friend. Confirm both menus say Connected. Meet within 250 m, walk and drive together for five minutes.
2. **Swap roles.** Disconnect normally. Have the other PC host. Confirm each player can leave and rejoin. Record which PC hosted if a crash occurs.
3. **Direct internet.** For players in different homes, disconnect Radmin and start fresh. Use the host's public address if forwarding is already configured. Otherwise try [manual NAT punch](https://github.com/Rssln-0o0/bonnie_clyde/blob/hotfix/v0.2.6/docs/p2-network.md#manual-nat-punch) on both PCs. Allow the countdown to finish and record the exact message. No router changes are required for this test.
4. **Check refusals.** On a known working route, deliberately enter a different session code on the guest. Expect a refusal. Correct it and retry the same address.
5. **Check recovery.** In a safe area on foot, interrupt the guest's connection for about ten seconds and restore it without pressing Disconnect. Look for movement to resume on both PCs, one partner per game and no repeated actions. A short interruption may recover before a timeout is counted. A deliberate Disconnect should end play.
6. **Optional private infrastructure.** Only if a coordinator is configured, try pairing and record the actual route in Connect → Advanced. A successful direct connection does not test relay forwarding. See [private setup](https://github.com/Rssln-0o0/bonnie_clyde/blob/hotfix/v0.2.6/docs/p2-network.md).

For each run record who hosted, time to connect, route, average ping, state gaps and recovery time. On both PCs use **Diagnostics → Recovery and feedback → Export anonymous report**. Rename each report by role and run before exporting again. If the game crashes, preserve both logs before restarting and record whether either player saw Connected. Keep full logs, dumps, addresses, passwords and keys private.

## Known limits and feedback

The pause menu can interrupt play. Police and robbery outcomes can differ. Leave automatic fence credits off unless you understand the payment limits. Plates, outfits and parts may differ, and garage ownership stays local. Vehicle entry can fall back to direct seating.

[Report an issue](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with both players’ roles, connection method and steps to reproduce it. Redact IP addresses, session codes and personal paths. The [0.3.0 roadmap](https://github.com/Rssln-0o0/bonnie_clyde/blob/hotfix/v0.2.6/ROADMAP.md) prioritizes networking, targeted sync fixes and menu improvements.

Based on [Wanted Together](https://github.com/TalonEye/gta6coop) by TalonEye and contributors. See ATTRIBUTION.md and LICENSE for credits and licensing.
