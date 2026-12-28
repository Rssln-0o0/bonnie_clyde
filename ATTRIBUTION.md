# Attribution

Bonnie & Clyde is an independent continuation of [Wanted Together (gta6coop)](https://github.com/TalonEye/gta6coop) by **TalonEye** and contributors. The imported source is based on [c42d524](https://github.com/TalonEye/gta6coop/commit/c42d524). The original project supplied the network transport, player replication, runner adapters, tools and initial world synchronization. Bonnie & Clyde changes free roam, weapons, shared encounters, loot tracking, recovery, diagnostics and the interface. See [the original README](https://github.com/TalonEye/gta6coop/blob/c42d524/README.md) for historical context.

Bonnie & Clyde is licensed GPL-3.0-or-later (see [LICENSE](LICENSE)), because it is built from GPL-3.0-or-later code:

| Here | From | Licence |
|---|---|---|
| `vendor/larp-mod-api/` (adapted to support per-mod notification preferences and an optional menu footer) | [SixM](https://github.com/traidy2222/sixm) `crates/larp-mod-api` @ `bf80927` | GPL-3.0-or-later |
| `vendor/larp-mod-api` native names and signatures (`src/natives.rs`, `src/script.rs`, `src/catalog.rs`) | the community GTAVI-Native-Database by RAGEngineer & Contributors, via SixM | MIT ([NATIVES-LICENSE](vendor/larp-mod-api/NATIVES-LICENSE)) |
| `mods/bc_coop/src/world.rs` (ported, trimmed) | SixM `mods/sixm/src/world.rs`, which includes code from [GotTwoApples](https://github.com/TideOPL/GotTwoApples) by TideOPL | GPL-3.0-or-later |
| The approach in `partner.rs`, `sync.rs` and `crates/coop-net` (own code, after SixM's design) | SixM `puppets.rs`, `walk.rs`, `scene.rs`, `combat.rs`, `crates/larp-net` | GPL-3.0-or-later |
| Protagonist model hashes | SixM `mods/sixm/src/ride.rs` | GPL-3.0-or-later |

Bonnie & Clyde is independent. It is not affiliated with SixM, Rockstar Games, Take-Two Interactive or FiveM.
