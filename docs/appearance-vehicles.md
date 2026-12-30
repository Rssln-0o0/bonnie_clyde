# Outfits and personal vehicles

Use the same v0.4.0 package on both PCs. Check **Advanced → Synchronization** for the available outfit and vehicle options. Keep **Partner vehicles** enabled for car changes. Saved settings take precedence. Meet nearby on foot for clothes or have the owner drive for vehicle changes.

**What to expect.** The two PCs negotiate which options they both support. ViceHook uses its own exports. Other runtimes can use the built-in providers on a recognized game image. Hair and accessories depend on available item keys. Tattoos, makeup, paint presets and tint may differ. Plate text can be shared with a compatible partner while car sync is active.

If the other player has the default outfit, check **Diagnostics → Session compatibility** first. Try **Diagnostics → Recovery and feedback → Resync tools → Resync outfits and parts**. Check that both players support the feature before changing settings. [More recovery options](guide.md#recover-sync-without-leaving)

## Two-player checks on backup saves

1. Start with the option off. Record frame times offline, while hosting alone and while connected on the same route. Enable it on just one PC and confirm both replicas remain visible. Then enable it on both and verify **Diagnostics → World sync → Outfits** reads **Negotiated**. Check stability during the first outfit load and after leaving.
2. Join as Jason and Lucia wearing distinct outfits. Check both views, then change a top, hat and hairstyle. Remove the hat. Record missing and extra pieces separately. Repeat with roles reversed.
3. Drive two cars of the same model with different plates, paint and wheels. Park side by side, swap cars, change an upgrade, then take it off. Check that nearby traffic and each player's own saved car remain untouched.
4. Ride as a passenger during a fast chase. Swap drivers, exit and re-enter. Compare seats, motion, engine, doors, siren and damage. Confirm the passenger never takes control unintentionally.
5. Stop and leave the car. Check the existing copy stays on a short stop, is reused on re-entry and retires after 90 seconds or 80 metres. Test taking the wheel locally before expiry. Check for duplicate traffic or a locked driver seat.
6. Disconnect during an outfit change, reconnect, respawn and switch protagonists. Check that stale parts never appear on another vehicle or character. Disable Partner vehicles and then the appearance option on one PC. Check that new edits stop.
7. Compare both session dumps. The appearance line counts requests, accepted part changes and failed part attempts. A request alone does not establish that the asset rendered. Include both logs, the build versions and a screenshot of each view in a report.

## Animation and overhead HUD checks

- Walk, sprint, turn sharply and stop next to a landmark. Compare both screens for overshoot, repeated foot shuffling and late pace changes. Repeat while aiming.
- Enter each side of a parked car, cancel halfway, re-enter and try the passenger seat while your partner is driving. Check that an occupied seat remains occupied and the car does not move during an unconfirmed entry.
- Switch host and guest. Compare the overhead ping to the averaged session reading. Check a long name, low health, a downed partner, blocked line of sight and the 120 m cutoff.

## Implementation limits

The sender checks supported items every two seconds and sends changed snapshots with periodic refreshes. Each datagram holds at most 64 clothing keys or 192 parts. Oversized inventories are skipped. Failed edits have a two-attempt budget per item before a later audit. The wardrobe runs on an additional ViceHook script fiber. Pending jobs are cancellable, but a game call already loading an item can finish after the target disappears.

The mod only tries to remove additions it tracked. Default pieces, unavailable assets and late plates can differ. A parked replica requires a previously seen driver and vehicle. Cars are tracked by session-local identity, not persistent ownership. Parked movement, garage contents and purchases are outside this test.
