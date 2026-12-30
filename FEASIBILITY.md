# Jason + Lucia story co-op on top of SixM: feasibility

> **Historical research.** Bonnie & Clyde supports free roam. Story co-op is outside the project scope. [Start here](README.md).

Source studied: https://github.com/traidy2222/sixm @ `bf80927` (2026-12-13), protocol p11 / build 185+. GPL-3.0-or-later, so a fork must stay GPL.

## 1. What SixM actually is

| Layer | Where | What it does |
|---|---|---|
| Client mod (`sixm.dll`) | `mods/sixm/src/` (~62k lines of Rust) | Runs inside the Larp runner and calls game natives every tick |
| Host shim (`sixm_host.dll`) | `mods/sixm-host/` | Loads the mod and handles updates |
| Network | `crates/larp-net/` | QUIC: a reliable JSON stream plus unreliable datagrams for state, poses and voice |
| Server | `apps/sixm-server/` | Tracks membership, zones, object ownership and clock/weather. Runs Luau **resources** (FiveM-style) |
| Mod API | `crates/larp-mod-api/` | `m.call(native, args)`, `on_tick`, `on_command`, **`on_script_start(filter)`** (can refuse any game script by hash), 6,800 catalogued natives |

The model is that each game simulates its own player. Other players are "puppets": local peds that SixM spawns and steers from the network state (`puppets.rs`, `walk.rs`, `pose.rs`). In free roam, NPCs and traffic are shared through a per-area authority scheme (`npcs.rs`, OneSync-style). Hits on another player's clone go to its owner as an `Impact`.

## 2. What already exists for story mode (important)

SixM **already has a multiplayer story mode**, but it works as "parallel stories", not co-op:

- `story.rs` / `modeswitch.rs`: switches between free roam and story by reloading the last save (`_REQUEST_STORY_RESUME`, hash `STORY000_RESUME`).
- `net.rs:891`: a story-mode client tells the server `sixm:mode = true`. The bundled `chat/server.luau:226-258` puts every story player in **zone 1**, so story players see each other.
- `scene.rs`: during a cutscene, a story player is moved to a private zone (`1000 + id`). This came after two players froze together at a mission-fail cutscene on 2026-12-08.
- In story mode SixM **switches off** clock and weather sync, its own respawn, and NPC/traffic sharing (`combat.rs:515`, `npcs.rs:530`). "sixm leaves the game's world to the story."
- `ride.rs:45-46` already knows the protagonist models: `PROTAG_LUCIA = 0x6b13b6b43f959856` and `PROTAG_JASON = 0xfbf1dae41545b75d`. Puppets keep the sender's exact model, so a Jason player and a Lucia player already show up as each other.

**Today:** two friends can each load their own save, one as Jason and one as Lucia, join the same story server, and drive and fight around together. Each game runs its own missions, though. If you start a mission, your friend sees only your character, not the mission.

## 3. The gap: shared missions

The repo's own world-state doc (`docs/world/03-world-state.md`) says plainly that there is no generic capture or restore of story mission script state. Mission scripts keep private locals that nobody has mapped. So "sync the mission" can't be done directly. It has to be faked through ownership. The most promising design follows.

### Core idea: host-authoritative story, and the guest possesses the companion

GTA VI missions that feature both leads spawn the *other* protagonist as an AI ped. Probable route: the `PERSCHAR` natives `_CREATE_PERSISTENT_CHARACTER` and `_FORCE_SPAWN_PERSCHAR`, which the repo flags as "maybe how the story makes the other protagonist" (IDA only, not live-tested).

