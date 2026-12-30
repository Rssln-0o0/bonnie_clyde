# Combat rewind in v0.4.0

Use matching protocol 11 builds on both PCs and for the bot. The v0.3.0 release uses protocol 10. A protocol mismatch stops the join before gameplay, including over Radmin VPN. Back up both saves and use a trusted partner.

## What the receiver checks

The game first reports damage on a local copy or detects an explosion. The mod sends the observation with a session ID, event number, timestamp and reference to the receiving player's snapshot or the host's entity round. Player damage goes to the victim. The host checks impacts on shared pedestrians and vehicles. Only the host can forward NPC damage to the guest.

Each combat report is sent three times over UDP. The receiver keeps a 128-event replay window and accepts an event number at most once per connection. Losing all copies still loses the event. This mechanism supplies no authentication.

The receiver keeps up to 24 player samples and 12 samples per tracked entity. It rejects missing references and samples older than 750 ms. It uses the measured clock difference when available, otherwise half the measured round trip plus local queue time. A pose between samples uses interpolation. Prediction beyond the last sample stops at 180 ms and has a distance cap. The check runs on stored positions without moving game entities. Death, interruptions, vehicle or character changes and large position jumps can invalidate history. A hit in the transition can be lost.

| Observation | Validation and limits |
| --- | --- |
| Firearm | A matching shot recorded within 160 ms supplies a camera ray and suppressor state. The receiver checks approximate head, torso, limb or vehicle volumes. A zone never increases damage. Spread, cover, projectile paths and exact bone poses cannot be reconstructed. |
| Melee | A reported on-foot melee attack uses heading and a short forward sweep. The exact animation and weapon arc are unavailable. |
| Missing trace or vehicle collision | Native damage keeps its observed amount, subject to snapshot, age, range and gameplay checks. This path does not prove a ray intersection. NPC damage retains the guest's local health-loss check. |
| Explosion | The guest plays a host blast with zero damage scale. For a guest request, the host compares past and current exposure using estimated radii of 10 or 16 metres. Detection time approximates detonation. If the host entered late, or only late arrivals among tracked actors are at risk, the mod requests zero damage for the whole replay. |

One explosion has one native damage scale. A mixed group can still take inconsistent damage. A target that already moved away cannot be individually damaged retroactively. Physics, fire and chain reactions remain game-controlled. A shot that never caused observable damage on the copy cannot be recovered.

## Two-player checks

Open **Diagnostics → Network → Combat rewind** on both PCs. Compare counters before and after each check. Repeat with the host and guest reversed, first on a short route and then on a higher-latency connection.

1. Verify that a protocol 10 guest receives a mismatch message. Reconnect two matching builds and wait for both players to appear.
2. With friendly fire enabled on a test save, fire single shots at a stationary partner and a partner moving sideways. Compare health changes, misses and quiet shots. Check the same scenario with friendly fire off. Repeat against a shared NPC and a moving car.
3. Try close melee, a swing facing away and a target backing out of reach. Compare the sweep and native fallback counts.
4. Check one explosion with the host inside the radius, one with the host entering late and one with a moving vehicle nearby. Watch for duplicate damage, missed damage and secondary effects.
5. Repeat around a respawn, seat change, loading screen and reconnect. Check that an old hit never lands on a new character or vehicle.
6. Compare both diagnostic exports. Include build versions, route, ping, which side hosted, the action, observed health changes and any discrepancy. Review files before sharing.

**Validated** counts reports that passed rewind checks. Gameplay rules may still block damage. **Repeats** are expected with redundant delivery. Frequent **expired** reports indicate missing or stale history. **Geometry misses** and **native fallback** help distinguish rejected traces from unavailable traces. The rewind export adds aggregate counts only.
