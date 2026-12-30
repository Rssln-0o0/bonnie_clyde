# Attribution

Bonnie & Clyde is an independent continuation of [Wanted Together (gta6coop)](https://github.com/TalonEye/gta6coop) by **TalonEye** and contributors. The imported source is based on [c42d524](https://github.com/TalonEye/gta6coop/commit/c42d524). The original project supplied the network transport, player replication, runner adapters, tools and initial world synchronization. Bonnie & Clyde changes free roam, weapons, shared encounters, loot tracking, recovery, diagnostics and the interface. See [the original README](https://github.com/TalonEye/gta6coop/blob/c42d524/README.md) for historical context.

Bonnie & Clyde is licensed GPL-3.0-or-later (see [LICENSE](LICENSE)), because it is built from GPL-3.0-or-later code:

| Here | From | Licence |
|---|---|---|
| `vendor/larp-mod-api/` (adapted to support per-mod notification preferences and an optional menu footer) | [SixM](https://github.com/traidy2222/sixm) `crates/larp-mod-api` @ `bf80927` | GPL-3.0-or-later |
| `vendor/larp-mod-api` native names and signatures (`src/natives.rs`, `src/script.rs`, `src/catalog.rs`) | the community GTAVI-Native-Database by RAGEngineer & Contributors, via SixM | MIT (`NATIVES-LICENSE` in the ZIP root or under `vendor/larp-mod-api/` in source) |
| `mods/bc_coop/src/world.rs` (ported, trimmed) | SixM `mods/sixm/src/world.rs`, which includes code from [GotTwoApples](https://github.com/TideOPL/GotTwoApples) by TideOPL | GPL-3.0-or-later |
| The approach in `partner.rs`, `sync.rs` and `crates/coop-net` (own code, after SixM's design) | SixM `puppets.rs`, `walk.rs`, `scene.rs`, `combat.rs`, `crates/larp-net` | GPL-3.0-or-later |
| Protagonist model hashes | SixM `mods/sixm/src/ride.rs` | GPL-3.0-or-later |

Bonnie & Clyde is independent. It is not affiliated with SixM, Rockstar Games, Take-Two Interactive or FiveM.

## Universal runtime

The Windows standalone host, rasterizer and controller support in mods/bc_coop/src/standalone/ and raster.rs are adapted from [TalonEye's Wanted Together](https://github.com/TalonEye/Wanted-Together/tree/0dc97ba74b3c393f48e114b1d86dbc768cbbe5f9/mods/gta6coop/src) under GPL-3.0-or-later. Changes include process selection, removal of phone integration, settings paths, UI themes, scaling and partner indicators. The source font glyphs are DejaVu Sans under the Bitstream Vera license with public domain DejaVu changes. See FONT-LICENSE.

The WingVIn SDK comes from [WingVIn 0.1.21](https://git.gtahub.st/wingvindev/WingVIn/commit/602a0a24fba9b6c0b42326d4a5790169b5b941bc). Its SDK notice accompanies the binary. The temporary collection check follows the Villain Wear coll_dress.rs and probe_logic/compose.rs approach in the same source tree, including the Modmee collection work credited there. The standalone host draws on ViceHook's design. Upstream attribution follows.



Stage 2.6 adapts the wearable item reader, key construction, streaming calls, equip operation and item removal from [ViceHook peddress.cpp](https://github.com/0x000NULL/vicehook/blob/8de01f3c933bd9bdb179465f076e1ee5cbd1f630/src/peddress.cpp) and [patterns.cpp](https://github.com/0x000NULL/vicehook/blob/8de01f3c933bd9bdb179465f076e1ee5cbd1f630/src/patterns.cpp), copyright (c) 2026 Ethan Aldrich. The Rust adaptation in wardrobe.rs and wardrobe/engine.rs uses B&C's script callbacks and bounded asynchronous verification. The MIT terms below apply to the adapted portions. The [original license](https://github.com/0x000NULL/vicehook/blob/8de01f3c933bd9bdb179465f076e1ee5cbd1f630/LICENSE) accompanies the source via these notices.

Stage 2.6 U6 adapts vehicle record access and plate ownership checks from [ViceHook vehparts.cpp](https://github.com/0x000NULL/vicehook/blob/8de01f3c933bd9bdb179465f076e1ee5cbd1f630/src/vehparts.cpp) and [platemod.cpp](https://github.com/0x000NULL/vicehook/blob/8de01f3c933bd9bdb179465f076e1ee5cbd1f630/src/platemod.cpp), copyright (c) 2026 Ethan Aldrich, under the MIT terms below. The built-in Rust implementation checks the local vehicle kit, uses the host's native interface for part edits and only attempts plate assignment during replica startup.

> MIT License
>
> Copyright (c) 2026 Ethan Aldrich (ViceHook, vicerpf)
>
> Copyright (c) 2026 letilav0 (VISE)
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

Wanted Together is independent. It is not affiliated with SixM, Rockstar Games, Take-Two Interactive or FiveM.
