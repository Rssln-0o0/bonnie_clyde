# P1 shared free roam

Use matching protocol 10 builds for shared free roam.

## Starting a session

Both players select **Free Roam** in F1 before hosting or joining. The choice lasts until you turn it off or close the game. Leave the session to change it. Use the same build. If one player stays in classic mode, the free-roam client reports the mismatch. Basic player networking can still work.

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

The guard waits for a connected peer advertising Free Roam. It stays active across distance changes and loading screens until disconnect or explicit mode mismatch. The mod leaves map markers alone. The guard cannot switch off individual interaction prompts on VODKA.

Larp can block selected story starts and alert the player. VODKA cannot intercept starts. If either player runs a monitored script, v0.2.6 warns both players and pauses gameplay sync while keeping the connection open. Return to free roam on both PCs. A clear scan allows sync to resume. If monitoring fails permanently, restart the affected game. Temporary replicas and object history can reset during the pause.

A single existing `billionaireredintro` thread at session start is exempt while its ID stays unchanged. A replacement, duplicate, failed listing or explicit mission tag removes that protection against false alarms.

The initial list covers catalogued mission names beginning with intro, airportheist, bankheist, billionaire, finalchapter or finalecontinue. Manual mission tags add to the list. Ambient tags and explicit follow exceptions take precedence over the built-in list. Heuristic guesses never pause sync. Unlisted missions can still start. This needs review against live script logs.

## One validation pass after the project build

1. Start with the bot. Use crowd 12 on a hosting bot, then roam on. Check waiting, near and mismatch states with roam off and roam on. Confirm the guest restores its street when updates stop. Check for duplicate vehicles after reconnect.
2. Vary distance across 250, 280 and 320 m. Wait for crowd warm-up. Check that a parked car with passengers stays together when the area fills up. Swap drivers and compare doors, siren and gradual body damage.
3. Repeat a door opening and a pickup claim under lag and loss. Verify one host acceptance per pickup, no second copy and release on disconnect. Check both logs for rejected claims.
4. With a partner, draw police attention as guest while the host stays out of sight. Compare stars, responding units and targets. Clear guest stars first, then host stars. Repeat with roles reversed.
5. With friendly fire off, let the guest hit a gang member while the host stays behind cover. Check enemy targeting, the host combat group log and the NPC hit sequence numbers on both PCs. Compare health before and after an isolated hit. Repeat with police and swap protagonists. Check that a host bullet does no guest damage until friendly fire is enabled.
6. Repeat under latency and loss. Cross the boundary, revive and reconnect during combat. Check that old hits never carry over. Compare a host-only wanted level in the partner HUD with the guest's own native stars.
7. With disposable saves, check a known campaign entry and an ambient encounter. Verify the expected runner fallback and no mod save transfer. Finish with the pawn shop scenario from the weapon checklist.
