# Bonnie & Clyde roadmap

The [release list](https://github.com/Rssln-0o0/bonnie_clyde/releases) shows what is publicly available. A candidate is a build prepared for testing.

## v0.3.0 baseline

Two-player free roam, weapon and vehicle synchronization, nearby shared activities, recovery tools and interface preferences. Uses protocol 10.

## v0.4.5 RC1

The [community route](docs/p5-v045.md) covers boarding, driving interruptions, movement, shared access, robbery outcomes and reconnects with roles reversed. Live validation remains open. [Release notes](RELEASE.md)

## v0.4.0 candidate

| Area | Included in development builds | Evidence still needed |
|---|---|---|
| Network | Protocol 11, adaptive buffering, movement prediction and recovery | Long-distance sessions, role reversal and loading transitions |
| Combat | Historical hit checks and duplicate suppression | Combat, wanted levels and damage on both PCs |
| Loaders | ViceHook ASI, standalone VODKA, WingVIn and Larp adapters | Live installation, unload and mixed-loader checks |
| Customization | Negotiated outfit, vehicle part and plate support | Visual parity on each supported build |
| Diagnostics | Local reports, paired comparison and version plus protocol footer | Reports from real sessions and display checks |

## Before stable release

- Complete the [community validation plan](docs/p8-validation.md) for the configurations advertised.
- Compare frame times, memory and cleanup with the previous version. Investigate one-way visibility, crashes, duplicate damage or payments and save issues.
- Repeat failed checks after corrections. Publish only the combinations backed by evidence.

## Future work

Further cosmetic coverage, NPC synchronization and paired animations remain candidates. Support for an official PC port depends on its runtime and available modding interfaces. No release date or compatibility guarantee is implied.
