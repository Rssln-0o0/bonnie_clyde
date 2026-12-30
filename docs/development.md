# Development and testing

[Player setup](install.md) · [Two-player route](p8-validation.md) · [Private report comparison](../TESTING.md)

## Build targets in v0.4.0

Use Windows x64 MSVC and the toolchain specified by the selected build script. The ordinary Cargo target builds the ViceHook ASI and Larp library. The universal target also includes standalone VODKA and WingVIn. Renaming an ordinary DLL cannot add those runtime adapters.

- For the ordinary target use the build below. Copy the DLL as bc_coop.asi for ViceHook. Never install the DLL beside that copy.
- For the universal target see [build instructions](stage-2.5.md#rebuild). Use a clean Git checkout at the pinned SDK revision, Rust 1.98 or later and the dependencies cached for offline compilation. Keep the package version and mod.toml aligned.
- The menu derives its label from the Cargo package version and coop-net protocol. Test the basic and styled renderer with the [ViceHook smoke host](../tools/vicehook-smoke/README.md).
- Run cargo test --locked --workspace for regular checks. The optional BC_COOP_IMAGE fixture is read as a file by ignored compatibility tests. Run those tests only with a compatible local copy.
- The [community matrix](p8-matrix.csv) tracks live results separately. Test binaries and launcher files do not belong in the Git repository.

## Earlier tooling reference

The remaining sections document the original developer workflow. Paths, feature defaults and release automation may refer to previous builds. Check scripts and their target directories before running installation or publishing commands. Use the current guides above for candidate testing.

- [Build](#build)
- [Testing each update](#testing-each-update)
- [Testing alone](#testing-alone)
- [Before your first test](#before-your-first-test)
- [The field test](#the-field-test-with-a-real-partner)
- [Testing and logs](#testing-and-logs)
- [Not yet tried in the game](#not-yet-tried-in-the-game)
- [Layout](#layout)
- [Tests](#tests)
- [Making a release](#making-a-release)

## Build

You need Windows, [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```powershell
cargo build --release -p bc_coop
```

The mod is `target\release\bc_coop.dll`. For VODKA and other larp forks that run plugins through ViceHook, copy it to `bc_coop.asi`: it's the same file, and the name decides how it starts.

```powershell
Copy-Item target\release\bc_coop.dll target\release\bc_coop.asi
```

Beside it, `bc_coop.pdb` holds the line tables that let a crash report in the log name the file and line.

## Testing each update

After every change, run:

```powershell
tools\test.ps1
```

It builds the workspace, runs every test, runs clippy (any warning in `mods\` or `crates\` fails), builds the release, and runs the log checker's self-test. At the end it prints a PASS/FAIL table. Only a failed build stops it early.

Switches:

- `-Install`: copies the release into the game. In VODKA's mods folder (`-VodkaMods`, default `E:\Gta6lol\New folder\VODKA\mods`) it becomes `bc_coop.asi`, with the `.pdb` beside it. The old one is kept as `bc_coop.asi.bak`. If `E:\Gta6lol\Larp\mods` exists (`-LarpMods`), it goes there as `bc_coop.dll`. It refuses while the game is running.
- `-Log PATH` or `-LatestLog`: checks a game log, the given one or the newest in `<VodkaMods>\bc_coop\logs`. If the game crashed after that log began, it also shows the last crash from `crashes.log` (`-CrashLog`).
- `-Bot`: starts `bc_coop_bot host --crowd 12` (`-Crowd N`) in a new window, and prints what to do in the game: join `127.0.0.1`, watch the street, shoot one copy, drive fast for a minute, then leave. The bot's `tour` now also drives fast (`fast`) and goes quiet for 25 s like a loading screen.

- `-Auto`: the unattended test, about 8 minutes with nobody at the keyboard. It installs the mod, starts the game and the bot, has the game host and the bot join, judges each step and closes the game.
- `-AutoGuest`: the same the other way round: the bot hosts and the game joins, for what the guest shows of the host's world. `-BotDoor "HEX,X,Y,Z"` names a real door for the bot to open.
- `-CloseGame`: closes a game left running first. Unsaved progress is lost.

While the game loads, the unattended tests bring its window to the front and press Enter, so leave the keyboard alone. They play on your real save, and the game autosaves: back it up first.

A typical round: `tools\test.ps1 -Install -Bot`, play, close the game, then `tools\test.ps1 -LatestLog`.

The log checker also runs on its own:

```powershell
python tools\check_log.py path\to\bc_coop-....log [--since 2026-12-17T15:00:00Z] [--json]
```

It lists:

- warnings and errors, by area;
- panics;
- frame gaps and the mod's own work time. A gap the mod logged as a pause doesn't count. Otherwise, over 1 s fails and over 250 ms warns;
- how often your partner's states went stale and the stand-in was removed;
- car copy snaps: how many, the most in any minute (over 20 warns: the car jumps about) and how far. Your 0.2.0 session had 75 in one minute;
- behaviour checks added in 0.2.1: the stand-in waiting through a silence instead of being deleted, the guest's own street hidden and shown again, the save load warning about the shared character, and logs sent or received. A 0.2.0 behaviour seen in the log (the stand-in deleted for silence, the guest's own street deleted) is named;
- natives missing in this build;
- the first answers of natives not yet confirmed in this build. **Send these.**
- the session summary's crowd, savesync and follow lines.

It exits with 1 when something failed.

## Testing alone

`bc_coop_bot` is a fake second player. It speaks the mod's own link, so to the game it's just another player: it plays the other protagonist and moves around you, based on the positions your game sends it. It runs in a terminal on the same PC as the game.

```powershell
cargo build --release -p bc_coop_bot
```

**The game hosts and the bot joins.** This tests your partner's stand-in. In the game, open the menu (**F1** on VODKA) and host. Then run:

```powershell
target\release\bc_coop_bot.exe join
```

**The bot hosts and the game joins.** This tests the guest's side: following the host's clock, spawning the host's character, and joining by typed address. Run this first, then pick **Connect → Join a friend** in the game menu and type `127.0.0.1`:

```powershell
target\release\bc_coop_bot.exe host --role jason --time 21:30
```

Options:

- `--role jason|lucia`: who the bot plays (default Lucia).
- `--mode follow|circle|drive|mirror|ride|still`: how it moves.
- `--code CODE`: the session code, if one is set.
- `--name NAME`: the bot's name.
- `--log DIR`: where its log goes (default `bot-logs`).
- `--crowd N`: when hosting, start with a crowd of N (see `crowd` below).

While it runs, type commands into its window (`help` lists them):

| Command | What it tests |
|---|---|
| `follow`, `circle`, `mirror`, `still` | The stand-in walking. `mirror` copies you 4 m to your right, so it gets into cars when you do. |
| `drive` | The stand-in driving circles in a car. It uses the last car you were in, or `car HEX`. |
| `lag 200`, `jitter 150`, `loss 30`, `calm` | Late, uneven and lost position updates, and back to normal. |
| `freeze 130` | The other PC hanging. The game drops it after 2 minutes on VODKA (12 s on Larp), then `rejoin`. |
| `quiet 20` | A loading screen: no positions, but the link stays up. Past 15 s the stand-in should wait frozen where it is, not be deleted. |
| `fast`, `fast off` | Drive mode at 35 m/s in a 120 m circle: the car copy should glide, and the log's car snaps stay few (`check_log.py` reports them per minute). |
| `scene`, `dead` | The partner in a cutscene (the stand-in hides), or dead. |
| `role jason`, `model 0` | A character swap, and a model the game has to fall back from. |
| `teleport` | The partner jumping 300 m away and back. |
| `insane` | One impossible position, which the game should drop and count. |
| `mark NOTE` | A marker in both logs, like **Home**/**F8** in the game. |
| `time 06:00` | The clock sent to the game (when the bot hosts). |
| `ride` | Drive a car of your own: the bot sits beside you in it. On foot it follows at your side. |
| `aim`, `shoot 5`, `weapon HEX` | The stand-in raising a weapon, firing, and holding another weapon (default a pistol). |
| `jump` | The stand-in jumping. |
| `wanted 3` | The shared wanted level: you should get police on you too. `wanted 0` should take your stars away again. |
| `waypoint`, `waypoint X Y`, `waypoint off` | Your partner's waypoint blip (without X Y, 60 m north of you). |
| `down`, `health 120` | Your partner down (walk up and press **H**), or hurt (the corner panel's health bar). |
| `hurt 40` | Friendly fire: the bot hits you for 40, which counts only with the rule on. Shoot the stand-in to hit the bot. |
| `revive` | The bot revives you while you are down. |
| `money 500` | The bot shares $500 with you (only with shared money on). |
| `rule ff on` | When the bot hosts: its rules. |
| `bring` | The bot asks you to come to it: press **H** to accept. Asking the bot to come (menu or `mod coop bring`) gets a yes after 2 s. |
| `ping`, `say 3` | A ping 10 m ahead of the bot (blip and marker), and quick line 3. Your pings and lines show in the bot's window. |
| `give health 25`, `give ammo`, `give weapon` | The bot gives you something. Your gifts to it show in its window. |
| `wheel` | The bot asks to drive your car (you drive, it rides): press **H** to let it. |
| `activity paused`, `activity cutscene`, `activity free` | What the corner panel says your partner is doing. |
| `crowd 12`, `crowd off` | When the bot hosts: **the host's street on the guest**. The bot tells the game to follow the host's crowd, then sends 12 made-up people and cars (up to 48) ten times a second, as a host's game sends its own: half are cars with a driver each, driving slow circles 30-80 m around you, the rest are people walking. Your game should hide its own street near you and show these instead. If you go over 150 m away, they move to you. `crowd off` should bring your own street back. |
| `crowd kill`, `crowd cops` | One of the walkers drops dead; one car becomes a police car with its siren on. When you shoot or hit a copy, the bot's window prints `IMPACT` with what it has left, and a walker at 0 health dies. |
| `crowd car HEX`, `crowd ped HEX` | The crowd's models. By default the cars are the last car you were in (get in one once), and the people are an ordinary street walker (`c938b3b02e22482c`). The other protagonist was used before, but several Jason or Lucia peds stopped the mod under ViceHook, so the mod now copies at most 2 of them (4 when they are the host's mission people). Until there's a car model, only the walkers are sent. |
| `mission NAME`, `mission pass`, `mission fail`, `mission end` | When the bot hosts: **the host's missions**. `mission NAME` (default "The Bot Job") starts a mission: your game should say so, and one crowd car and two walkers get blips (the car's driver is a mission entity without one). `pass`, `fail` and `end` end it: your game should say "Mission passed", "Mission failed" or "Mission ended", and the blips go. Needs a crowd for the blips (`crowd 12` first). |
| `crowd boom`, `crowd boom TYPE` | When the bot hosts: an explosion 15 m north of you. You should see and hear it, and not be hurt. |
| `crowd pickup`, `crowd prop` (each with an optional `HEX` model) | When the bot hosts, with `mod coop objects on` in the game: a pickup 3 m east of you, or an object the host moved 2 m, 6 m west of you. Without a real model hash your game finds none of its own to match (its log says so). Take the pickup in your game and the bot prints `COLLECTED`, says yes, and tells the game it's gone. `crowd off` clears them. |
| `swim`, `swim dive`, `swim off`, `melee`, `melee off` | The bot swims, dives or fights hand to hand. The stand-in is kept with it in water; the game's log notes each start and stop. |
| `sendlog`, `sendlog PATH` | Sends the bot's log (or any file, its last 256 KB) to the game, as a partner's log. A log the game sends comes back to the bot as `bot-logs\partner-<name>`. |
| `tour` | **Everything in turn**, about 5 minutes: walking, running, jumping, aiming, shooting, health, wanted, waypoint, down (revive it), riding, a quick line, a ping, a gift, bring, swimming, diving, a fist fight, activity. When the bot hosts, also the crowd: it appears, one dies, one car turns police, an explosion goes off, a pickup appears, a mission starts with blips and passes, a second one starts and fails, and it all goes. Each step says in the bot's window what you should see and puts a mark in both logs. Press **Home** when something looks wrong. `tour off` stops it. |
| `status`, `rejoin`, `quit` | `quit` says goodbye; closing the window makes the game time out instead. |

The bot writes a log in the mod's own format, so `tools\merge_logs.py` merges it with the game's log as if it came from a second player.

It can't stand in for a second copy of the game, so the bot alone doesn't test these:

- a second game drawing *your* stand-in;
- two real games' worlds side by side;
- routers and firewalls between two homes.

## Before your first test

For a session with a partner, follow [TESTING.md](../TESTING.md): 15 minutes on the core co-op, and what to look for in the logs afterwards. The experimental features have their own checklist in [docs/testing-experimental.md](testing-experimental.md).

1. **Run the native self-test.** In the menu, choose **Run the native self-test**, ideally sitting in a police car so the siren is tested too. In about 8 seconds it tries everything nobody has confirmed in this game build yet:
   - health;
   - money (it adds $1, then takes it back);
   - a police report (the stars are cleared again if you had none);
   - a named blip;
   - the screen position for name tags;
   - the siren.

   Each result shows top right as **ok** or **NO**, and goes in the log. A **NO** tells you which feature won't work before you go looking for it. Don't run it in the middle of a mission: it really does call the police on you for a moment.
2. **If you ever get stuck** (frozen, kneeling or unkillable), choose **Reset my player**.

## The field test (with a real partner)

An automatic run through the co-op features, about 2 minutes. You don't have to find a car or walk anywhere: the mod teleports you, spawns the cars and "presses" **H** for each prompt.

1. Both of you load the same build, connect, and stand somewhere open on foot. Save first: the test sets your health and moves you around.
2. The host opens **F1 > Field test > Run the field test** (or types `mod coop fieldtest`). Both screens count down 5 s. Let go of the controls.
3. The 16 steps:
   - getting together;
   - each of you walking;
   - the host's weapon and shots, and their health;
   - each of you going down and being revived (including the camera on your partner);
   - the host driving a spawned car, the guest riding along and taking the wheel, both getting out;
   - a police car with its siren;
   - the host bringing the guest over from 40 m;
   - pings and quick lines both ways;
   - gifts of health, ammo and a weapon;
   - tidying up.
4. Each game checks what it sees and sends it to the other. The top right shows the step and the latest results. At the end it shows every failed and skipped check from both sides. Then send both logs: every result is under `fieldtest`.

Either player can stop it with **Stop the field test** in the same menu, or `mod coop fieldtest stop`. The cars it spawned are deleted.

**Cars.** The test spawns the model of the nearest car around the host. To choose it, sit in a car and press **Save the car I'm in as the test car** (`mod coop fieldtest learn car`). The police step needs a police car's model. It's saved by itself the first time you drive any car with its siren on, or you can sit in one and press **Save the car I'm in as the police car** (`learn police`). Until then that step is skipped. The models are kept in `settings.txt`.

**Not in it:** the shared wanted level (no native gives police stars in this build), money, friendly fire, catch-up after a cutscene, and a dropped link. Try those by hand.

The bc_coop_bot can't run the field test, because it needs a second copy of the game. It says so and stops the test. Use its `tour` instead.

## Testing and logs

Every time the game starts, the mod begins a log file in the `logs` folder of its data folder (`mod coop log` shows the full path). The newest 20 are kept. Lines are flushed as they're written, so a crash loses at most the last one.

**What goes in it:**

- **At the start:** the build (with its build time, so you can tell whether both players run the same one), this PC's clock, your settings (the session code itself is left out), and a check that every native the mod calls exists in this game build.
- **The link:** joins, refusals and why, goodbyes, time-outs, silences over 2 s, reconnects, refused or malformed packets, and every 10 s the round trip and the clock offset between the two PCs.
- **Your partner's stand-in:** each spawn (how long it took, how far from the spot), failures and retries, the game removing it, hiding and showing for cutscenes, model and car changes, seating, and snaps when it falls behind.
- **Time and weather:** the host's weather changes and the guest starting or stopping following them.
- **State changes for both players:** getting in and out of vehicles, cutscenes, deaths, model changes.
- **Every second:** a snapshot of both players and the stand-in: positions, the gap between the stand-in and where your partner really is, and how old their latest state is.
- **Every 5 s:** network and frame numbers: states per second, packets lost, late or impossible, bytes, ping, frame gaps and how long the mod's own work takes.
- **Problems:** every command and menu choice, the first failure of each native, and any crash of the mod with its backtrace. Larp would otherwise catch a crash silently and carry on.

At `trace` the log also gets every order given to the stand-in and every state sent. That's useful for a short repro, but large: past 256 MB only info and above is written.

**During a test**, press **F8** (**Home** on VODKA) the moment you see something wrong, and say out loud or note what you saw. The marker goes in both players' logs, with a full state dump from each game.

**Afterwards**, each player runs `mod coop log`, finds the file, and sends it over. Merge the two into one timeline with:

```powershell
python tools\merge_logs.py host.log guest.log
```

This writes `merged-host.log` beside the first log. The tool uses the clock-offset lines to put both logs on the first log's clock, accurate to a few milliseconds. If those are missing, it lines them up by the markers. The merged file starts with a summary: both players, every marker, then every warning and error, followed by the full timeline with each line tagged by player.

**Logs contain both players' IP addresses.** Share them only with people you'd give those to.

## Not yet tried in the game

All of this builds and passes its tests. When this list was written nobody had confirmed these natives in this game build. Since then the unattended runs have shown several working against the bot (the shared stars, going down and reviving, the shared street, explosions, objects, fires, doors, rain); [game-map-notes.md](game-map-notes.md) has what was learned. Treat the rest as untried:

- the siren copy (`IS_VEHICLE_SIREN_ON` / `SET_VEHICLE_SIREN`);
- the police being told about you (`REPORT_POLICE_SPOTTED_PLAYER`), and how many stars that gives;
- reading and setting money (`GET_PED_MONEY` / `SET_PED_MONEY`). If taking half off doesn't work, the mod turns sharing off for the session and says so;
- catching a death. Going down happens at 1 health, but one hit usually takes you straight past that. Then the mod brings you back where you fell (`NETWORK_RESURRECT_LOCAL_PLAYER`) and puts you down. That native works in free roam, but whether the game's own "wasted" screen or a mission failure still happens hasn't been tried. The log says each time (`a hit killed you: bringing you back`);
- names over heads on screen, and blip labels;
- the spectator camera (`CREATE_CAMERA`, `ATTACH_CAM_TO_ENTITY`, `RENDER_SCRIPT_CAMS` and others). If anything fails, spectating turns itself off for the game run. If your view is ever stuck, **Reset my player** switches the camera off;
- ammo and weapon gifts (`GET_PED_AMMO_BY_TYPE`, `SET_PED_AMMO_BY_TYPE`, the weapon descriptor's ammo count);
- the character switch (`SET_PLAYER_MODEL`): its arguments are a guess, so save first;
- the pause and loading checks (`GET_IS_LOADING_SCREEN_ACTIVE`, `IS_SCREEN_FADED_OUT`, `IS_PLAYER_SWITCH_IN_PROGRESS`);
- the driver swap's seat moves and `SET_VEHICLE_EXCLUSIVE_DRIVER` being cleared;
- hole punching across real routers;
- the host's world on the guest (`crowd/`): `GET_PED_NEARBY_VEHICLES` (whose result is read in either of two possible forms; anything odd switches it off), `GET_ENTITY_POPULATION_TYPE`, `IS_ENTITY_A_MISSION_ENTITY`, `IS_PED_A_PLAYER`, `SET_CREATE_RANDOM_COPS`, `SET_RANDOM_TRAINS`, `SET_RANDOM_BOATS`, and the door locks;
- the host's save (`savesync.rs`): whether `_REQUEST_STORY_RESUME` picks up a save written while the game runs, and whether it loads the host's one and not a newer save of the guest's. If not, quit to the main menu and use Load Game, or restart the game;
- the guest's own street being held off: the `*_DENSITY_MULTIPLIER_THIS_FRAME` natives, and hiding people and cars with `SET_ENTITY_VISIBLE`, `SET_ENTITY_COLLISION` and `FREEZE_ENTITY_POSITION`;
- the date (`GET_CLOCK_DAY_OF_MONTH`, `GET_CLOCK_MONTH`, `GET_CLOCK_YEAR`, `SET_CLOCK_DATE`) and the script list (`SCRIPT_THREAD_ITERATOR_*`, `_GET_HASH_OF_THREAD`). Each turns itself off if the game gives nonsense;
- the mission list's guesses (`missions.rs`): whether cutscene and fade timing picks out the missions in this game;
- the host's explosions (`objects.rs`): `IS_EXPLOSION_IN_SPHERE` (with type -1 for any, and each type in turn to name one) and `ADD_EXPLOSION` with no damage. If the first can't be called or says yes at every look for 15 s, or the second can't be called, explosions turn themselves off for the game run;
- the host's objects and pickups (`objects.rs`, off by default): the item set natives (`CREATE_ITEMSET`, `_GET_ENTITIES_NEAR_POINT`, `GET_ITEMSET_SIZE`, `GET_INDEXED_ITEM_IN_ITEMSET`, `DESTROY_ITEMSET`; the arguments are a guess), `IS_ENTITY_AN_OBJECT`, `DOES_PICKUP_OBJECT_EXIST`, `HAS_OBJECT_BEEN_BROKEN`, `BLOCK_PICKUP_FROM_PLAYER_COLLECTION`, `GET_CLOSEST_OBJECT_OF_TYPE`, and with `objects spawn on`, `CREATE_OBJECT` and `DELETE_OBJECT`. Anything odd (a call that fails, a list with no objects in it 30 times in a row, the wrong models found) turns objects off for the game run;
- swimming and fights (`moves.rs`): `IS_PED_SWIMMING_UNDER_WATER` and `IS_PED_IN_MELEE_COMBAT`. Each turns itself off if it can't be called or talks nonsense (diving on dry land for 5 s, a fight for 5 minutes on end);
- the companion take-over (`companion.rs`): whether the ped is found by its model near the host (`GET_PED_NEARBY_PEDS`), whether the mission's own tasks fight the go-to orders (the log's `drift` lines show how far it strays from the guest), and the PERSCHAR probe natives `_GET_PERSCHAR_INDEX_FROM_PED_INDEX` and `_IS_PERSISTENT_CHARACTER_VALID`;
- the companion's PERSCHAR lookup (`companion_perschar`, **save first**: IDA-only natives whose arguments are guesses): `_GET_PERSCHAR_INDEX_FROM_PED_INDEX` (the index is taken as a 16-byte handle), `_IS_PERSISTENT_CHARACTER_VALID`, `_GET_PERSCHAR_PED_INDEX`, `_GET_PERSCHAR_MODEL_NAME` (given the index's low 32 bits as an int; its answer is logged raw and never read as text) and `_IS_PERSISTENT_CHARACTER_DEAD`;
- ending the guest's own mission scripts on VODKA (`follow_strict_vodka`): `_REQUEST_THREAD_EXIT`, and `TERMINATE_THREAD` (**save first**: it ends a script without letting it clean up). The thread ids come from `SCRIPT_THREAD_ITERATOR_*` and `_GET_HASH_OF_THREAD`;
- the mission channel (`mission_sync.rs`): reading the host's blips on its mission entities (`GET_BLIP_FROM_ENTITY`, `DOES_BLIP_EXIST`; if the answers make no sense, the host sends every mission entity while a mission runs instead), the guest's blips on the copies (`BLIP_ADD_FOR_ENTITY`, whose arguments are a guess: after 3 failures it uses a map marker that follows the copy instead) and `SET_BLIP_SPRITE`, and whether the passed/failed guess matches what happened.

The log notes each of these as it happens. Please send it after trying them.

## Layout

| Path | What |
|---|---|
| `crates/coop-net` | The two-player link: protocol, handshake, keep-alive, time-outs. No game code, tested on its own (`cargo test -p coop-net`). |
| `mods/bc_coop` | The mod: the entry point, the frame and its events (`lib.rs`), the `mod coop` commands (`commands.rs`), the menu (`menu.rs`), the settings and keys (`settings.rs`), the log's header, marks and dumps (`report.rs`), the partner's stand-in (`partner.rs`), what is sent and the host's world on the guest (`sync.rs`), the shared rules (`team.rs`), the newer features (`feature.rs` is their common interface; `together.rs` bring and catch up, `spectate.rs`, `story.rs` activity and character switches, `signals.rs` pings and lines, `share.rs` gifts, `wheel.rs` driver swap), the session report (`summary.rs`), the two-player field test (`fieldtest.rs`), the native self-test (`selftest.rs`), blips, name tags and the corner panel (`hud.rs`), the host's street on the guest (`crowd/`: `mod.rs` the feature, `host.rs` collecting and sending, `guest.rs` hiding the guest's own street and keeping the copies, `bubble.rs` the distance it shows within), the host's explosions, objects and pickups (`objects.rs`), fires (`objects/hazards.rs`), doors (`doors.rs`), what the guest asks the host to make (`asked.rs`), the unattended test (`autotest.rs`), swimming and fights (`moves.rs`), the host's save (`savesync.rs`), the host's story (`follow.rs`), the host's missions (`mission_sync.rs`), sending logs (`logshare.rs`), the menu renderer (`vicehook/overlay.rs`), game natives (`world.rs`, ported from SixM), the log (`debug.rs`), and running as a ViceHook plugin (`vicehook.rs`). |
| `tools/test.ps1` | Builds, tests, lints and installs each update (see Testing each update). |
| `tools/check_log.py` | Checks a game log for problems. |
| `tools/release.ps1` | Bumps the version and optionally pushes for CI (see Making a release). |
| `docs/` | The guides, test checklists, research notes on the game, and the repo's images. |
| `crates/bc_coop_bot` | A fake second player for testing alone (see Testing alone). |
| `tools/merge_logs.py` | Merges the two players' logs into one timeline. |
| `vendor/larp-mod-api` | Larp's mod API, copied unchanged from SixM. `TESTED.md` lists the natives known to work. |

## Tests

```powershell
cargo test -p coop-net -p bc_coop_bot -p bc_coop
```

These cover:

- the protocol, its objects, pickups and explosions
- the link over loopback UDP: joining, codes, a third player, leaving, time-outs, reconnects, role changes, markers, round-trip and clock-offset measurement, and counting of lost, late, impossible and malformed packets
- command and address parsing
- the log's line format and UTC times
- the stand-in's movement decisions
- the link read once a frame with no thread (as under ViceHook), and the menu's typing fields and key names
- the mission channel: its messages, the host's passed/failed guess, and the notices
- the test bot: joining and following a host, lost updates, markers, being timed out when frozen, hosting and sending the clock, its crowd (the round's cars, drivers and walkers, hits, deaths, police cars, crowd off), its pickups, objects and explosions (and a pickup taken once), swimming and fights, its missions and their blips, sending its log, and its log
- the explosion finder (narrowing a circle down to a few metres), which objects are worth sending, and the decisions on a pickup taken
- the log checker: `python tools\check_log.py --selftest`

To run all of these with the lints and the release build, see "Testing each update".

These tests run without the game. What has and hasn't been tried in the game is listed under [Not yet tried in the game](#not-yet-tried-in-the-game).

## Making a release

Branches and pull requests produce test artifacts. The release script only bumps future versions. Do not bump again for 0.1.0. After integrated testing, a maintainer can push a tag matching the workspace version, such as `v0.1.0`, to create a prerelease. The archive is named `bonnie-clyde-v0.1.0.zip`. Check the [test plan](p3-ui-recovery.md) and review the archive and notices before distribution.