1. **Host (say, Jason)** runs the real story save and missions as normal.
2. On the host, the mod finds the AI companion ped (model `PROTAG_LUCIA`). Instead of spawning a separate puppet for the guest, it **steers that story ped from the guest's network state**, using the same machinery `puppets.rs` already uses for remote players. Mission triggers like "Lucia reached the door" or "Lucia is in the car" then fire, because the script's own ped is the one moving.
3. **Guest (Lucia)** runs a "follower" story session:
   - It refuses mission scripts with `on_script_start`, so the guest's game never starts its own missions.
   - It receives the host's mission NPCs, cars and pickups through the existing `npcs.rs`/`objects.rs` sharing, with the host as the authority. That sharing is currently switched off in story mode, so it needs re-enabling for paired players and extending to mission entities.
   - It receives clock and weather from the host, which also exist but are switched off in story mode.
   - It receives a small new "mission HUD" channel: objective text, blips, pass and fail.
4. Damage the guest deals to mission enemies already travels as an `Impact` to the owner, which is the host.

## 4. Tiered plan

| Tier | Result | Effort | Confidence |
|---|---|---|---|
| **0: today** | Both in story mode on one server, one per protagonist save, free-roaming together. Missions stay separate. | None | Works now |
| **1: paired story session** | Server resource pairs two players into a private zone with roles Jason/Lucia. Re-enable host clock/weather and NPC/traffic sharing for the pair. Keep each player's protagonist model, or force it with `SET_PLAYER_MODEL`. Cutscenes isolate only the guest. | Weeks | High: mostly reuses existing systems behind new gates |
| **2: shared missions** | Guest possesses the host's AI companion. Guest blocks mission scripts. Host replicates mission entities, blips, objectives, and pass/fail. | Months, mostly reverse engineering | Medium-low. Depends on (a) finding and steering the companion ped reliably, (b) which script hashes count as missions, (c) shared-entity limits (16 objects per player, 96 NPCs) |
| **3: polish** | Synchronized cutscenes, the story's own character-switch sections, both players' progress saved, voice/dialogue lines, solo-only segments | Open-ended | Low. Some missions may need a "spectate" fallback |

## 5. Main risks and blockers

1. **Native call risks.** The PERSCHAR and `SET_PLAYER_MODEL` paths are IDA-only. The repo records that wrong arguments crash the title, and that Larp turns off a native for the rest of the run after it faults (`modeswitch.rs` notes on `DOES_BLIP_EXIST`).
2. **Story-forced character switches.** When the story hands control from Jason to Lucia, the host's local player becomes Lucia. The roles then have to swap, or the guest has to take over the "player" ped. This needs a handoff protocol.
3. **Mission-script identification.** `on_script_start` gives only a 32-bit name hash, so someone has to build a list of mission versus ambient script hashes.
4. **Solo-designed missions.** Stealth sections, set-piece vehicles and scripted camera sequences assume one controller.
5. **Upstream churn.** SixM ships updates very often (build 185+ and "updates itself"). A fork has to either track upstream or turn off self-update, and must keep protocol compatibility with its own server.
6. **Dependency on Larp.** All of this assumes the Larp runner and its mod API, which are not in this repository.

## 6. Where to start in the code

- `apps/sixm-server/resources/chat/server.luau:226-258`: model a new `coop` resource on this. It would handle pairing, roles, a private zone, and keeping the guest out of scene isolation.
- `mods/sixm/src/story.rs` and `scene.rs`: add a "co-op host / co-op guest" sub-mode next to `story::active`.
- `mods/sixm/src/npcs.rs:530`, `combat.rs:515`, `net.rs:1161`: the story-mode gates to relax for a co-op pair.
- `mods/sixm/src/puppets.rs` (5.4k lines): the ped-steering code to point at the host's companion ped instead of a newly spawned puppet.
- `crates/larp-mod-api/src/lib.rs:464`: `on_script_start`, used to block missions on the guest.
- `crates/larp-mod-api/natives/reference/PERSCHAR.md`: the first natives to live-test.

## Verdict

**Possible, if done in stages.** About half of a Jason/Lucia co-op is already in SixM: networking, puppets with the right models, story-mode zones, NPC authority and hit routing. Tier 1 is very realistic. Truly shared missions (Tier 2) are a real reverse-engineering project. The best bet is to have the guest *possess* the story's own AI companion ped on the host's game, not to sync mission scripts. The first spike should prove that one step on one two-protagonist mission before anything else is built.
