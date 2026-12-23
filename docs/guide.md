# Legacy guide to Wanted Together

This reference describes TalonEye's original menu and feature defaults. For Bonnie & Clyde, start with the [current guide](../README.md).

Every feature, command and setting. To install the mod and start a session, see the
[README](../README.md).

- [What each feature does](#what-each-feature-does)
- [Not yet](#not-yet)
- [Commands](#commands)
- [Playing together: the host's rules](#playing-together)
- [On VODKA (ViceHook)](#on-vodka-vicehook)
- [The Co-op app on the phone](#the-co-op-app-on-the-phone)

## What each feature does

**The core co-op is on by default:** hosting and joining, the partner's stand-in on foot and in cars, weapons, riding together, health, revive, shared wanted level, the map blip and corner panel, going to or bringing your partner, the host's time and weather, and reconnects. [TESTING.md](../TESTING.md) checks it in 15 minutes. Every switch and value is under **Settings** in the menu too.

**Everything else is under Co-op menu > Experimental, and starts off:** the host's street on the guest, explosions, fires, objects and pickups, doors, rain and wind, the story companion, the host's save, and notices when a script starts in only one game. Turn each on in both games. The choice is kept between games, in `extras.txt` in the mod's data folder. The street copies make the guest's game stutter on VODKA: each copy holds the game for a moment (about 0.4 s when it was measured) while it's made.

- **Host or join** over UDP: one player hosts, the other joins by address. An optional session code keeps strangers out. A third player is refused.
- **Roles.** Your role follows the character your save plays (Jason or Lucia), or you can choose it. If you both play the same one, the mod warns you.
- **Your partner in your world:** a stand-in of their character that walks, runs and sprints as they do, jumps and climbs when they do, and snaps to them when it falls too far behind.
- **Weapons:** the stand-in holds their weapon, raises it where they aim, and fires when they fire, with muzzle flash, tracer and sound. Those shots never hurt anyone in your game; their own game decides what they hit.
- **Health and death:** your partner's health shows in the corner panel, the stand-in dies when they die, and it comes back when they respawn.
- **Vehicles:** while your partner drives, a copy of their car follows theirs with the stand-in in their seat, with their doors, engine, body damage and siren. Both the car and the stand-in are played a moment ahead along their speed, by how old their latest state really is (time since it arrived plus half the round trip), so at speed the copy glides beside them instead of trailing and jumping. It's only put back in place when it's further off than 10 m or 0.6 s of their travel, whichever is more.
- **Riding together:** walk up to the copy of their car and press **H** to get in beside them. If they get into the passenger seat of your car, their stand-in sits there in yours.
- **Where they are:** a blue blip with their name on your map, a second blip on any waypoint they set, their name and distance over their head (VODKA only), and a corner panel with name, distance, direction, health and stars.
- **Shared trouble** (the host's rules; see [Playing together](#playing-together)):
  - **Revive:** at 1 health, or when a hit would kill you, you go down instead of dying, and your partner has 45 s to revive you.
  - **Shared wanted level:** when one of you has the police on them, so does the other.
  - **Friendly fire:** optional.
  - **Shared money:** optional; it splits what you earn.
- **Cutscenes:** the stand-in hides while either of you is in a cutscene or a fade.
- **Time and weather:** the guest follows the host's clock, date and weather (this can be turned off). They go back to normal when the session ends.
- **The host's world on the guest (Experimental, off by default):** the host is in charge. Within about 250 m of the host, the guest's own street people and traffic are switched off: no new ones are made, and the ones already there are hidden (never deleted, and shown again when the guest leaves). The guest then sees copies of the host's peds and cars, where the host's game has them, doing what they do there. When the guest hurts one, the hit goes to the host's real one, and the host decides whether it lives. Past about 320 m the guest gets its own street back. On VODKA the copies are made more slowly (each one holds the game a few frames there), and while the guest drives fast only nearby vehicles are copied. `mod coop crowd on|off|status`.
- **The host's explosions on the guest (Experimental, off by default):** when something blows up near either player in the host's game, the guest sees and hears the same explosion in the same place. It does no damage there: the host's game decides who it hurt. There is no native that lists explosions, so the host asks "is one going off here?" in ever smaller circles until it has the spot, then tries the explosion types to name it. `mod coop objects booms on|off`.
- **The host's objects and pickups on the guest (experimental, off by default):** both games have the same map, so only what differs is sent: objects the host moved or broke, and pickups. The guest finds its own matching one, moves it where the host's is, and hides it when the host's broke or was taken (it shows it again when you leave the host's street or the session ends; nothing of the guest's is deleted). A pickup the guest takes is reported, and the host hides its own so it can't be taken twice. `mod coop objects on|off|status`, or the Co-op menu. `mod coop objects spawn on` also makes a copy where the guest has none of its own (more untried natives: save first). The listing natives now work in the game (tested against the bot). Listing too much at once crashed the game once, so nothing is listed while either player moves faster than 15 m/s.
- **The guest's explosions and fires on the host (Experimental, off by default):** the guest asks, and the host's game makes the blast or fire for real, so street people and cars react to it once, for both players. The host's own fires are copied to the guest and go out when the host's do. `mod coop objects fires on|off`.
- **Doors and gates (Experimental, off by default):** a door the host has locked, or holds open for over 1.5 s, is set the same way on the guest, and given back as it was afterwards. `mod coop doors on|off|status`.
- **Rain and wind (Experimental, off by default):** the guest gets rain when the host has it, and stronger wind. Rain is on or off more than a matched strength, and the guest's own wind can't be calmed. `mod coop sync air on|off`.
- **What street people do (part of the shared street):** copies face whoever they're fighting, and are given the host's task (cowering, sitting, leaning). They carry no guns, because a gun in a copy's hand crashes the game. Their drawn shots and the damage from them are off (`mod coop crowd shots on`, `mod coop crowd hurt on`).
- **Swimming and fights:** when your partner swims, the stand-in is kept with them in the water, and when they dive it's held at their depth (a walking order can't take it under). When they fight hand to hand, the log says so; the stand-in doesn't swing yet.
- **The host's save:** the guest can take the host's newest story save and load it, so both play from the host's progress. The guest's own saves are backed up first, in VODKA's own backup format (`saves-backup-v1-…`), and `mod coop save undo` puts them back. It's off until you turn it on: `mod coop save follow on` fetches the save whenever the host saves, and `mod coop save get` fetches it once. Loading only happens from the menu or `mod coop save load`, because unsaved progress is lost. The first ask says that you'll then play the host's character, the same one as the host (the game can't switch you back yet), and a second ask within 15 s loads it. It finds the saves itself on VODKA (`LARP_DATA_DIR`, a `data` folder beside `vodka.exe`, or `%LOCALAPPDATA%\larp\data`) and on Larp (`Larp\data`); `mod coop save dir <path>` sets the folder by hand.
- **The host's story:** both games list the scripts they run. When the host starts something the guest isn't running (usually a mission), the log says so, and so does the screen with Experimental > **Notices when a script starts in one game** (`mod coop follow notices on`); the host's story missions get their own notice either way (see the mission channel below). `mod coop follow status|list`. On Larp, `mod coop follow strict on` also stops the guest's game from starting scripts the host isn't running. It's experimental, and not available on VODKA (ViceHook can't refuse a script start). On VODKA the guest can instead have its own mission scripts ended after they start: `follow_strict_vodka` (off by default, see [Experimental probes](#experimental-probes-save-first)).
- **Which scripts are missions:** the mod learns which of the game's scripts are missions as you play, and keeps the list in `missions.txt` in the mod's data folder. A script is **ambient** when it has been running from the start of at least 2 game runs and never started next to a cutscene or fade. It's a **mission** when it started during a run, within 20 s of a cutscene or fade. A judgment you make by hand always wins, and gives the script a name. `mod coop missions [status|now|list|tag <hex> mission|ambient|unknown [name]|name <hex> [name]]` shows the list and sets it by hand. `now` puts the mission running now first (`MISSION NOW: ...`), then the unknown scripts, which are the ones worth naming. `name` names a script without judging it (no name clears it). The notices about the host starting a script now name a mission (`started a mission (<name>)`) and stay quiet for ambient ones.
- **Taking over the story's partner (experimental):** on the host, the mod finds the story's own AI ped of the guest's character (Lucia, for a Jason host). Its mode is `mod coop companion [status|off|watch|drive|probe]`, or Co-op menu > **Story companion (experimental)**. **off** is the default. **watch** finds the ped and logs what it can, and steers nothing. **drive**: the guest walks up to within 4 m to take the ped over, and the stand-in hides meanwhile. The guest lets go when they get into a vehicle, a cutscene or fade starts, they go down or start swimming, the ped dies or vanishes, or the mission keeps putting it back. Each take-over and let-go marks the moment in both logs. It doesn't do cars or shots yet. `probe` calls IDA-only `PERSCHAR` natives and may crash the game: save first. The `companion_perschar` setting does the same lookup by itself (off by default, see [Experimental probes](#experimental-probes-save-first)). The session summary gives its counts: peds found, take-overs, why it let go (each reason with its count) and the furthest the ped strayed from the guest.
- **The host's missions on the guest:** when the host's game starts a script the mission list calls a mission, the guest gets a notice, "*host* started a mission: *name*" (the list's name, or the script's hash in hex). A guest who joins in the middle of one is told at once. When it stops, the host guesses how it went and the guest sees **Mission passed**, **Mission failed** or **Mission ended**. There's no native that says, so: the same mission starting again within 30 s (a retry), or the host dead from 10 s before the end on, is a failure; the game saving within 30 s after (its autosave) is a pass; a cutscene or fade within 8 s after is a pass too, once 30 s have gone by without a retry (a failure's retry comes with a fade as well); anything else is "ended". The log says why each time. The host's mission people and cars among the copies on the guest's street get a blip on the guest's map: the host sends, once a second, which of them have a blip on its own map. The blips go when the mission ends, the street copies go, or the session ends. `mod coop mission status|blips on|off`, or Co-op menu > **Blips on the host's mission people and cars**.
- **Go to partner:** teleports you to two metres behind them.
- **Reconnects:** a guest whose game restarted can join again straight away. If the link drops, the guest keeps trying for 2 minutes, and your partner's stand-in waits frozen where it was until they're back. The same happens when they go quiet without the link dropping, as on a loading screen (their game sends nothing then on VODKA): after 15 s the stand-in waits where it is instead of being deleted and made again, and the guest's copies of the host's street wait too. On VODKA the link allows 2 minutes of silence, since a story load can take over a minute.
- **No port forwarding (hole punching):** both players type each other's public IP and start at the same time. It works with most home routers, not all.
- **Bring your partner to you:** ask, and they press **H** to come (they can refuse). After a cutscene, the guest is offered a jump to the host if they're more than 100 m away.
- **Watch while down:** while you're down or dead, the camera follows your partner until you're back up.
- **Pings and quick lines:** press **J** to mark the spot you're looking at on your partner's map and screen. Send short lines ("Wait for me", "Need help!") from the menu.
- **Sharing:** give your partner 25 health (taken from yours), ammo for the weapon in your hand, or the weapon itself, when you stand within 5 m.
- **Driver swap:** a passenger can ask to take the wheel. Getting out and sliding over is also handled without asking.
- **What your partner is doing:** the corner panel says when they're paused, loading or in a cutscene.
- **Character switches:** if the story switches you both to the same character, the mod offers to switch you to the other one (experimental).
- **Version check:** a host refuses a different protocol and names both versions. A different build with the same protocol gets a warning.
- **Sending a log:** if your last game crashed, the mod says so when your partner joins. `mod coop log send` (or the co-op menu, Send a log to my partner) sends that log, with the game's crash report at its top, to your partner, whose game keeps it in its `logs` folder as `partner-<name>-<file>`. `mod coop log send current` sends this game's log. Nothing is sent unless you ask.
- **Session summary:** when a session ends, the log gets a short report: length, link quality, downs, revives, rides and each feature's counts.
- **The menu on the phone** (VODKA with [VISE](https://github.com/letilav0/VISE)): a **Co-op** app on the game's own phone opens the co-op menu on the phone's screen. See [The Co-op app on the phone](#the-co-op-app-on-the-phone).

## Not yet

- Shared missions: the guest sees the host's mission peds and cars with their blips, hears when the host's missions start and end (with a guess at passed or failed), and gets the host's save, but its game doesn't run the host's mission script. There are no objectives or mission text on the guest yet, the pass or fail is a guess, and the blips are the guest's own default ones (this build has no native to read a blip's sprite).
- Two explosions at once within 8 m count as one.
- Street people on the phone are shown just standing, and copies carry no guns.
- Passengers of trains and other things that aren't shared are left out.
- While you're down and watching your partner, the mod takes its own camera for a cutscene and hides their stand-in.
- Melee: the stand-in doesn't throw punches when your partner fights (the log notes it). The catalogue's melee tasks need a target and arguments nobody has tried.
- A pickup the guest takes as a copy (with `objects spawn on`) gives the guest nothing: only its own game's pickups do.
- **Not possible in this game build:**
  - Car colours, headlights, the horn and armour: this game has no natives for them that the mod can use. The "give armour" button says so.
  - Knowing for sure whether you're in a mission: there's no mission-flag native. The mission list (see [What each feature does](#what-each-feature-does)) guesses from when scripts start, and you can tag them by hand, but the mod's own mission start and end notices, which wait for that native, never show.
  - Setting *your* GPS route to your partner's waypoint: there's no native to set a waypoint. You get a blip on it instead.

## Commands

In the game, press **F7** for the menu (**F1** on VODKA, or the **Co-op** app on the phone with VISE), or use the F9 console (larp only):

| Command | What it does |
|---|---|
| `mod coop` | Shows the session, your role and your partner. |
| `mod coop host [port] [code]` | Hosts on UDP `port` (default 30140), letting in only a guest with `code`. |
| `mod coop join <address[:port]> [code]` | Joins a host by IP or name. The menu remembers the last address. |
| `mod coop punch host <friend's IP>` | Hosts without port forwarding. Your friend uses `punch join` with your IP at the same time. |
| `mod coop punch join <host's IP>` | Joins without port forwarding. |
| `mod coop bring` / `accept` / `decline` | Asks your partner to come to you; answers their ask. |
| `mod coop catchup` | Takes the jump to the host while it's offered. |
| `mod coop ping` | Pings the spot you look at (same as **J**). |
| `mod coop say <n or words>` | Sends a quick line, e.g. `say 3` or `say need`. |
| `mod coop give health\|armour [n]`, `give ammo`, `give weapon` | Gives your partner something; you must be within 5 m. |
| `mod coop wheel` | As a passenger in their car, asks to take the wheel. |
| `mod coop switch` | Switches you to the other character (experimental). |
| `mod coop missions [status\|now\|list\|tag <hex> mission\|ambient\|unknown [name]\|name <hex> [name]]` | Which scripts are missions: the status, what runs now (the mission first), the list, tagging one by hand, or naming one. |
| `mod coop mission [status\|blips on\|off]` | The host's missions on the guest: what runs, the counts, and the blips on the host's mission people and cars. |
| `mod coop crowd on\|off\|status`, `mod coop objects [booms\|fires] on\|off`, `mod coop doors on\|off`, `mod coop sync air on\|off`, `mod coop follow notices on\|off` | The experimental switches (also in the menu under **Experimental**), kept between games. |
| `mod coop companion [status\|off\|watch\|drive\|probe]` | The story companion experiment (see above): its mode, or probing the story's ped. |
| `mod coop probe auto\|stop\|traffic\|generators\|clothes\|native ...` | Try natives the game's code only hints at (see Experimental probes). Save first. |
| `mod coop spectate on\|off` | Watching your partner while down, for this game run. |
| `mod coop set <setting> <value>` | Changes a setting and saves it: `port`, `down_health`, `bleed_out`, `spectate`, `catch_up`, `companion_perschar`, `follow_strict_vodka`, `menu_key`, `mark_key`, `interact_key`, `ping_key`. All of them are in the menu under **Settings** too. |
| `mod coop leave` | Ends the session. |
| `mod coop role jason\|lucia\|auto` | Who you play. `auto` follows your save's character. |
| `mod coop name <name>` | Your name as your partner sees it. |
| `mod coop code <code>\|none` | The session code for the next session. |
| `mod coop sync on\|off` | As a guest, whether you follow the host's time and weather. |
| `mod coop rule ff\|wanted\|revive\|money on\|off` | The rules you host with: friendly fire, shared wanted level, revive, shared money. |
| `mod coop hud on\|off` | Your partner's blip, name tag and corner panel. |
| `mod coop reset` | **Reset my player**: unfreezes you, makes you hurtable again and fills your health. Use it if you're ever stuck kneeling, frozen or unkillable, for example after a hot reload (Insert) while you were down. |
| `mod coop selftest` | **Run the native self-test** (see [Before your first test](development.md#before-your-first-test)). |
| `mod coop fieldtest` | The host starts the automatic two-player test (see [The field test](development.md#the-field-test-with-a-real-partner)). `fieldtest stop` stops it, and `fieldtest learn car\|police` saves the car you sit in for it. |
| `mod coop tp` | Takes you to your partner. |
| `mod coop mark [note]` | Marks this moment in both players' logs (same as **F8**). |
| `mod coop dump` | Writes everything the mod knows right now into the log. |
| `mod coop log` | Shows where the log is, its level and its error and warning counts. |
| `mod coop log level <error\|warn\|info\|debug\|trace>` | How much goes in the log (default `debug`). |
| `mod coop log tail [lines]` | Shows the last lines of the log in the console. |
| `mod coop log new` | Starts a fresh log file. |

**Over the internet:** the easiest way is **No port forwarding** in the menu (`punch host` / `punch join`). Each player types the other's public IP (find it by searching "what is my IP"), and both start within a few seconds of each other. If that doesn't connect, the host forwards UDP 30140 (or the port they chose) on their router to their PC and allows it in the Windows firewall, and the guest joins normally. A VPN like Tailscale or ZeroTier also works. On the same network, use the host's local IP.

## Playing together

**The host's rules count for both players.** The host sets them in the menu (or with `mod coop rule`), and the guest's menu shows them. If you change them in the middle of a session, both players get a message.

| Rule | Default | What it does |
|---|---|---|
| Revive instead of dying | on | At 1 health, or when a hit would kill you, you go down instead of dying: on your knees, unable to move, for up to 45 s. If you're driving, the engine cuts out, the car brakes to a stop and you get out. As a passenger you stay in your seat. Your partner walks up to you and presses **H** to get you back up. The only ways to die are bleeding out, or having nobody left to help (your partner is down, dead or gone). Then the game's normal death goes ahead. |
| Shared wanted level | on | When your partner has more stars than you, the police are told about you too. When they lose the police, the stars you got from them go as well. Stars from your own crimes stay. |
| Friendly fire | off | Shooting or hitting your partner's stand-in hurts them in their game. |
| Share money (untested) | off | Whatever you earn, $100 or more at a time, is split: half stays with you and half goes to your partner. |

**H** is the interact key: revive your partner, get into the copy of their car beside them, or accept what your partner asks. Change it in the menu under **Settings**. To get out, use the game's own key.

The menu shows your live health and the health you'd go down at. To go down earlier, change it in **Settings** (or `settings.txt`):

- `down_health=40`: go down at 40 health instead. `0` (the default) means at 1 health. Either way, a hit that would kill you puts you down instead.
- `bleed_out=60`: how many seconds a downed player lasts (10 to 600, default 45).

### Experimental probes (save first)

Two settings try out natives nobody has confirmed in this game build. Both are **off** by default. Set them in the menu under **Settings > Experimental probes (save first)**, in `settings.txt`, or with `mod coop set` on Larp. **Save your game before you turn either on:** a wrong guess at a native's arguments can crash the game. Before each of these natives is called, the log says which one comes next and is written to disk, so after a crash the log's last line names the native. Anything that makes no sense turns the probe off for the rest of the game run.

- `companion_perschar=off|log|use` (on the host): the story companion's `PERSCHAR` lookup.
  - `log`: whenever the companion experiment finds the story's ped of the guest's character (in **watch** or **drive** mode), the mod asks the persistent-character natives about it, one at a time, at most every 30 s and 20 times a game run. It asks for the ped's index, whether that index is valid, which ped the index gives back (is it the same one?), its model and whether it's dead. The log's `perschar:` lines have the answers.
  - `use`: as `log`, and once an index has given the same ped back, it's kept in `companion.txt`. On that run and later ones, that index is tried first to find the ped, before the search by model. A ped it gives that isn't the right model is never taken.
- `follow_strict_vodka=off|log|exit|terminate` (on the guest, meant for VODKA, where a script start can't be refused): what happens to a mission script of the guest's own that the host's game isn't running.
  - The script must have started after the first comparison, been running for 3 s, and be judged a **mission** in `missions.txt` (tagged by hand or guessed). Unknown and ambient scripts are never touched. Neither are scripts the host runs, scripts that were already running at the start or have run on both games, or scripts allowed with `mod coop follow allow <hex>`.
  - Nothing happens without a fresh script list from the host, or while the guest has no player, is in a cutscene, fade, loading screen or the pause menu, or for 15 s after one. At most one script is ended every 5 s, and 30 a game run.
  - `log`: the log only says what would be ended (`vodka (log only): would end ...`). Start here.
  - `exit`: asks the script to end (`_REQUEST_THREAD_EXIT` on each of its threads), up to 3 times, 10 s apart. When it ends, the log says so and the guest gets a notice. If it doesn't, it's left running and the guest is told to leave the mission by hand.
  - `terminate`: as `exit`, then `TERMINATE_THREAD` as a last resort. This kills the script without letting it clean up, so it can leave the story in a broken state. **Save first**, and only use it on a save you can lose.

A test session: save, set `follow_strict_vodka=log` on the guest and `companion_perschar=log` on the host, play into a mission with both leads, and send both logs (look for `vodka` and `perschar:`). If `log` names only real missions, try `exit` next time.

The `mod coop probe` commands try natives that the game's code only hints at. What they found, and what was ruled out, is in [docs/game-map-notes.md](game-map-notes.md): read it before probing again. Each runs once, when typed (on VODKA: the menu's **Type a command...**, without `mod coop`), on the next frame with a player in the world. Answers go to a notice and the log's `probe` lines. **Save first:** a wrong guess at a native's arguments can crash the game.

- `probe auto` (about a minute, beside a busy road): counts the new vehicles that turn up near you with traffic on, with traffic off and with the parked-car generators off, judges each, and switches them back on. `probe stop` ends it early.
- `probe traffic off [a b]` / `probe traffic on`, `probe generators off|on [radius]`, `probe clothes`: the same probes one at a time.
- `probe native <hash> [args]`: any native of this build, with `me`, `car`, `ped` (the nearest other ped), `here`, `i:N`, `f:X`, `b:0|1`, `h:HEX` or `q:HEX` as arguments. It refuses a hash that isn't in the catalogue. For trying a new candidate without a new build.

## On VODKA (ViceHook)

With VISE, read `VODKA\gta6coop` for `mods\gta6coop` below.

- **F1** opens the menu (VODKA uses F5 to F10 itself, and Kerosene uses F2 to F4, F11 and F12). **Home** marks a moment. Change them with `menu_key` and `mark_key` in `mods\gta6coop\settings.txt`, for example `menu_key=F1` or `mark_key=End`.
- There's no console, so everything is in the menu. **Join an address...**, **Your name** and **Session code** open a field to type into: Enter to accept, Esc to cancel.
- **Type a command...** in the menu takes any command from the table below, without the `mod coop` (for example `probe clothes`). Its answer shows as a notice and in the log, and the field offers your last command again next time.
- The link is read once a frame. A loading screen pauses it, so a partner is only dropped after 2 minutes of silence (12 s under larp).
- Insert (ViceHook's hot reload) ends the session. The stand-in stays in the world until the game clears it, because natives can't be called while a plugin unloads.
- `ViceHook.log` in `mods` records whether `gta6coop.asi` loaded. The mod's own log is in `mods\gta6coop\logs`.

On Larp you can copy a new build over the old one while the game runs, and Larp swaps it within a second or so.

## The Co-op app on the phone

With [VISE](https://github.com/letilav0/VISE) installed (the VI Script Extender, which [FruitBowl](https://github.com/lethaltoast/FruitBowl) also uses), the co-op menu is an app on the game's phone:

1. Take out the phone. The home screen has a **Co-op** tile: two neon players and a pad (`mods/gta6coop/assets/phone_icon.png`).
2. Open it. The co-op menu fills the phone's screen, with your session in the bar along its top. Up and Down move, Left and Right change a value, Enter acts, as in the F1 menu.
3. **Backspace** at the top of the menu goes back to the phone's home screen. Putting the phone away closes the app.

While the app is up, only the app answers: the phone behind it and the player don't move. Each frame the mod switches off the phone's own controls (`INPUT_PHONE`, `INPUT_CELLPHONE_*`) and the play controls (`DISABLE_CONTROL_ACTION`, as VISE's own menus do), for the keyboard and every controller. The app takes its keys straight from ViceHook, so it still hears them.

**Controller:** the d-pad or left stick moves and changes a value, **A** chooses, **B** goes back. The app reads the controller two ways: from ViceHook (Xbox/XInput pads and the SDL pads it sees), and from the game's own menu controls (`GAME_MENU_*`, `SCRIPT_PAD_*`, `FRONTEND_*`, as VISE's menus read them), so any controller the game itself works with works in the app, PlayStation pads and Steam Input included. Only the phone's own back (`GAME_MENU_CANCEL`, `FRONTEND_CANCEL`) is switched off while the app is up, so B goes back in the app and doesn't put the phone away; the app reads B through `SCRIPT_RRIGHT` instead. The log says which one was heard ("controller: …"). The keys along the bottom of the app follow whichever you used last. Typing a name or an address needs the keyboard. The first time the phone would have seen one of its controls while the app is up, the log names it ("held from the phone while the Co-op app is up").

**F1** still opens the menu on the left side of the screen, for when the phone can't be used (a mission or a cutscene can take it away) or VISE isn't installed. Settings > **Co-op app on the phone (VISE)** turns the tile off and on (`phone_app=false` in `settings.txt`).

VISE knows where the phone's screen is on a 16:9 window. On a wider one (21:9, 32:9) the mod puts it in the 16:9 middle of the window. If the menu still isn't on the phone's screen, open the app and go to Settings > **Phone app screen position**: Left/Right on **Left edge**, **Top edge**, **Width** and **Height** move the menu at once, so you can line it up by eye. **Back to automatic** undoes it. It's kept as `phone_screen=x,y,w,h` (fractions of the window) in `settings.txt`.

To install VISE on VODKA:

1. Close the game and the launcher.
2. Download `VISE-Runner-Bundle-*-windows-x64.zip` from [VISE's releases](https://github.com/letilav0/VISE/releases/latest), extract it, and run `Install-VISE.cmd /install "<VODKA folder>" --no-trainer` (leave out `--no-trainer` for VISE's own trainer menu on Insert). It puts `xinput1_4.dll`, `vise_core.dll`, its own `ViceHook.dll`, `vise.ini`, `plugins\` and `scripts\` beside `vodka.exe`.
3. Move the old `mods\ViceHook.dll` out of `mods` (for example to `mods_disabled_external\`), so only VISE's ViceHook loads.
4. Move `gta6coop.asi` and `gta6coop.pdb` from `mods` into `plugins`. The mod's settings and logs then live in `VODKA\gta6coop\` (beside VISE's `ViceHook.dll`): copy `mods\gta6coop\settings.txt` there to keep your settings.

`tools\test.ps1 -Install` sees `vise_core.dll` and installs into `plugins` by itself. The mod finds `vise_core.dll` in the game by itself. Its log says what it found (lines from `phone`), and why there's no tile when there isn't one. VISE's own log is `vise.log` beside `vodka.exe`.

The app is drawn as a phone screen: round corners on the glass, a status bar, a header with the icon and the page's name, full-width rows with the choice in pink and values in cyan, messages as a toast and the keys along the bottom. It needs VISE's ViceHook (its fonts, shapes and pictures); an older ViceHook gets the plain menu panel on the phone instead. `tools\preview_phone_app.py` draws a Settings page as the app lays it out, without the game (see the file for the two commands).

How it works: VISE gives native plugins the same game-UI table its Luau scripts use (`vise_core_get_gameui_api`). The mod adds the tile with `phone_app_add`, hands it the icon's pixels (`picture_rgba`, from `assets/phone_icon.rgba`, which is `phone_icon.png` unpacked), and learns of a tap from `phone_app_poll`. The game's phone has no screen for a mod's own app, so the menu is drawn over the phone's screen (`phone_screen_rect`), the way VISE's `phone_app.luau` and FruitBowl's apps do, and the phone is marked as taken (`phone_overlay_set`) while it's there. That only works under ViceHook: on larp, F7 opens the menu as before.
