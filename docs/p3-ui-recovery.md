# P3 UI and link recovery

From RC2 the footer shows the package version and protocol together. The styled ViceHook overlay uses its existing art. Text panels on other loaders may look different. [Installation and key bindings](install.md)

## Entry points

Open with F1 on VODKA, F6 on WingVIn or F7 on Larp. Custom key bindings still apply.

- Connect offers hosting, joining by address, session codes and recent hosts. Advanced contains NAT punch. A waiting host can see the LAN address.
- Customization contains the display name, Auto / Jason / Lucia setting and partner HUD switch. Names take effect on the next join. Character selection sets the co-op role and does not replace the local story protagonist.
- Session rules shows host rules to guests. Time and weather follow the local preference. Ordinary earnings and P2 fence payments use different rules.
- Partner actions contains travel and the regular co-op features.
- Diagnostics shows live link health, recovery and warning counters, replica position error, network details and world capabilities. Mark a bug before saving a snapshot for later log review.
- Advanced contains weapon overrides, commands, experimental features, settings and controls, player reset and testing tools.

## What to look for

On ViceHook, the projected partner name, ping, distance and health bar are limited to 120 m and disappear when the player sample is over one second old, off screen, outside the screen margins, out of sight or in a scene. Map and waypoint tracking remain independent of this distance limit. The health bar uses the reported health fraction. The estimated head position uses a fixed vertical offset, so vehicles and unusual animations need checking. Larp retains its panel fallback. Contextual hints and loot use the lower center on ViceHook.

The monitor samples at most four times per second. It warns after two seconds of stale player state or three seconds of packet silence. Missing first state and missing replica use eight seconds of observation. A replica gap over 12 m on foot or 45 m in a vehicle must persist for two seconds. These initial thresholds can produce false positives. The monitor does not compare police, inventory or every world entity. Recovery counts indicate live player snapshots resumed after a tracked disconnection. They do not certify a full world match.

After six seconds without packets a guest refreshes the handshake every five seconds until the host responds or the normal timeout applies. ViceHook keeps its 120-second loading allowance and existing bounded reconnect window. A normal leave, refusal or closed session is not an automatic rejoin. Recovery uses fresh snapshots. Queued actions, old wallet and pursuit readings, pending loot batches, object histories and partial transfers are not restored after peer loss. A held replica is eligible for reuse only for a matching display name. This is a convenience check, not identity verification.

## Reading the link in v0.4.0

Open Connect for the live link label. Diagnostics → Network shows more detail. The label is local to each PC. Compare both sides when only one player sees a problem.

- **High latency** means average round trip is at least 150 ms. A distant partner can still have a steady connection. **Unstable** means recent state gaps reached 5% or round-trip variation reached 50 ms. These labels do not change the send rate or disconnect anyone.
- **Measuring** needs a ping reply and at least ten movement intervals. Recent gaps cover the last 32 accepted intervals. Session gaps cover the entire run. These estimates include reordering. Older versions also numbered actions alongside movement, inflating their apparent gaps. Use matching builds when comparing results.
- **Delayed state** starts at 750 ms. **State stalled** starts at two seconds with no fresh movement. **No packets** means three seconds without peer traffic. A load or pause can cause either. **No recent pong** means a previous latency measurement expired after five seconds.
- **Last state gap** measures time between valid player updates across a stall. **Last rejoin** measures time from detecting a lost or replaced peer until a successful handshake. This excludes the wait before timeout. A handshake does not establish identity or confirm world synchronization.
- Resuming gameplay requires two distinct fresh updates observed by the game. The host schedules current world rules and weather, and nearby peers refresh the crowd and site state when enabled. A cooldown can defer the roster refresh. The live recovery counter covers monitored interruptions that return to fresh player state, including distant partners.

### Additional connection checks

1. While standing together, trigger several actions between movement updates. Check that actions alone do not raise the gap count. Repeat while driving and watch both PCs.
2. Briefly interrupt traffic for 3–5 seconds. Resume without leaving. Check that both PCs retain one replica, discard old gunfire and recover the vehicle and outfit. Repeat twice inside the roster cooldown.
3. Compare a loading screen with total traffic loss. Check the ages, handshake count and live recovery count separately. Cancel a retry, then deliberately leave a connected session and verify that neither starts a new join.
4. Repeat with host and guest reversed. Keep separate records for LAN, Radmin VPN and direct internet tests.

## One integrated test pass

1. Check each page with keyboard and controller. Verify that version and protocol appear together once in regular menus and while entering an address. Verify long names and addresses, guest read-only rules, LAN hosting, direct join, custom roles and back navigation. Check 16:9 and ultrawide layouts if available.
2. Compare the tag near, behind cover, at 120 m and beyond. Check map tracking, driving, low health, downed, dead, revive, loot and wanted prompts. Check that game subtitles and notifications remain readable.
3. Interrupt the link briefly. Compare packet age and state age, tag disappearance and live recovery. Repeat during a load. Check for duplicate shots, irreversible freezes, phantom pickups or unexpected money.
4. Test a longer outage through the runner timeout. Check replacement of a different partner, fresh session rules, vehicle release and clean world resynchronization. Verify an intentional disconnect stays disconnected.
5. Record a bug mark and a snapshot on each PC during an issue. Compare the sync lines and position error with the actual on-screen discrepancy. Use separate saves and leave experimental controls off for the first pass.
