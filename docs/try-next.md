# What to try yourself (written 23 December 2026)

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

The host's world now reaches the guest in unattended runs, with the bot as the other player. These
are the things a bot can't settle. Best first. The build from the last run is installed already.

Press **Home** the moment something looks wrong: it marks the log.

## Alone (about 15 minutes)

1. **Look at the host's street as a guest.** Game closed, then:

   ```powershell
   powershell -ExecutionPolicy Bypass -File tools\test.ps1 -AutoGuest -BotDoor "04b536f7d1bc2fab,-1340.22,537.97,1.83"
   ```

   It takes about 8 minutes and needs no keys. It only finds the door if your save starts at the
   Peewees restaurant, as it did last night. Watch for:
   - [x] the last minute (the street): seen by hand on 23 December, looked normal. The few cars in
         the first steps that float and drive into nothing are the bot's made-up ones: they go round
         in circles at one height, whatever the ground or the buildings.
   - [ ] the restaurant's door: seen to open. Not yet known: does it stay open about 40 s and shut
         fully after? 3 s after it was let go the game read it at 0.16 (0 is shut). It was reported
         to open as the bot walked into it, but the bot came no nearer than 7.9 m in the log.
   - [x] the rain step: rain was seen to fall.
2. **Drive a car as host.** `tools\test.ps1 -Auto`, then get in a car and drive on a road. This is
   the one check that is always skipped (riding along).

## With a second person

Follow [testing-world-sync.md](testing-world-sync.md). What matters most:

- [ ] Your partner drives fast on a real road. Does their car glide or jump? With the bot it jumps
      7 or 8 times in 30 s, always at the same points of its made-up circle, so probably where that
      runs into buildings.
- [ ] Your partner runs beside you. They were 3 to 4 m behind with the bot.
- [ ] The guest opens, and the host locks or holds open, a real door.
- [ ] A real mission and a real police chase: stars come and go together.
- [ ] The host's people shooting, seen by the guest.

- [ ] **Drive around together for ten minutes or more, both fast.** The game crashed once in the
      bot's fast-car step (`0x80000003` at `+0xd3bbef`): too many objects listed at once. The cause
      is dealt with and no run has crashed since, but it was rare to begin with. If it happens
      again, send the log. The line `free holds on entities` shows how close it came.

## Known not to work yet

- People on the phone are shown just standing: no call for the phone pose is known.
- Copied street people carry no guns: giving one to a copy crashes the game.
- Rain is on or off more than a matched strength, and the guest's own wind can't be calmed.
- Passengers of things that aren't shared (trains) are left out rather than shown in the air.
- While you are down and watching your partner, the mod takes its own camera for a cutscene and hides
  the partner's stand-in (`coop-20261223-115210.log`, 11:54:16).
