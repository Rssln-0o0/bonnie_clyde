<p align="center">
  <img src="assets/artwork/final.png" alt="Bonnie &amp; Clyde artwork" width="360">
</p>

<h1 align="center">Bonnie &amp; Clyde</h1>

<p align="center"><em>“Some day they'll go down together”</em></p>
<p align="center">Two-player free roam for Grand Theft Auto VI on PC</p>

<p align="center">
  <a href="https://github.com/Rssln-0o0/bonnie_clyde/releases">Releases</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#play-together">Play together</a> ·
  <a href="#report-a-problem">Report a problem</a> ·
  <a href="#credits">Credits</a>
</p>

One player hosts. The other joins by address. Drive together, try a pawn shop robbery or escape a pursuit as Jason and Lucia. B&C is built for **two players in free roam**. Story missions are outside its scope.

> [!IMPORTANT]
> This branch describes the **v0.4.5 candidate, protocol 11**. The v0.3.0 release uses protocol 10. Both players need the same package. Check the [release title and files](https://github.com/Rssln-0o0/bonnie_clyde/releases) before installing. For RC1, download the ViceHook or Universal ZIP from the [public RC1 release](https://github.com/Rssln-0o0/bonnie_clyde/releases/tag/rc-0.4.5-1).

## Installation

| What do you need? | Start here |
|---|---|
| First installation | [Choose the right download and folder](docs/install.md#choose-the-right-download) |
| Already playing B&C | [Update without losing settings](docs/install.md#update-on-the-same-loader) |
| Moving between VODKA, WingVIn or Larp | [Switch loaders or move your installation](docs/install.md#switch-loaders-or-move-to-another-game-installation) |
| Game starts but the menu is missing | [Check the loader and binding](docs/install.md#if-the-menu-is-missing) |
| A new build causes problems | [Roll back](docs/install.md#roll-back) |

Close the game and back up saves and settings first. Use **one copy** of B&C and play with a trusted friend. A crash or autosave can affect your progress. Avoid other co-op mods and keep experimental money options off for your first game.

| Loader | File to install | Menu |
|---|---|---|
| VODKA with ViceHook | `bc_coop.asi` beside `ViceHook.dll` | F1 |
| VODKA standalone | Universal `bc_coop.dll` in `mods` beside the executable | F1 |
| WingVIn | Universal `bonnie-clyde` folder in Mods, then enable it | F6 |
| Larp | `bc_coop.dll` in the runner’s mods folder | F7 |

The dedicated ViceHook package contains only an ASI. The universal package can also run through ViceHook when its DLL is copied with the `.asi` extension. Keep the same loader if your current setup works. Existing key bindings take priority.

## Play together

1. Load a free-roam save on both PCs. Open the menu and compare the footer. **RC1** shows `v0.4.5-rc.1 | Protocol 11`. Older menus may only show the version.
2. In **Customization**, choose different characters or leave Auto selected. Under **Connect**, agree on a private session code. Match capitalization.
3. **Host** selects **Host a session → Address to share** and privately sends the complete address for the network both players use.
4. **Friend** selects **Join a friend**, enters that address and presses Enter. On the same home network choose the Wi-Fi or Ethernet address. For different homes, a shared private Radmin VPN network is an option when direct access fails.
5. Confirm both menus show **Connected**. Meet on foot within 120 metres. Check that both players can see one another before starting a robbery.

[Walk through your first session](docs/guide.md) · [Fix a failed connection](docs/guide.md#connection-troubleshooting) · [Recover a missing partner](docs/guide.md#recover-sync-without-leaving)

## What changed in v0.4.5 RC1

Passenger entry checks the requested seat and driver. Vehicle recovery, sprint smoothing, door access and robbery synchronization have been revised. Optional paired diagnostics help compare both views. [Release notes](RELEASE.md) · [Two-player test route](docs/p5-v045.md)

## Included features

- Movement buffering adapts to uneven delivery. Combat uses recent position history where available. Physical network latency still matters.
- The standalone VODKA, WingVIn and Larp paths can keep receiving packets between game frames. ViceHook processes packets during game ticks for hot-reload safety.
- Appearance, car parts and plates depend on the features available on both PCs. [Appearance and vehicle limits](docs/appearance-vehicles.md)
- **Customization → Interface** controls display preferences. The menu artwork varies by loader. The menu shows the protocol beside the version.
- **Diagnostics → Recovery and feedback** offers local reports and manual repairs.

The nearby world is shared within a limited area. Distant tracking can continue outside it. Mission detection can pause synchronization. Some scripted safes, NPC reactions, outfits and rewards can differ. [Shared world](docs/p1-free-roam.md) · [Weapons](docs/p0-weapons.md) · [Robberies and payouts](docs/p2-robberies.md) · [Combat](docs/p3-combat.md)

## Report a problem

Save reports on both PCs via **Diagnostics → Recovery and feedback → Save local diagnostics**. Inspect the numbered files in the B&C logs folder. Keep the files private. Share a redacted summary using the [playtest issue form](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose). Keep addresses, codes, usernames, raw logs, saves and crash dumps private. [Reporting guide](docs/guide.md#report-a-problem)

## Development

[Build and test](docs/development.md) · [Community checks](TESTING.md) · [Candidate notes](RELEASE.md) · [Roadmap](ROADMAP.md)

## Credits

- **[TalonEye](https://github.com/TalonEye)** and the original contributors created [Wanted Together](https://github.com/TalonEye/gta6coop), including the two-player networking, player replication, runner support and testing tools. This project started from [commit c42d524](https://github.com/TalonEye/gta6coop/commit/c42d524). See the [original README](https://github.com/TalonEye/gta6coop/blob/c42d524/README.md) and [upstream notes](UPSTREAM.md).
- **[Rssln-0o0](https://github.com/Rssln-0o0)** maintains Bonnie & Clyde and its free-roam changes.
- See [Attribution](ATTRIBUTION.md) for credits and licensing notices for SixM, TideOPL, RAGEngineer and contributors.

Distributed under [GPL-3.0-or-later](LICENSE). This is an unofficial fan project, independent of Rockstar Games, Take-Two Interactive and the upstream developers.
