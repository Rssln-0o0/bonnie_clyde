# P3 UI and link recovery

Source review only. No integrated build or game session has verified this pass.

## Entry points

Open F1 on ViceHook, F7 on Larp, or the existing phone app when enabled. Custom key bindings still apply.

- Connect contains the mode, session code, host, last address, manual join, NAT punch and disconnect actions. A waiting host can see the LAN address.
- Customization contains the display name, Auto / Jason / Lucia setting and partner HUD switch. Names take effect on the next join. Character selection sets the co-op role and does not replace the local story protagonist.
- Session rules shows host rules to guests. Time and weather follow the local preference. Ordinary earnings and P2 fence payments use different rules.
- Partner actions contains travel and the regular co-op features.
- Diagnostics shows live link health, recovery and warning counters, replica position error, network details and world capabilities. Mark a bug before saving a snapshot for later log review.
- Advanced contains weapon overrides, commands, experimental features, settings and controls, player reset and testing tools.

## What to look for

On ViceHook, the projected partner name, distance and health bar are limited to 120 m and disappear when the player sample is over one second old, off screen, outside the screen margins, out of sight or in a scene. Map and waypoint tracking remain independent of this distance limit. The health bar uses the reported health fraction. The estimated head position uses a fixed vertical offset, so vehicles and unusual animations need checking. Larp retains its panel fallback. Contextual hints and loot use the lower center on ViceHook.

The monitor samples at most four times per second. It warns after two seconds of stale player state or three seconds of packet silence. Missing first state and missing replica use eight seconds of observation. A replica gap over 12 m on foot or 45 m in a vehicle must persist for two seconds. These initial thresholds can produce false positives. The monitor does not compare police, inventory or every world entity. Recovery counts indicate live player snapshots resumed after a tracked disconnection. They do not certify a full world match.

After six seconds without packets a guest refreshes the handshake every five seconds until the host responds or the normal timeout applies. ViceHook keeps its 120-second loading allowance and existing bounded reconnect window. A normal leave, refusal or closed session is not an automatic rejoin. Recovery uses fresh snapshots. Queued actions, old wallet and pursuit readings, pending loot batches, object histories and partial transfers are not restored after peer loss. A held replica is eligible for reuse only for a matching display name. This is a convenience check, not identity verification.

## One integrated test pass

1. Check each page with keyboard and controller. Verify long names and addresses, guest read-only rules, LAN hosting, direct join, custom role and phone back navigation. Check 16:9 and ultrawide layouts if available.
2. Compare the tag near, behind cover, at 120 m and beyond. Check map tracking, driving, low health, downed, dead, revive, loot and wanted prompts. Check that game subtitles and notifications remain readable.
3. Interrupt the link briefly. Compare packet age and state age, tag disappearance and live recovery. Repeat during a load. Check for duplicate shots, irreversible freezes, phantom pickups or unexpected money.
4. Test a longer outage through the runner timeout. Check replacement of a different partner, fresh session rules, vehicle release and clean world resynchronization. Verify an intentional disconnect stays disconnected.
5. Record a bug mark and a snapshot on each PC during an issue. Compare the sync lines and position error with the actual on-screen discrepancy. Use separate saves and leave experimental controls off for the first pass.
