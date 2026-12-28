<p align="center">
  <img src="assets/artwork/final.png" alt="Bonnie &amp; Clyde artwork" width="360">
</p>

<h1 align="center">Bonnie &amp; Clyde</h1>

<p align="center"><em>“Some day they'll go down together”</em></p>
<p align="center">Two-player free roam for Grand Theft Auto VI on PC</p>

<p align="center">
  <a href="https://github.com/Rssln-0o0/bonnie_clyde/releases">Releases</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#play-together">Play together</a> ·
  <a href="#report-a-problem">Report a problem</a> ·
  <a href="#credits">Credits</a>
</p>

One player hosts. The other joins by address. Take Jason and Lucia out for a drive, rob a pawn shop, raid a camp or see how long you can lose the police together. The connection is peer-to-peer over UDP. You don't need a dedicated server for direct play.

**[Play together for the first time](docs/guide.md)** · **[Can't connect? Find your symptom](docs/guide.md#connection-troubleshooting)**

Bonnie & Clyde continues **[Wanted Together (gta6coop)](https://github.com/TalonEye/gta6coop) by TalonEye**. Our focus is cooperative free roam. Story missions are outside the scope of this project.

> [!WARNING]
> **v0.3.0 uses protocol 10.** Both PCs need the same build. Expect desync, crashes and possible persistent changes to money or world objects. Back up both saves and use separate test saves. Play only with someone you trust.

## v0.3.0 · Free Roam and sync recovery

Use **Host a session** and **Join a friend** over LAN, Radmin VPN or a reachable internet address. Compare the version at the bottom of both menus before connecting.
Free Roam is automatic. Use **Diagnostics → World sync** to check both players' replicas and outfit negotiation. Older Classic clients get basic player and vehicle replication. Use the same build for shared world features and mission alerts.

**[Download v0.3.0](https://github.com/Rssln-0o0/bonnie_clyde/releases/download/latest/bonnie-clyde-v0.3.0.zip)** · [Release notes](RELEASE.md) · [Connection checklist](RELEASE.md#connectivity-checklist)

Choose **Host a session** or **Join a friend**. Hosts can share the address for their network. Failed joins now give a next step, and you can export diagnostics after disconnecting. Manual NAT punch, optional address discovery and private pairing are under **Connect → Advanced**. No public pairing service is included.

## Standalone menu

Open it with **F1** on VODKA, **F7** on Larp, or **right shoulder + D-pad left**. The ViceHook overlay uses a custom sunset banner, rounded selection rows and controller hints. Larp uses its built-in panel renderer. No in-game app or UI watchers are needed.

## Appearance and personal cars

Both players should install the same build. Protocol 9 clients, including 0.1.1, cannot join.

For outfit and vehicle customization sync, use ViceHook 0.31.0 on both PCs. In 0.3.0, check **Advanced → Synchronization → Sync outfits & vehicle parts** on both PCs. Earlier builds put this switch under **Advanced → Experimental features**. This option defaults on when supported. Saved preferences are preserved. Keep **Partner vehicles** enabled for vehicle parts. The mod tries to mirror Jason and Lucia’s wearable items and the driver’s compatible paint, wheels and other installed parts. Hair depends on what the game reports. Tattoos and some clothing details may differ between players.

Vehicle identity, early plate copying and short parking retention are part of the vehicle sync path. Drive your personal car to share it. A stopped car already visible to your partner can stay nearby for up to 90 seconds, within 80 metres of the driver. This does not synchronize garage lists, ownership, purchases or the position of an unattended car. See the [two-player test checklist](docs/appearance-vehicles.md) before testing on a save you care about.

## Offline performance

With no session and the menu closed, the mod listens for shortcuts and skips normal game-state sampling. Explicit tests and post-session cleanup can still run. A newly attached controller may take up to half a second to register.

See the [0.3.0 release notes](RELEASE.md) for changes and limitations. Please compare the same route with the plugin disabled and enabled before hosting.

## What to try

| Activity | What the mod attempts to share | What to watch for |
|---|---|---|
| Driving | Vehicles, seats, damage, doors and nearby traffic | Doubled cars, seat swaps or snapping |
| Combat | Weapons, suppressor state, enemy targets and host-observed hits | Different shot sounds, missed damage or enemies ignoring one player |
| Police chases | Wanted information, nearby officers and pursuit vehicles | Each game can still dispatch its own police |
| Shops, camps and outposts | Broken objects, emptied containers and pickups | Scripted safes and simultaneous looting can diverge |
| Fencing | Manual shared totals and optional partner credit (off by default) | Manual entry required. A wallet change cannot identify a Buck Me transaction with certainty |
| Recovery | Automatic retries, fresh player snapshots and sync warnings | Pending deposits and previous object history do not survive a full disconnect |

## Installation

Use the **same archive on both PCs**, including the build identifier. Choose **bonnie-clyde-v0.3.0.zip** in [release assets](https://github.com/Rssln-0o0/bonnie_clyde/releases/latest). The automatically generated source archives do not contain the mod.

1. Close the game. Back up your save and any existing `bc_coop` installation, including its settings.
2. Install the mod for your runner using the table below. Use only one location.
3. Launch the game and load a save in free roam, away from an active mission or cutscene.

| Runner | Files and location | Default menu |
|---|---|---|
| VODKA with [ViceHook](https://github.com/ACDevkit/vicehook) | Copy `bc_coop.asi` to `VODKA\mods\` | F1 |
| VODKA with VISE | Use `VODKA\plugins\` instead | F1 |
| Larp | Rename `bc_coop.asi` to `bc_coop.dll` and place it in the runner's mods directory, typically `bin\mods\` | F7 |

Remove older co-op plugins before installing. The new runtime directory is `bc_coop`. Start with fresh settings. The console prefix stays `mod coop`. **Do not load both Bonnie & Clyde and Wanted Together.** Avoid running another multiplayer mod in the same session. The optional `bc_coop_bot.exe` is a development tool.

To uninstall, close the game and remove the installed mod and any matching optional debug symbols. Restore your previous files if needed. Removing the mod cannot reverse changes the game has already saved.

## Play together

**Same home?** Use the same home network. **Different homes?** If neither of you has set up the router for the game, try joining the same private Radmin VPN network first. [Step-by-step guide](docs/guide.md#first-game).

1. **Both players** open **Connect** and set the same private **Session code**. On older builds with a **Free Roam** switch, both players should turn it on. In **Customization**, choose different protagonists for the first test.
2. **Host** selects **Host a session → Address to share**. Send the full Wi-Fi, Ethernet or Radmin address privately to your friend.
3. **Friend** selects **Join a friend**, types the address exactly as received and presses Enter. The code goes in **Session code**, not in the address field.
4. When both menus say **Connected**, meet within **250 m**. Check **Diagnostics → World sync** before starting a robbery.

**Using the older v0.2.0 ZIP?** The guest option is **Join by address...**. Use the host's **LAN address** or read the host's address from Radmin VPN. [See the v0.2.0 instructions](docs/guide.md#playing-on-v020).

**Still waiting?** Check that only one person is hosting and that the address is for the network you both use. [Find your error and what to try next](docs/guide.md#connection-troubleshooting). v0.3.0 also offers [advanced networking](docs/p2-network.md) for players running a private coordinator.

The shared street stays active until you move beyond 320 m. Map tracking works farther away. On ViceHook the overhead tag shows name, distance and smoothed round-trip ping above the health bar when your partner is visible within 120 m. A missing sample shows as **-- ms**. Larp uses a panel fallback.

Your partner can use the game’s car door and seat animation when entering a nearby, slow vehicle. A confirmed seat can still snap into place when joining late, moving away quickly or recovering from a failed animation. Use matching builds on both PCs.

> [!IMPORTANT]
> The story guard covers known mission scripts only. Detected missions pause gameplay sync until both players return to free roam. Avoid story triggers. Never rely on the guard to protect a save.

### Synchronization and recovery

Before hosting or joining, open **Advanced → Synchronization**. Both players must allow a feature for it to run in Free Roam. In 0.3.0, shared channel preferences persist across restarts. Automatic fence credits require fresh consent each run. Disable one at a time to isolate a problem. Turning off partner vehicles hides the partner replica while they ride. Disabling street replication also disables shared NPC damage.

The host periodically sends the nearby NPC and vehicle list, including an empty street. High latency reduces the number of entities sent. A persistent on-foot replica fault can trigger a refresh. In **Diagnostics → Recovery and feedback**, use **Refresh partner on foot** for the character or **Resync nearby world** for the street and nearby site records. Allow a few seconds for packets to arrive. Neither action teleports a player or repeats a payout.

The host gives the nearer player temporary priority over ordinary pickups. Both games can still collect before the update arrives. Nearby broken and emptied objects are checked again during the session. Scripted safes and rewards may bypass these checks.

### Default controls

| Action | Input |
|---|---|
| Open or close the menu | F1 on VODKA, F7 on Larp, or right shoulder + D-pad left |
| Navigate and confirm | Arrow keys and Enter, or D-pad and A |
| Back | Backspace or B |
| Revive, ride or accept | H |
| Ping | J |
| Mark a problem in both logs | Home on VODKA, F8 on Larp |

The menu requests exclusive gameplay input while open, including text entry. **The world keeps running.** Find cover before opening it during combat. Bindings are under **Advanced → Settings and controls**.

### Loot and fencing

In **Partner actions → Loot and fencing**, choose **Set my bag count and value**. Each carrier records their **own current total**. For two bags worth $3,000 combined, enter `2 3000`. Enter `0 0` to clear your bags. The console equivalent is `mod coop loot bags 2 3000`. Repeating this replaces your previous entry. Both players see the combined total.

**Automatic fence credits are off by default.** The mod counts balance changes for diagnostics. A balance change alone does not identify a sale. For a first test, leave credits and ordinary earnings splitting off. Compare both balances with the actual notification.

For a payout test on separate saves, both players must enable **Advanced → Synchronization → Automatic fence credits** before connecting. Fence your bags in-game and select **Watch my fence payment** (`mod coop loot fence`) before the game pays you. The mod watches for a single matching increase in your character's money. If detected, the intended result is $3,000 each. Declaring bags alone does not award cash. Only one batch per carrier can be pending.

Check **Combined** or use `mod coop loot status` to check totals or **Cancel payment watch** (`mod coop loot cancel`) to stop watching an unmatched deposit. Fees, spending, equal unrelated earnings or a separate bank balance can cause missed or incorrect credits. The ledger does not transfer physical bags. After a link loss, check **Last interrupted loot** in Recovery and feedback. This local reminder expires when the session ends. Verify both balances before re-entering totals. Deposits are never automatically restored after disconnect. Read the [robbery and payment notes](docs/p2-robberies.md) before testing.

## Report a problem

Mark the moment on both PCs. Choose **Diagnostics → Recovery and feedback → Export anonymous report** to write `bc_coop_diagnostics.txt` beside the logs. The file contains sync status and counters without names, addresses, balances or coordinates. Each export replaces the previous report. **Save session snapshot** writes more detail to the private log. [Open a playtest report](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with the build identifiers, runner, host and guest roles, location, actions and what each player saw. Include the state age and position error if possible.

ViceHook logs are normally under `VODKA\mods\bc_coop\logs\`. With VISE check `VODKA\bc_coop\logs\`. **Redact IP addresses, session codes, usernames and private paths.** Share only relevant excerpts. Keep saves and crash dumps private.

## Next release · 0.3.0

We will use v0.3.0 reports to prioritize failed joins, crashes and recovery. See the [0.3.0 roadmap](ROADMAP.md).

## Development

The Windows workspace uses Rust 1.88 or newer. From the repository root, run these checks and build commands when ready.

```powershell
cargo clippy --workspace --all-targets --locked
cargo test --workspace --locked
cargo build --release --locked -p bc_coop -p bc_coop_bot -p coop-net
```

For ViceHook, copy `target\release\bc_coop.dll` as `bc_coop.asi`. Give both players the same compiled files. The [integrated playtest plan](docs/p3-ui-recovery.md) covers the menu, reconnects and diagnostics. See also [weapon sync](docs/p0-weapons.md), [shared world boundaries](docs/p1-free-roam.md) and [robberies](docs/p2-robberies.md).

## Credits

- **[TalonEye](https://github.com/TalonEye)** and the original contributors created [Wanted Together](https://github.com/TalonEye/gta6coop), including the two-player networking, player replication, runner support and testing tools. This project started from [commit c42d524](https://github.com/TalonEye/gta6coop/commit/c42d524). See the [original README](https://github.com/TalonEye/gta6coop/blob/c42d524/README.md) and [upstream notes](UPSTREAM.md).
- **[Rssln-0o0](https://github.com/Rssln-0o0)** maintains Bonnie & Clyde and its free-roam changes.
- See [Attribution](ATTRIBUTION.md) for credits and licensing notices for SixM, TideOPL, RAGEngineer and contributors.

Distributed under [GPL-3.0-or-later](LICENSE). This is an unofficial fan project, independent of Rockstar Games, Take-Two Interactive and the upstream developers.
