# Stage 2.6 U6 | Vehicle customization

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

Development source for the next build. The Stage 2.5 ZIP predates these changes. Back up saves before testing and connect only to a trusted peer. The driver shares plate text as part of compatible vehicle synchronization. The outfit and parts preference controls the separate equipment snapshots.

## What the implementation does

- U6.0. The wardrobe, parts and plate providers share one image search on the script thread. Each checks its own required functions. Built-in support targets Windows x64 game build 1794606036 (1.0.2.1). The optional ViceHook ASI path remains available.
- U6.1 and U6.2. Read validated driver text and retry assignment on a new replica every 50 ms for up to 950 ms from discovery. A built-in write requires a matching owner, alignment, writable memory and an empty field. B&C leaves existing text alone. Plate generation may finish before the replica is discovered or the first packet arrives.
- U6.3. Read a settled vehicle list. Wait through pending game edits. Reject missing, empty or oversized records. Protocol 11 carries at most 192 distinct part IDs per snapshot. Recheck the driver on entry or a vehicle change.
- U6.4. Inspect the active local modification kit, including its direct and grouped items. Check the kit flags and independent installation flag before passing an ID to the game. During reconciliation, validate up to 96 entries per pass and cache allowed IDs by vehicle and kit. A manual solo inspection checks the full bounded list. No external catalogue download, packaged game data or separate vicerpf process is needed.
- U6.5 to U6.7. Apply one edit at a time using the game's existing add and remove commands. Wait for readback, with a 1.5 second verification deadline checked on eligible settled snapshots. Only confirmed additions can be removed. Do not remove an obsolete part until all requested replacements are present. Drop ownership and pending edits on replica identity changes. Retry twice per audit cycle and recheck after 15 seconds.
- The target must be the partner's matching model and vehicle instance. Both velocity samples must be at or below 0.5 m/s. The local player, parked personal vehicle and unrelated occupants are excluded. Leave the partner's car and have them stop if an update is pending.

## Boundaries

This copies eligible changes on the driven replica. It does not transfer ownership, write a garage save, guarantee a parked copy, or reproduce an entire collection of personal vehicles. The game can expand presets into individual parts that its own install command refuses. Layered paint, tint, neon, trim and custom kits may differ. B&C skips unconfirmed items and leaves global catalogue flags untouched. A failed or incomplete kit lookup can delay edits. A successful network test establishes neither visual parity nor safe in-game timing. Direct engine calls and the plate write are build-specific and carry crash risk.

## U6.8 acceptance

1. In solo free roam open Diagnostics > Customization. Record Parts provider and Plate provider, then use Check local look and car in the driver seat. The fraction counts installed IDs also listed as independently eligible by this kit. A low count can indicate preset layers. Only plate readability is displayed.
2. On two PCs using matching builds compare a stock car and a modified one, then two cars of the same model. Check that driver plates change on fresh replicas and passenger plates never take over.
3. Test stationary changes, moving cars, a passenger swap, exits, re-entry, distance recovery, disconnect and a new session. Check local cars and saved customization remain untouched. Record confirmed changes, failed edits, skipped kit items and pending state. Compare frame times during the first kit read and after convergence.
4. Repeat with host and guest reversed, then across WingVIn, VODKA, Larp and an optional compatible ASI peer. Verify unknown builds keep unrelated capabilities active.
5. Automated tests use synthetic vehicle records and offline BC_COOP_IMAGE checks plus local UDP. Report actual loader, native, plate timing and visual results separately.
