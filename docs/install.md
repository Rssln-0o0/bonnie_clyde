# Install, update or switch loaders

[First session](guide.md) · [Connection fixes](guide.md#connection-troubleshooting) · [Rollback](#roll-back)

**Start with a working game and loader.** B&C is a two-player free-roam mod for Windows. It supplies neither the game nor its launcher. Close the game completely and back up saves and the B&C data folder. The game can autosave money and world changes. Keep backups outside every active mods folder.

## Choose the right download

Use the same **binary ZIP** on both PCs. Pick the version in the release title and check its file list. A source ZIP is for developers. The bot, connection helper, debug symbols and SDK files are unnecessary for ordinary play.

| What you have | What to do |
|---|---|
| v0.3.0 archive | Stay on this archive together or upgrade together. It uses protocol 10. Follow the instructions bundled with that release. |
| v0.4.0 ViceHook candidate containing `bc_coop.asi` | Use the ViceHook row below. For the legacy Larp adapter, rename a copy of the ASI to bc_coop.dll and use the Larp row. This package needs ViceHook. |
| v0.4.0 universal candidate containing `bonnie-clyde/bc_coop.dll`, `mod.toml` and `icon.svg` | Choose one row per PC. Mixed loaders are a test scenario. Start with matching loaders if you can. |

[Download v0.4.0 RC2](https://github.com/Rssln-0o0/bonnie_clyde/releases/tag/rc-0.4.0-2) for community testing. Check the [release list](https://github.com/Rssln-0o0/bonnie_clyde/releases) for public packages. Never substitute a DLL from a different release.

## Fresh installation

Extract the ZIP to a temporary folder first. Find the folder used by the launcher you actually start. If you already play through ViceHook, keeping it is the simplest upgrade.

| How you start the game | What to install | Default menu |
|---|---|---|
| VODKA with ViceHook | Put `bc_coop.asi` **beside** `ViceHook.dll`, usually in `VODKA\mods\`. With the universal package only, copy its DLL and rename the copy to `bc_coop.asi`. | F1 |
| VODKA standalone | Copy only the universal `bc_coop.dll` to `mods\` beside `vodka.exe` or `vodka-znver5.exe`. This path does not require ViceHook. Use windowed or borderless mode. | F1 |
| WingVIn | Copy the entire universal `bonnie-clyde` folder into the configured Mods directory. The final path must end in `Mods\bonnie-clyde\mod.toml`. Keep the icon and DLL beside it. Enable Bonnie & Clyde in the launcher. | F6 |
| Larp | Copy only `bc_coop.dll` to the runner's mods directory, usually `bin\mods\`. Enable mods in the runner. | F7 |

In File Explorer turn on **View → Show → File name extensions** before renaming a DLL. The filename must end in exactly `.asi` or `.dll`. A file named `bc_coop.asi.dll` will still load as a DLL.

**Install one copy per PC.** Check extra mod directories, old `plugins` folders and launcher-managed copies. Move old B&C plugins and the W0 probe out of the search paths. Disable other co-op mods such as Wanted Together or SixM for this test. Leave unrelated loader files alone.

## Update on the same loader

1. Disconnect, exit the game and save a copy of your working plugin, data folder and saves separately.
2. Replace the plugin in its existing location. For WingVIn replace the complete plugin folder, then check its enable switch again. Preserve the separate data folder.
3. Start in free roam. Your saved key overrides the default. In RC2 and newer, compare the **version and protocol** at the bottom of both menus. RC1 and older builds may show only a version. Check **Diagnostics → Session compatibility** for the full build comparison after joining.
4. If the old version still appears, check the launcher path and duplicate plugins. A restart is required after changing loaders. Never hot-reload standalone VODKA.
5. Saved switches win over new defaults. For fresh synchronization preferences use **Advanced → Synchronization → Restore sync defaults** if available. Recheck both players' options before reconnecting. Leave experimental payments off for the first session.

## Switch loaders or move to another game installation

Switching changes where the plugin lives and may change where settings are read. A loader update by itself does not upgrade B&C.

| From | Where to look for existing data |
|---|---|
| ViceHook | The `bc_coop` folder beside `ViceHook.dll`, commonly `mods\bc_coop\` |
| VODKA standalone | The `bc_coop` folder next to the mod DLL |
| WingVIn | The loader's B&C data directory, usually `.pengvin\data\bonnie-clyde\` |
| Larp | The runner's data directory for `bc_coop`. Look for the folder containing its settings and logs. |

1. Back up the old data directory privately. Move the old plugin outside all loader paths. For example, switching from ViceHook to standalone means removing the B&C ASI before copying the universal DLL. Other mods may still need ViceHook.
2. Install the target row above. Launch once, open the menu, then exit. Find the new data directory. If both modes use the same location, leave it intact.
3. Start with fresh settings if you suspect a problem. To keep preferences, back up the destination first and copy only your own `settings.txt` and, if present, `extras.txt` with the game closed. Do not transfer logs, automatic test files or saves. Settings may contain private codes, recent addresses and custom keys. Never send them to another player.
4. Standalone VODKA also checks the older `bc_coop\settings.txt` beside the executable when its new file is absent. This import only covers settings. Other migrations are manual.
5. Recheck the menu key, character, session code, appearance support and network address. A saved F1 can still open the menu after moving to a loader whose default is F6. If a key conflicts, change it under **Advanced → Settings and controls**.

## If the menu is missing

- Confirm the game starts with the loader and without B&C first. Check the **active** installation, extension, loader enable switch and duplicate copies.
- With ViceHook, confirm the ASI sits beside the loaded ViceHook DLL. With WingVIn, check for a doubled `bonnie-clyde\bonnie-clyde` directory. On standalone VODKA try borderless mode.
- Try your previous key. To reset a bad binding, close the game and move your backed-up settings file out of the data folder temporarily. Keep it for rollback.
- If the game crashes, stop testing. Return to a known working configuration before changing network settings.

## Roll back

Close the game, remove the candidate plugin or WingVIn plugin folder and restore the previous plugin and its matching settings. Restore both players to the same release. Removing the mod cannot undo in-game purchases, damage or payments. Keep save recovery separate from plugin rollback.

[Next, connect with a friend](guide.md)
