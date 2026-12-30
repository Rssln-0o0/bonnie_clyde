# Bonnie & Clyde W2 private test

> **Developer archive.** For regular play use the [current installation guide](../../docs/install.md). Keep probes and old test plugins disabled when running a candidate.

Use disposable saves and a trusted peer. Both archives are development builds.
Compare BUILD.txt before connecting. Install one loader package per player.
Use F6 on WingVIn, F1 on ViceHook or F7 on Larp. The ASI archive contains the plugin only.
WingVIn does not transfer saves, custom outfits, upgrade lists or plate text.
Record each observation on both PCs. A successful connection alone does not verify gameplay.

On 0.1.21 W1 passed a solo hosting cycle. W2 adds entity type checks before seating and cleanup. Look for 37/37 required natives and an optional channel mask of 0x0000. A nonzero mask limits specific features. See Diagnostics > WingVIn runtime and the plugin log. Preferences remain intact.

1. Keep the existing package folder name and back up its settings before updating. Verify F6 and the version footer. Change theme and scale, restart and verify persistence. Confirm the launcher kept the same enablement and data directory.
2. In free roam host, leave and host again. Try keyboard, controller and Alt+Tab while editing a field. Confirm the menu survives focus loss and control returns after closing. Check a short recording with game and display capture separately. Recording depends on the capture path.
3. Test WingVIn with WingVIn, then WingVIn with ASI in both host directions. Use the same paired build. Check both compatibility reports, roles, visible characters, distance, health and ping. Verify outfit sync stays unavailable with WingVIn.
4. Switch drivers, try a passenger seat and a parked personal car. Check doors, engine, exit, long-distance reunion, resync and cleanup without deleting occupied cars.
5. Compare suppressed shots, wanted state, NPC reactions, a raid, pickups, nearby doors and weather on both screens. Verify story detection pauses sync and return to free roam restores it. Disconnect, reconnect and check for stale replicas.
6. Keep full logs private. Record which loader hosted, enabled channels and observed results. No automatic save transfer. Do not use valuable saves for testing.\n