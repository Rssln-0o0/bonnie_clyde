# The core co-op test (15 minutes, two players)

For the world-sync features of protocol 9 (fires, NPC aim, car detail, doors, rain), see
[docs/testing-world-sync.md](docs/testing-world-sync.md).

This checks the MVP: the part of the mod that's on by default. The switches under Co-op menu > **Experimental** stay off for this test (the street copies, explosions, objects, the story companion, the host's save, and notices when a script starts in one game). Those have their own checklist in [docs/testing-experimental.md](docs/testing-experimental.md). The guest still gets one notice when the host starts or ends a story mission.

Press **Home** (VODKA) or **F8** (Larp), or the menu's **Mark a bug moment**, the moment something looks wrong, and say what you saw. It marks both logs.

## Unattended first (nobody at the keyboard)

```powershell
tools\test.ps1 -Auto -CloseGame
```

This builds, tests and installs the mod, then starts the game and `bc_coop_bot` without the launcher. The mod sees a one-shot `autotest.txt` in its data folder, waits until you're standing in the world, and hosts. The bot joins and runs its tour of every co-op feature (about 5 minutes). The mod judges each step: is the stand-in there and following, do the bot's jumps, aim, shots, health, stars, signals, gifts and asks come through, does the car copy glide, does the stand-in survive the bot's silence. Then the script closes the game, checks the game's log for crashes and frame gaps, and merges it with the bot's log (`bot-logs\auto-merged.log`). One PASS/FAIL table at the end; exit code 0 or 1, so it can run on a schedule.

It can't check what only a person sees (does it look right?), and it skips riding along, which needs a driver. It never replaces the two-player test below. `-CloseGame` closes a game you left running, with any unsaved progress. While the game loads, the script brings its window to the front every few seconds and presses Enter, to get past the ACCOUNT PICKER / PLAYER screen. It stops once the mod says you're in the world, so don't type elsewhere until then (`-NoEnter` turns this off).

## Before you start (both players)

1. Install the same build: `tools\test.ps1 -Install`, or the release zip. The menu's top lines show the version, and the two must match.
2. Load your story save. Play different characters (one Jason, one Lucia), or set **Play as** in the menu.

## 1. Connect (2 min)

- [ ] Host selects **Host a session** and opens **Address to share**. Check the matching network row.
- [ ] Guest selects **Join a friend** and enters the full address. Verify both menus say **Connected**.
- [ ] Optional manual internet test under **Connect → Advanced**. Select **Host with NAT punch** and **Join with NAT punch** at the same time. Enter the other player's public address.
- [ ] Test an incorrect code. Verify **Try this** suggests matching the session code and **Last connection error** shows the refusal.
- [ ] Correct the code, select **Retry last address** for an ordinary join and confirm the old error disappears.

## 2. Together on foot (3 min)

- [ ] Each of you sees the other's character where they really are, walking, running, jumping and climbing.
- [ ] The blue blip with their name is on the map, and the corner panel shows their distance and health.
- [ ] **Go to my partner** puts you next to them, on your feet.
- [ ] Draw a weapon and shoot into the air: the other sees the weapon, the aim and the shots.

## 3. Driving (4 min)

- [ ] The host drives fast for a minute while the guest watches. The car copy should glide beside the real one, without jumps.
- [ ] The guest walks up to the copy of the host's car and presses **H** to ride along. The host should see the guest's character in the seat.
- [ ] Swap: the guest drives and the host rides along.

## 4. Trouble (4 min)

- [ ] One of you takes damage until they go down. The other walks up and presses **H** to revive within 45 s.
- [ ] One of you gets a wanted level: the other gets it too.
- [ ] Open the pause menu for 20 s: the other's stand-in waits where it was and carries on afterwards.

## 5. Leave and come back (2 min)

- [ ] The guest leaves the session and joins again: it works first time.
- [ ] The guest quits the game, restarts and joins again: the host's game is fine and the stand-in comes back.

## Afterwards

1. Close the game. Each player runs `tools\test.ps1 -LatestLog` (or `python tools\check_log.py <log>`).
2. The **perf** lines should show no frame gaps over 250 ms outside loading screens. The crowd copies used to cause these; they're off now.
3. Swap logs and merge them: `python tools\merge_logs.py host.log guest.log`.
4. Send both logs and the merged one, with a note on each box you couldn't tick.
