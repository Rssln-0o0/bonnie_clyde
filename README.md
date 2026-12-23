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

One player hosts. The other joins by address. Take Jason and Lucia out for a drive, rob a pawn shop, raid a camp or see how long you can lose the police together. The connection is peer-to-peer over UDP. You don't need a dedicated server.

Bonnie & Clyde continues **[Wanted Together (gta6coop)](https://github.com/TalonEye/gta6coop) by TalonEye**. Our focus is cooperative free roam. Story missions are outside the scope of this project.

> [!WARNING]
> **0.1.0 is an experimental target.** The combined changes still need build and gameplay validation. Expect desync, crashes and possible persistent changes to money or world objects. Back up both saves and use separate test saves. Play only with someone you trust.

## What to try

| Activity | What the mod attempts to share | What to watch for |
|---|---|---|
| Driving | Vehicles, seats, damage, doors and nearby traffic | Doubled cars, seat swaps or snapping |
| Combat | Weapons, suppressor state, enemy targets and host-observed hits | Different shot sounds, missed damage or enemies ignoring one player |
| Police chases | Wanted information, nearby officers and pursuit vehicles | Each game can still dispatch its own police |
| Shops, camps and outposts | Broken objects, emptied containers and pickups | Scripted safes and simultaneous looting can diverge |
| Fencing | Combined loot totals and a matching partner payment | Manual entry required. A wallet change cannot identify a Buck Me transaction with certainty |
| Recovery | Automatic retries, fresh player snapshots and sync warnings | Pending deposits and previous object history do not survive a full disconnect |

## Installation

Use the **same archive on both PCs**, including the build identifier. Check [Releases](https://github.com/Rssln-0o0/bonnie_clyde/releases) for an experimental ZIP. If none is listed, there is no public binary yet. The automatically generated source archives do not contain the mod.

1. Close the game. Back up your save and any existing `gta6coop` installation, including its settings.
2. Install the mod for your runner using the table below. Use only one location.
3. Launch the game and load a save in free roam, away from an active mission or cutscene.

| Runner | Files and location | Default menu |
|---|---|---|
| VODKA with [ViceHook](https://github.com/ACDevkit/vicehook) | Copy `gta6coop.asi` and the matching `gta6coop.pdb` to `VODKA\mods\` | F1 |
| VODKA with VISE | Use `VODKA\plugins\` instead | F1 |
| Larp | Rename `gta6coop.asi` to `gta6coop.dll` and place it in the runner's mods directory, typically `bin\mods\` | F7 |

The original filenames and console prefix remain for compatibility. **Do not load both Bonnie & Clyde and Wanted Together.** Avoid running another multiplayer mod in the same session. The optional `coop-bot.exe` is a development tool.

To uninstall, close the game and remove the installed mod and its PDB. Restore your previous files if needed. Removing the mod cannot reverse changes the game has already saved.

## Play together

1. In **Customization**, set your name and choose Auto, Jason or Lucia. Auto follows your save. The role setting does not switch your actual protagonist. For a first test, use different protagonists.
2. In **Connect**, both players enable **Free Roam** and enter the same private session code. Leave experimental overrides off.
3. The host selects **Host a session**. The guest chooses **Join by address**. On the same LAN, use the host's displayed address. On a virtual LAN, use the host's virtual adapter address. The default port is **UDP 30140**.
4. For a direct internet connection, the host may need UDP forwarding. You can also try **Direct connection (NAT punch)** together. If joining fails, check the address, port, firewall and code on both PCs.
5. Meet within **250 m**. Open **Diagnostics → World sync** and check the negotiated channels before starting a robbery.

The shared street stays active until you move beyond 320 m. Map tracking works farther away. On ViceHook the overhead tag shows name, health and distance up to 120 m when visible. Larp uses a panel fallback.

> [!IMPORTANT]
> The story guard covers known mission scripts only. On VODKA, detection can end the co-op session after a mission starts. Avoid story triggers. Never rely on the guard to protect a save.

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

Each carrier records their **own current total** in the console. For two bags worth $3,000 combined, enter `mod coop loot bags 2 3000`. Repeating this replaces your previous entry. Both players see the combined total.

Fence your bags in-game and enter `mod coop loot fence` before the game pays you. The mod watches for a single matching increase in your character's money. If detected, the intended result is $3,000 each. Declaring bags alone does not award cash. Only one batch per carrier can be pending.

Use `mod coop loot status` to check totals or `mod coop loot cancel` to stop watching an unmatched deposit. Fees, spending, equal unrelated earnings or a separate bank balance can cause missed or incorrect credits. The ledger does not transfer physical bags. Read the [robbery and payment notes](docs/p2-robberies.md) before testing.

## Report a problem

Mark the moment, then use **Diagnostics → Save session snapshot** on both PCs. [Open a playtest report](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with the build identifiers, runner, host and guest roles, location, actions and what each player saw. Include the state age and position error if possible.

ViceHook logs are normally under `VODKA\mods\gta6coop\logs\`. With VISE check `VODKA\gta6coop\logs\`. **Redact IP addresses, session codes, usernames and private paths.** Share only relevant excerpts. Keep saves and crash dumps private.

## Development

The Windows workspace uses Rust 1.88 or newer. From the repository root, run these checks and build commands when ready.

```powershell
cargo clippy --workspace --all-targets --locked
cargo test --workspace --locked
cargo build --release --locked -p gta6coop -p coop-bot
```

For ViceHook, copy `target\release\gta6coop.dll` as `gta6coop.asi`. Give both players the same compiled files. The [integrated playtest plan](docs/p3-ui-recovery.md) covers the menu, reconnects and diagnostics. See also [weapon sync](docs/p0-weapons.md), [shared world boundaries](docs/p1-free-roam.md) and [robberies](docs/p2-robberies.md).

## Credits

- **[TalonEye](https://github.com/TalonEye)** and the original contributors created [Wanted Together](https://github.com/TalonEye/gta6coop), including the two-player networking, player replication, runner support and testing tools. This project started from [commit c42d524](https://github.com/TalonEye/gta6coop/commit/c42d524). The [original README](UPSTREAM.md) is preserved for reference.
- **[Rssln-0o0](https://github.com/Rssln-0o0)** maintains Bonnie & Clyde and its free-roam changes.
- See [Attribution](ATTRIBUTION.md) for SixM, TideOPL, RAGEngineer and contributors, DejaVu fonts and the applicable notices.

Distributed under [GPL-3.0-or-later](LICENSE). This is an unofficial fan project, independent of Rockstar Games, Take-Two Interactive and the upstream developers.
