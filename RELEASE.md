## 0.1.1 Experimental · Offline performance

This prerelease targets stuttering reported with **0.1.0** while playing solo, including before hosting or joining a session. You can test the main change without a partner.

> [!WARNING]
> Back up your saves and use separate test saves. Crashes, desync, duplicate loot and persistent changes to money or objects are possible. Avoid story missions. Play only with a trusted partner using the **same release ZIP**.

### What changed

- With no session and the menu closed, the mod skips player and vehicle snapshots, weapon sampling, story scans, HUD resets and routine settings comparisons. Menu shortcuts, requested tests and unfinished cleanup can still run.
- The experimental VISE phone app starts **off on every launch**, including upgrades from 0.1.0. The normal co-op menu still works. To try the phone, enable **Advanced → Settings and controls → VISE phone app (this launch)**. Restart the game to fully unload any hooks after testing it.
- The phone app no longer installs UI watchers when VISE is missing. Render-target monitoring starts only on an explicit glass test.
- Disconnected controllers are checked twice a second. Connected controllers still respond every frame.
- Active-session timing logs now include menu and phone work. The network protocol remains **9**.

### Install or update

1. Close the game. Download **`bonnie-clyde-v0.1.1.zip`** from the assets below. The source archives do not contain the plugin.
2. Replace the previous plugin. Install **one copy** of `bc_coop.asi` in `VODKA\mods\` for ViceHook or `VODKA\plugins\` for VISE. For Larp, rename it to `bc_coop.dll` and use `bin\mods\`. Leave other multiplayer mods disabled. The bot is optional.
3. Load a free-roam save. Open the menu with **F1** on VODKA or **F7** on Larp. Leave automatic fence credits off for initial testing.

### Help us verify frame pacing

Compare the same route and graphics settings with the mod disabled, then with 0.1.1 enabled and no session. Try opening and closing the menu, hosting alone, and leaving the session. If you have a partner, try connecting and disconnecting too.

In a simulated test, 1,000 offline ticks with the menu closed made zero calls through the game native invocation API. **In-game FPS improvements have not been verified.** [Report your results](https://github.com/Rssln-0o0/bonnie_clyde/issues/new/choose) with your runner and version, controller status, session state, average FPS, and any frame-time spikes. Include 1% lows if available. Redact addresses, session codes and personal paths before posting logs.

Thanks to **[TalonEye](https://github.com/TalonEye)** and the [Wanted Together contributors](https://github.com/TalonEye/gta6coop) for the original co-op framework. Maintained by [Rssln-0o0](https://github.com/Rssln-0o0). See `ATTRIBUTION.md` and `LICENSE` in the archive.
