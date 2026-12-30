# World sync: what the host sends, and what each game keeps

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

The rule: **the host's game owns everything dynamic that both players can see or change.** The guest
draws the host's copy and reports what it does to it, and the host decides. Each player owns only
their own ped (and the car they drive). Everything static, cosmetic or private stays local.

The game's own networking is stubbed (see [game-map-notes.md](game-map-notes.md)), so every row below
goes over `coop-net`.

## Who owns what

| Thing | Owner | Why |
|---|---|---|
| Story progress, save, missions | Host | One story. The guest loads the host's save (`savesync.rs`). |
| Clock, date, weather | Host | Both games must show the same sky. |
| Rules (friendly fire, shared wanted, revive, money) | Host | The host chooses (`Rules`). |
| Street peds and traffic near either player | Host | Shared world: a car hit by one player is the same car to the other. |
| Mission peds, cars and their blips | Host | The mission script only runs on the host. |
| Loose objects, pickups | Host | One pickup can be taken only once. |
| Explosions, deaths, damage results | Host | One game decides who got hurt, so nothing counts twice. |
| Police and wanted stars | Host (with shared wanted) | Police are crowd peds. Shared stars follow the rule. |
| The guest's own ped: position, aim, weapon, health | Guest | Input has to feel instant. Sent as `PlayerState`. |
| The car the guest drives | Guest (its driver) | Same reason. Ownership should follow the driver. |
| Static map, buildings, interiors | Neither (same files) | Both games have them already. |
| HUD, camera, phone, menus, settings, audio mix | Each player | Private to one screen. |

## What to send

### Already sent

| Channel | Rate | Content |
|---|---|---|
| `World` | 1/s | hour/minute/second, date, weather blend, rules, save id, crowd on/off |
| `Ents` | every 100 ms (still ones every 500 ms) | per ped/vehicle: id, kind, model, pos, rot, vel, health/body, flags (dead, mission, ragdoll, combat, shooting, engine, siren, police, locked), car+seat, weapon |
| `MissionStart` / `MissionEnd` / `MissionBlips` | on change, blips 1/s | mission script, name, outcome; which mission entities have blips |
| `Scripts` | on change | running script hashes |
| `Props` | 300 ms, experimental (off) | moved/broken objects and pickups (`BROKEN`, `GONE`) |
| `Boom` | once per explosion | type and place; the guest plays it with no damage |
| `Save*` | on save | the host's newest story save, in chunks |

Guest to host: `State` (own ped), `Impact` (a hit on a host copy), `Collect` (asks to take a pickup),
`Hit`, `Revive`, `Payout`.

### Gaps worth closing, most visible first

All seven are built (protocol 9), each behind an experimental switch. Most have run in the game
against the bot, none yet with two real players: [try-next.md](try-next.md) says what is left, and
[testing-world-sync.md](testing-world-sync.md) is the two-player check. Not done: lights,
indicators and horn are applied on the guest but not read on the host (no native found); wind
direction is not sent (no reader); projectiles are sent but not drawn.

1. **The guest's own world changes don't reach the host.** Explosions, grenades and rockets the guest
   causes are not sent (`objects.rs` notes this). Send them as a request, the host plays them for real,
   and the result comes back the usual way.
2. **Host NPC gunfire on the guest.** `Ent` carries `SHOOTING` and the weapon but no target, so a
   copy can't shoot at the right thing. Add an aim point or target id (the player, the stand-in or an
   ent id), like `PlayerState::aim`.
3. **Vehicle detail.** Only the body value is sent. Next: doors open, lights/indicators, burst tyres,
   smashed windows, horn. Small bitfields: put them in `flags` or add a `u16`. Look for the natives
   first.
4. **Projectiles and fires.** Thrown or flying things and burning ground. Neither is listed yet: send
   them once, as events, like `Boom`.
5. **Weather detail.** Rain level and wind speed (`GET_RAIN_LEVEL`, `GET_WIND_SPEED`, `SET_RAIN`,
   `SET_WIND_SPEED`) if the blend alone doesn't carry them. Add them to `WorldState`, 1/s.
6. **Doors and gates**, mainly mission ones: open/locked state, on change.
7. **Ped animation state.** Only flags today. If copies look wrong (sitting, phoning, cowering), send a
   small task/scenario code, not bones.

Each new field goes in with the protocol's usual checks: `is_sane` bounds, `#[serde(default)]` so older
builds still parse, and short names on anything sent many times per packet.

## What to leave local

| Thing | Why it stays local |
|---|---|
| Map, buildings, interiors, static props that never moved | Same files on both sides. Only send changes (already how `Props` works). |
| Particles, decals, blood, bullet holes, skid marks, shell casings, debris chunks | Cosmetic, costly, short-lived. The guest's game makes its own from the events it plays (`Boom`, hits). |
| Ragdoll bone poses, cloth, hair, foliage sway, water | Physics detail. Send the `RAGDOLL` flag and let the guest's physics run. |
| Motion between snapshots | The guest moves copies with `vel`. The host only corrects. |
| Ambient animals, birds, fish | Not gameplay. Revisit if one matters to a mission. |
| Car paint and street ped clothes | No setter found (parked; see game-map-notes). Model only. |
| Radio station, ambient audio, music | Each player's own. Maybe later: share the station when both are in one car. |
| HUD, map zoom, camera, phone, menus, subtitles, settings | Private UI. |
| The world far from both players | Neither game simulates it. |

## Open questions

- **Far apart.** The host only simulates the streets around its own player. Around the guest's
  stand-in it may only stream a little. The guest's own population runs outside the 250 m bubble
  today. Choose: keep that (cheap; the world differs far away), or keep the players tethered, or have
  the guest own its own neighbourhood while they're apart.
- **Who owns a car two players share?** The driver, by the table above. Handing it over when the
  driver changes needs a message of its own.
- **Bandwidth.** `Ents` is JSON with short names, split into packets of at most 1200 bytes
  (`MAX_PACKET`), up to 128 ents a round (`MAX_ENTS`), 10 rounds a second. Fine on a LAN. If it isn't
  fine over the internet, send deltas or quantised numbers before cutting content.
