# Testing the experimental features

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

These are off by default since the core MVP (see [TESTING.md](../TESTING.md)). Turn each one on in the Co-op menu > **Experimental** on both games before its section. Note: the crowd copies stutter on VODKA (each copy holds the game about 0.4 s).

A checklist for one session of about 30 to 45 minutes with a real partner. Most of the mod has only been tried against `bc_coop_bot`, so this is what tells us what works in the game. Go through it in order; each part says what to look for, and the log records the rest.

## Before you start (both players)

1. Install the same build on both PCs: `tools\test.ps1 -Install` (or the release zip). The menu shows the version; both must match.
2. **Save your story in a slot you don't mind losing.** Some steps below call natives nobody has tried in this game build.
3. Run **Run the native self-test** from the menu once, ideally sitting in a police car. Note any **NO**.
4. Connect: one hosts, the other joins (or **Connect → Advanced** for manual NAT punch on both PCs).

Press **Home** (VODKA) or **F8** (Larp) the moment something looks wrong, and say what you saw. It marks both logs.

## 1. The basics in 0.2.1 (10 min)

The only real session so far was on 0.2.0. These are its fixes:

- [ ] Run the **Field test** (host: menu > Field test > Run). Note failed and skipped checks at the end.
- [ ] The host drives fast for a minute with the guest watching: the copy of the car should glide, not jump. (0.2.0 jumped 75 times in a minute.)
- [ ] One of you opens the pause menu or a loading screen for 20 s: the other's stand-in should wait where it is, not vanish and come back.

## 2. The host's world on the guest (5 min)

- [ ] The guest walks near the host: the guest's own street people and cars go, and copies of the host's appear. Shoot one copy: it should react as the host's game decides.
- [ ] The guest walks 400 m away and back: their own street returns, then goes again.
- [ ] Pickups and explosions: see [section 7](#7-pickups-objects-and-explosions).

## 3. A mission with both leads (15 min)

Pick a mission where the story has Jason and Lucia together. On the **host**:

- [ ] Settings > Experimental probes > **Companion PERSCHAR lookup (host)**: **log**.
- [ ] Leave **Story companion** on **watch** (the default).

Then play into the mission. Watch for:

- [ ] The guest gets "*host* started a mission: ..." when it starts.
- [ ] The guest's map gets blips on the host's mission people and cars.
- [ ] When it ends, the guest sees **Mission passed**, **failed** or **ended**. Say out loud which was right.
- [ ] If it goes well, try once more with **Story companion: Take over (drive)**: the guest walks up to the story's ped of their character, within 4 m, and moves. Does the mission react to it (doors, "follow me" lines)?

If the game crashes, that's an answer too: the last line of the host's log names the native.

## 4. The guest's own missions on VODKA (5 min)

On the **guest**: Settings > Experimental probes > **End own missions (guest, VODKA)**: **log**.

- [ ] The guest starts a mission of their own (walk into a mission marker). The log should say `would end your own mission script ...`, and only for real missions.
- [ ] Only if every `would end` line named a real mission: set it to **exit** and repeat. The mission should end on its own. Leave **terminate** for a save you can lose.

## 5. Naming the missions (as you go)

200 scripts now come named from the game's files, and the story missions among them count as missions from their first start. `mod coop missions now` should show names like `introprologue` or `motelwakeup`, not just hex.

- [ ] During a story mission, `missions now` shows **MISSION NOW** with a readable name, and the guest's "*host* started a mission: ..." uses it.
- [ ] Out of missions, near a gang compound or business: `missions now` should say **no mission running** (compounds used to be taken for missions).

On Larp, `mod coop missions now` shows the mission running now and the unknown scripts. Name what you recognise: `mod coop missions name <hex> <name>`, or `mod coop missions tag <hex> mission|ambient`. On VODKA, edit `missions.txt` in the mod's data folder after the session (add `kind=mission name=...` to a line). A well-named list makes sections 3 and 4 much more reliable.

## 6. Bring and catch-up land somewhere safe

- [ ] Each player runs **Self-test** (`mod coop selftest`): the line "safe spot 2 m away found ..." should say **ok**.
- [ ] The host stands against a wall, in a doorway or on stairs and brings the guest: the guest should land on their feet nearby, not in the wall or falling. The guest's log says which spot it used ("the game's safe spot" or "the planned spot ...").

## 7. Pickups, objects and explosions

Explosions are shared by default; objects and pickups are off until you turn them on.

- [ ] The host blows something up (a grenade, or shoot a car's tank) near the guest: the guest should see and hear it, and nobody on the guest's side is hurt by it.
- [ ] Turn objects on (Co-op menu, or `mod coop objects on` on Larp) on both. The host knocks over or moves a prop (a bin, a cone) near the guest: the guest's matching prop should move to the same place.
- [ ] The guest walks over a pickup near the host: the host's log should say the guest took it, and it should go from the host's world.
- [ ] One of you swims and dives: the stand-in should stay with them in the water instead of walking on the bottom. (Fist fights are only logged: the stand-in doesn't swing yet.)

## Afterwards

1. Close the game. Each player runs `tools\test.ps1 -LatestLog` (or `python tools\check_log.py <log>`).
2. Look at **behaviour checks** (the companion, `perschar`, `vodka`, `mission`, `objects` and `moves` lines) and **first answers of natives not yet confirmed**. If the checker says the log ends just before a risky native call, that native crashed the game.
3. Swap logs and merge them: `python tools\merge_logs.py host.log guest.log`.
4. Send both logs and the merged one, with a note on what you saw at each marker.
