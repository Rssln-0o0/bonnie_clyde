# Testing world sync with a real partner (about 45 minutes)

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

This checks protocol 9, everything in [world-sync.md](world-sync.md): the guest's explosions and fires
going to the host, the host's fires, NPC aim and shots, car doors/tyres/windows, ped tasks, rain and
wind, and doors. Much of it has
run in the game against the bot (23 December 2026, see [try-next.md](try-next.md)), none of it yet
with two real players, so this session is the first check of that. A part that gets nonsense answers switches
itself off and says so in the log. That is a result too: write it down.

The host is **H**, the guest is **G**.

## Before you start (both)

1. **Back up your story save** in a slot you don't mind losing. Steps below call natives nobody has
   tried in this build, and the owned-explosion call is new.
2. Install the same build on both PCs: `tools\test.ps1 -Install` (or the release zip). The menu's top
   lines show the version, and both must match. Protocol 9 refuses an older build, and the notice
   says so.
3. Both: set the log to debug in the console: `mod coop log level debug`.
4. On the same Wi-Fi, H chooses **Host a session → Address to share**. G selects **Join a friend** and enters the full Wi-Fi address. If joining fails, use [connection troubleshooting](guide.md#connection-troubleshooting).
5. Both: Co-op menu > **Experimental**, switch on:
   - **Share the street (the host's people and traffic)**
   - **Share explosions (the host's)**
   - **Share fires and projectiles (experimental)**
   - **Share doors and gates (experimental)**

   G waits for `warm-up 4/4` in its log before the street checks.
6. The moment something looks wrong, press **Home** (VODKA) or **F8** (Larp) and say out loud what you
   saw. It marks both logs at that moment.

If the game crashes, write down which step you were on, and send the log from the crashed PC before
anything else.

## 1. Rain and wind (3 min)

- [ ] G first turns on **Follow the host's rain and wind** (Experimental), or `mod coop sync air on`.
      It's off by default. With it off, G's log shows no `SET_RAIN`/`SET_WIND_SPEED` at all.
- [ ] H runs `mod coop probe native d97cf029e6c203fa f:1` (sets rain). H's log: `host rain now Some(1.0)`.
- [ ] Within about 2 s, G's log shows either `the host's weather blend carries its rain here` or
      `... the blend does not carry it, SET_RAIN(1)`. **G should see it rain.**
- [ ] H: `mod coop probe native 23fb56602ff3d27d f:12` (wind 12 m/s). Both watch trees and flags: they
      should sway about the same.
- [ ] H: `... d97cf029e6c203fa f:0` and `... 23fb56602ff3d27d f:0`. The rain stops on both.
- [ ] With rain set again, G runs `mod coop sync air off`. G's log: `SET_RAIN(-1): this game's own
      again`, and G's own weather comes back within a minute. Then `mod coop sync air on` again.
- **Bad signs:** `SET_RAIN did not take 5 times`, `... makes no sense`, or rain on H but never on G.
- Wind direction isn't shared (no native reads it), so trees may sway the other way. That's expected.

## 2. Explosions both ways (5 min)

- [ ] **H's explosion.** H throws a grenade about 20 m from both of you. G sees it at the same place.
      G's log shows `the host's explosion ...`, and **no** `this player's own explosion` line for it
      (that would be an echo).
- [ ] **G's explosion.** G throws a grenade 20 to 40 m from H, near some street peds or a parked car.
      - G's log: `this player's own explosion ...: asked the host to make it`.
      - H's log: `the guest's explosion ...: made here for real, owned by the guest's stand-in`.
      - **H sees the blast where G threw**, and peds and cars there react on H, and so also on G.
      - H's log must **not** say `an explosion ... sent to the guest` for that spot. There must be no
        second blast on G.
- [ ] **If H's game crashes** the first time: after the restart, H runs `mod coop objects owner off`
      and you repeat. The line then ends `owned by nobody`.
- [ ] H blows up a car right next to G. Only **one** blast on each screen.
- [ ] **No double damage** (needs the street on, section 4's setup): G throws a grenade beside a
      street ped or car. G's log: `a hit on the copy of N ... is not sent: this player's blast or fire
      there was asked of the host`. On H the ped or car takes the blast once, not the blast plus a hit.

## 3. Fires (5 min)

- [ ] **H's fire.** H throws a molotov, or lights a petrol trail, 15 m from G. **G sees fire at the
      same spot.** G's log: `the host's fire N ... copied here`. When H's fire dies, G's copy goes
      out within about 4 s (`... put out here`).
- [ ] **G's fire.** G throws a molotov away from any fire (at least 12 m from where a copy of H's fire
      went out in the last 20 s: those spots are taken for leftover flames). G's log: `asked the host to start it`. H's
      log: `started here for real`. **H sees it.** When it comes back from H, G's log says `is this
      player's own, asked for: not copied` (no second fire on G). G must not ask again for the same
      spot. After 30 s H puts it out.
- [ ] H turns off **Share fires and projectiles** while a copy burns on G. H's log: `an empty round
      sent to the guest`. G's copy goes out within about 2 s. H turns it back on.
- [ ] H fires a rocket past G. H's log: `a projectile at ...`. G's log: `not drawn here` (expected).
      The explosion arrives as in step 2.
- **Bad signs:** `START_SCRIPT_FIRE made no fire 5 times` (the fire's arguments are wrong), or `are not
  listed/started for the rest of this game run`.

## 4. NPCs aiming and shooting (8 min)

Drawn shots and their damage are **off by default**: a bullet owned by a copy with no gun is close to a
known crash in this build. Do the aiming checks first, then turn shots on.

- [ ] H gets 2 stars with police close by, or shoots near a gang, with G within 100 m.
- [ ] **G sees cop or gang copies turn toward whoever they target on H.** When they target G's
      stand-in on H, they face G on G's screen.
- [ ] G runs `mod coop crowd shots on` and `mod coop crowd hurt on`. **If G's game crashes now**,
      that's the gun-less-bullet crash: note it, and skip the shot checks after the restart.
- [ ] **G sees tracers from the copies** when H's peds shoot.
- [ ] G's health drops only when copies shoot at **G**, about 8 per hit. On H, G's stand-in takes no
      damage.
- [ ] When police shoot at H, G sees tracers toward H's stand-in, and nobody on G is hurt.
- [ ] Copies are bare-handed (no gun model): expected. A copy with a gun in its hand would crash the
      game.
- [ ] G: `mod coop crowd shots off`: the tracers stop but copies still face their targets. Then
      `mod coop crowd shots on`.
- Logs: H `GET_CURRENT_TARGET_FOR_PED answer 1: ...`. G `the copy of N faces its target ...` and `a
  copy's shot at this player ... 8 damage`. **Bad sign:** `... makes no sense`, or `not the native it
  was taken for`.
- Both run `mod coop crowd status` and note "targets sent", "shots" and "hurting".

## 5. Cars (5 min)

- [ ] H stops beside a parked car and opens its driver door (or gets in and out). **G sees the copy's
      door open, then shut.**
- [ ] H shoots out one tyre and one side window of a parked car. **Within about 2 s G's copy has a
      flat tyre and a missing window.**
- [ ] Lights, indicators and horn on H's street cars **won't show on G**: H can't read them in this
      build (expected).
- Logs: H `IS_VEHICLE_TYRE_BURST (guessed) answer ...`, `IS_VEHICLE_WINDOW_INTACT answer ...`. G
  `SET_VEHICLE_TYRE_BURST ... called`, `vehicle copy N: doors ... tyres ... windows ...`.

## 6. What street people are doing (5 min)

- [ ] H walks where people lean, smoke or sit on benches. **G's copies of them do the same** (they may
      snap onto the spot).
- [ ] H fires into the air. People cower or run on H. **On G their copies cower or run too.**
- [ ] A copy whose real ped walks off on H must get up and follow on G, not stay seated.
- G's log: `a copy's task first answer: the copy of N is given task ...`.

## 7. Doors and gates (8 min)

- [ ] Stand together by a shop or garage door. On H, `mod coop doors status` shows "doors followed"
      above 0, and "IS_DOOR_CLOSED agreed" rising while "disagreed" stays low.
- [ ] H pushes a door open and walks on: nothing should be sent. H holds a door open over 1.5 s: H's
      log shows `doors not as the map has them: 1 (... held open ...)`, and **G's door swings to the
      same angle.**
- [ ] **Best test: a mission door or gate** the story keeps locked, then opens. While it's locked, G
      can't push G's copy open. When the mission opens it on H, G's door unlocks and opens within
      about a second.
- [ ] H shuts it, or G walks over 80 m away: G's door goes back to how G's own game had it. A door G's
      game keeps locked stays locked, not unlocked. (A change can take up to about 1 s to reach G
      with many doors around: they're read 8 at a time.)
- **Bad signs:** `doors are not shared for the rest of this game run: <native> ...`. If a lock never
  shows on G, both try another flag together (`mod coop doors lockflag 14`, then 16, ...). Note which
  one works.

## 8. Leaving cleanly (2 min)

- [ ] With a copied fire burning, rain set and a door held open, G leaves the session.
- [ ] G's log: `put out N copies of the host's fires`, `SET_RAIN(-1): this game's own again`, `gave N
      doors back to the map`. G's own weather comes back within a minute, and no fire is left burning.
- [ ] Reconnect: everything starts again with no errors.

## Afterwards: send the logs

Both of you run `mod coop log send current` while still connected (it sends this session's log to
your partner; after a crash and restart, `mod coop log send last` sends the one before), or
copy the newest `bc_coop-*.log` from the mod's data folder. With both logs on one PC:

```powershell
python tools\merge_logs.py host.log guest.log
```

For each section, note **pass**, **fail** (what you saw) or **off** (the log line that switched it off).
