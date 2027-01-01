# Bonnie & Clyde changelog

## v0.4.5 RC1 · Protocol 11

[RC1 downloads](https://github.com/Rssln-0o0/bonnie_clyde/releases/tag/rc-0.4.5-1) · [Install and update](docs/install.md) · [Community playtest](docs/p5-v045.md)

Upgrade both PCs together. This release shares protocol 11 with v0.4.0 RC2 and revises door handling.

### Passenger entry and vehicles

- **Ride as passenger** checks the original driver, vehicle and requested seat. Confirmation requires distinct updates. A timeout cancels entry without forcing placement. **Request driver swap** remains a separate action that requires approval.
- The ride hint shows your actual key, follows interface scale and theme, and gives brief confirmation or a cancellation reason. Boarding suppresses repeat requests. Normal exit controls remain available.
- Vehicle corrections pause during instability and wait for three distinct safe observations before resuming. Ownership checks, delayed provisional copies and protection for occupied vehicles aim to reduce duplicates, forced reseating and replacement during handoffs.
- Eligible parts can be checked again after a passenger exits. Matching models, supported upgrades, plates and paint are separate concerns. Paint and layered finishes can still differ.
- Driving prediction backs off when motion disagrees with incoming samples. Stale driver updates trigger a hold and passenger feedback. Focus mode and map interruptions can still pause local simulation or cause visible corrections.

### Movement and nearby activities

- On-foot replicas adapt gait and catch-up to distance, freshness and forward progress. Sprinting gets a bounded recovery window. Stops, turns, obstructions and stale samples limit prediction.
- Nearby guests can propose an observed unlock for a known locked door. The host checks identity, proximity and current lock state, then reads the result back. Explicit unlocks, relocking and cleanup receive separate handling. Ambiguous and mission-controlled targets are excluded.
- Door discovery and polling are spread across frames. Repeated scans and routine logging are reduced, with counters for scan cost and retries.
- Nearby and recently hit NPCs receive priority within the existing budgets. Health changes and repeated fatal events are handled separately. Broken and looted object states now have independent retry and verification budgets.

### Performance and troubleshooting

- Previous crash-history inspection reads bounded chunks and stops at the newest matching record. Session teardown cancels pending work. Timing reports separate initialization, idle callbacks, setup, polling, replica work and teardown from gaps between callbacks.
- **Paired diagnostics** is optional and off by default. Enable it on both PCs under **Diagnostics → Recovery and feedback**. Have one person press the configured mark key at each checkpoint. Save local diagnostics on both sides before leaving. The capture adds totals and the last 64 relative events for seating, authority, recovery, corrections, parts, doors and encounters. There is no automatic upload.
- The offline comparison tool reads both timelines, compares normalized movement rates and flags incomplete alignment. Matching markers cannot prove that two reports belong to the same run.

See the [release notes](RELEASE.md) for limitations and reporting instructions.

---

[v0.4.0 RC2 downloads](https://github.com/Rssln-0o0/bonnie_clyde/releases/tag/rc-0.4.0-2) · [Installation and migration](docs/install.md) · [Earlier releases](https://github.com/Rssln-0o0/bonnie_clyde/releases)

## v0.4.0 RC2 · Protocol 11

Changes since v0.3.0 (protocol 10).

### Playing over long distances

RC2 can smooth uneven movement, limit how far a car keeps moving on old information and check a delayed hit against a recent position. **It cannot shorten the network route or guarantee lower ping.** These changes apply to ordinary direct connections and Radmin VPN. There is no new service to configure.

- **Automatic network profiles.** The mod uses five delay profiles. Several readings must agree before the profile changes.
- **Stable connections and unstable connections behave differently.** A steady high ping alone doesn't slow background updates. The mod also checks variation in arrival times, missing updates and how old the latest state is. It waits for sustained improvement before relaxing those limits.
- **Smoother movement.** The mod keeps up to 12 recent updates for your partner and their occupied vehicle. When updates arrive unevenly, it adjusts how far behind to draw motion and blends positions, directions and vehicle rotation. Actions and gameplay decisions still use the newest state.
- **Prediction with limits.** Short gaps can use recent motion to estimate where a player or car should be. Stops, reversals, large jumps, vehicle entry and seat changes break continuous motion. Old movement history is cleared after interruptions so the previous drive doesn't carry into a new scene.
- **Adaptive traffic.** Under network pressure outside combat, door broadcasts can run 50% farther apart and crowd broadcasts 25% farther apart when travelling slowly. Discovery and cleanup keep separate schedules. When the event queue fills, session changes, damage, loot and payments take priority over replaceable updates.

### Connection recovery and game stalls

- Standalone VODKA, WingVIn and Larp can receive UDP traffic between game frames. The dedicated and universal **ViceHook ASI** paths keep frame-based polling so the plugin can unload safely. Game actions and new world snapshots still require game frames.
- After a long frame gap, the mod drains old traffic and waits for a fresh update before resuming movement. It discards stale combat events while retaining queued payment events. A connected socket alone no longer means the partner's state is current.
- The transport groups redundant snapshot requests, bounds queued movement history and wakes the receiving worker on shutdown. A suspended game process can still time out.

### Combat and protocol 11

- **Update both PCs together.** Protocol 10 clients from v0.3.0 cannot join protocol 11 sessions, including over a VPN. The test bot also needs the matching protocol.
- Firearms use a recent shot direction and suppressor state when available. Melee uses a short forward sweep. Explosion checks compare past and current exposure to reduce damage to players who arrived after a blast.
- The receiver checks stored positions without moving live characters. It keeps up to 24 player samples and 12 per tracked entity, rejects history older than 750 ms and limits forward estimates to 180 ms. Death, character changes and other discontinuities can invalidate a hit.
- Combat reports carry session and event identifiers. Each report is sent three times and a 128-event window filters repeats. The victim checks player damage. The host checks shared NPC and vehicle impacts.
- Hit volumes are approximate. Missing traces can fall back to observed game damage with additional checks. A shot the game never registered cannot be recovered. All copies of an event can still be lost. A replayed explosion has one damage scale for the group. [Combat details and test cases](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/docs/p3-combat.md)

### Launchers, appearance and vehicles

- Existing VODKA + ViceHook users can keep the ASI installation. The universal package adds standalone VODKA and native WingVIn loading alongside Larp and ViceHook support. WingVIn includes the DLL, launcher manifest and icon. Enable only one copy.
- WingVIn checks required game functions before hosting. Qualified names and verified aliases fix an early issue where valid functions appeared missing and blocked hosting. The adapters share one menu model while retaining their own rendering and input paths.
- Both PCs compare support for clothing, vehicle parts and plates. Compatible standalone builds can use built-in providers. The ViceHook path continues to use available ViceHook functions. Unsupported game builds or individual items can limit what appears.
- Wearable sync supports up to 64 unique items. It checks the remote character, loads items one at a time, verifies changes and retries failed edits. Pending work stops when the character changes, state goes stale or the session ends. Full hair, tattoo and outfit parity remains unconfirmed.
- Vehicle sync checks the model, vehicle instance and compatible modification kit. It supports up to 192 distinct part IDs per snapshot, applies one change at a time and verifies the result. It only removes parts it previously confirmed adding. Stop the car and have the local passenger step out if customization is pending. Existing plate text is preserved. This copies supported changes to the driven replica. Garage ownership stays local. Paint layers and custom kits can differ. Build-specific game calls can crash the game, so back up saves first.

### Menu, diagnostics and testing

- Look for **`v0.4.0-rc.2 | Protocol 11`** in the menu and text editor. The ViceHook key picker retains its original choices and saved bindings when using the universal package.
- Schema 3 reports group session duration into ranges and label estimates separately from measured counters. Local reports separate reconnects from sync repairs and network delay from frame stalls, queued updates and send timing. They include latency percentiles, profile changes, movement corrections and combat validation counts. Export remains available after an ordinary disconnect and with continuous logging disabled.
- The source includes a local comparison tool for reviewed host and guest reports, a [two-player test matrix](https://github.com/Rssln-0o0/bonnie_clyde/blob/main/docs/p8-validation.md), repeated UDP connect and leave tests, and mock loader checks. The network replay covers 15, 30 and 60 FPS, 20–320 ms RTT, up to 80 ms jitter and up to 5% simulated loss.
- Automated checks cover 593 workspace tests and 471 universal tests with overlapping coverage. Both binaries also passed 40 combined mock ViceHook reload cycles. One extended UDP test stalled during development. Instrumented repeats at 20 and 90 seconds passed. The cause remains unknown. Live long-distance performance, mixed-loader gameplay and extended sessions still need player reports.

[Compare the full source changes](https://github.com/Rssln-0o0/bonnie_clyde/compare/latest...rc-0.4.0-2)
