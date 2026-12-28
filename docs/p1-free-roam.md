# P1 shared free roam

Use matching protocol 10 builds for shared free roam.

## Starting a session

Free Roam is automatic in 0.3.0. Both players advertise available features when connected. A legacy Classic peer with no feature flags gets basic player and vehicle sync. Other shared features require matching support. Automatic fence credits always require consent from both players.

Check the host's shared wanted setting. Free Roam respects that rule. Time and weather still follow the guest's sync setting. Choose separate test saves. Free Roam skips the mod's story save exchange, but the game can still autosave.

## What the players share

Within 250 m, the guest starts replacing local street activity with the host's pedestrians and traffic. The mod warns at 280 m and leaves the shared area beyond 320 m. Crossing the outer limit pauses shared wanted updates. Move back inside 250 m to resume. Distance uses the horizontal plane. Each PC measures its own position against the latest peer update, so boundaries can differ during fast travel.

The guest releases street copies, door changes and mirrored props after three seconds without fresh player data. This does not close the connection. Watch the F1 status and the roam log lines. The status reports the negotiated settings. It cannot confirm that the engine created every copy.

The host sends nearby encounters first, including occupied pursuit vehicles. Each guest copy accepts newer rounds for its own ID. A late update for one entity does not invalidate a different entity from the same batch. The guest can report an encounter to the host through its wanted level. The host accepts higher stars but ignores a brief echo after escape. The game still runs local dispatch, perception and damage. Independent officers and different reactions remain possible. Free Roam keeps experimental replica arming, replica bullets and replica damage off.

Host and guest share doors and existing objects when both support them. A guest pickup claim gets up to three sends. The host checks that the guest was recently nearby and the pickup still exists. The host hides a confirmed pickup until session cleanup. This is temporary world state. No shared inventory or persistent reward ledger exists yet.

## Combat and police

Both peers advertise combat with bit 8 in the free-roam mask. Inside the shared area, the host temporarily gives the guest stand-in the host's relationship group when both natives are available. Only the clone changes. When the guest damages a shared NPC, the host supplies the stand-in as the damage source if present. The game chooses targets. A relationship group cannot make a clone a second engine player.

The host measures health lost by the stand-in before replacing it, including lethal hits. A selected NPC with a matching model and a positive damage check can cause one NPC hit report per sample. Player hits still depend on friendly fire. Unknown sources and the host's car do not generate NPC reports. If several attackers land hits in a frame, only aggregate loss is available. A confirmed player hit takes priority. The stand-in may die and respawn even when the guest takes no damage.

The guest accepts only host reports referencing a live guest snapshot no more than 750 ms old. Repeated copies of one packet count once. Leaving the shared area, disconnecting, entering a scene or going down invalidates old snapshots. A late or lost report can mean missed damage. Native guest damage can still overlap host reports. The guest applies generic damage, so matching armour, reaction animations and kill attribution need gameplay checks.

With shared wanted enabled, the partner HUD shows host stars. The guest no longer files a local crime just to match higher host stars when combat is negotiated. The host can still react to higher guest stars. Escape uses the existing shared clear rules. Local crimes can still generate independent dispatch. Older free-roam peers keep the prior wanted behavior and receive no NPC hit packets.

## Story guard

The guard starts with fresh player states and stays active across distance changes and loading screens. Larp can refuse selected story starts. VODKA cannot disable individual mission prompts. When a monitored script runs, matching builds pause gameplay sync and keep exchanging network state. Return to free roam on both PCs to resume. If the mission monitor fails permanently, restart the affected game.

A single existing `billionaireredintro` thread may persist across a join. Changed or duplicate thread IDs, a failed scan and explicit mission tags prevent that exception. Avoid active missions even when no warning appears.

The initial list covers catalogued mission names beginning with intro, airportheist, bankheist, billionaire, finalchapter or finalecontinue. Manual mission tags add to the list. Ambient tags and explicit follow exceptions take precedence over the built-in list. Heuristic guesses never pause sync. Unlisted missions can still start. This needs review against live script logs.

## Partner recovery in 0.3.0

Open **Diagnostics → World sync** on both PCs. Compare **Partner here**, **You on their PC**, **Character** and **Vehicle**. A spawn report only confirms a local game entity. It cannot establish that the other player sees a correctly rendered outfit.

- After a loading screen or interruption, the mod waits for two distinct fresh partner updates before resuming. When available, the game’s local interior readiness check also pauses replication during loading. The mod never compares interior IDs between PCs.
- Beyond 450 m horizontally, the mod defers new partner and vehicle spawns. It resumes spawning at 350 m or closer. The map and **Go to partner** still use network positions. The nearby street limits above are separate.
- To refresh a missing partner, meet within 120 m on foot, wait for live player updates and open **Diagnostics → Recovery and feedback → Refresh partner on foot**. The refresh targets the character and preserves the vehicle. If another player occupies a vehicle during cleanup, the mod releases control of the vehicle.
- When multiple new entities of the requested model appear at the spawn point, the mod waits for a unique match. The engine can still deliver a queued spawn late. Record any extra characters or cars and whether the spawn or lost entity counters increased.

## One validation pass after the project build

1. Start with the bot. Use crowd 12 on a hosting bot, then roam on. Use the bot commands `roam off` and `roam on` to verify a visible partner in both basic and shared modes. Confirm the guest restores its street when updates stop. Check for duplicate vehicles after reconnect.
2. Vary distance across 250, 280 and 320 m. Wait for crowd warm-up. Check that a parked car with passengers stays together when the area fills up. Swap drivers and compare doors, siren and gradual body damage.
3. Repeat a door opening and a pickup claim under lag and loss. Verify one host acceptance per pickup, no second copy and release on disconnect. Check both logs for rejected claims.
4. With a partner, draw police attention as guest while the host stays out of sight. Compare stars, responding units and targets. Clear guest stars first, then host stars. Repeat with roles reversed.
5. With friendly fire off, let the guest hit a gang member while the host stays behind cover. Check enemy targeting, the host combat group log and the NPC hit sequence numbers on both PCs. Compare health before and after an isolated hit. Repeat with police and swap protagonists. Check that a host bullet does no guest damage until friendly fire is enabled.
6. Repeat under latency and loss. Cross the boundary, revive and reconnect during combat. Check that old hits never carry over. Compare a host-only wanted level in the partner HUD with the guest's own native stars.
7. With disposable saves, check a known campaign entry and an ambient encounter. Confirm a detected mission pauses both games’ sync, clearing the mission restores it and neither game transfers a save. Repeat with the other PC triggering the mission. Finish with the pawn shop scenario from the weapon checklist.
8. Swap hosts and repeat the same sprint, turn, stop, ladder and fence route. Compare both screens for vertical corrections, late turns and duplicated climbs. Check both logs for replica status and position error.
9. Drive more than 450 m apart, then return through 350 m and 250 m. Check the map throughout. Compare character counts before and after the reunion and verify outfits and vehicle parts on both screens.
10. Enter and exit an interior with a loading transition. Check that the session remains connected and both replicas recover. Repeat after a brief network interruption as a passenger and after a model change on foot.
11. Park the partner’s vehicle. Refresh the partner on foot and verify the car remains. Disconnect while seated as a passenger and check that the retained car is visible, unfrozen and usable. Repeat with host and guest swapped.
