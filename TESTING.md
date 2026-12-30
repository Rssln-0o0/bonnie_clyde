# Test a candidate with a friend

For normal play use the [install guide](docs/install.md) and [first session](docs/guide.md). Volunteers can cover a single assigned scenario. You do not need the bot, SDK, source tree or a hosted service.

## Five-minute check

1. Back up saves. Confirm both menus show the same version and protocol. Record both loaders, their versions and the ZIP name privately.
2. Meet on foot away from story triggers. Confirm both people see each other, the correct role, health, distance and movement.
3. Drive, swap seats and stop. Compare one outfit, a vehicle detail and a suppressed shot. Avoid testing payments on a primary save.
4. Open and close the menu and return after switching windows. Check control returns to the game. Note whether the footer fits and appears once, including when entering an address.
5. Save [local reports](docs/guide.md#report-a-problem) before disconnecting. Swap host and guest. If a problem repeats, record the first action that caused it and what each player saw.

Stop on a crash, hang, unexpected save change or repeated credits. Never post saves, dumps, codes or raw logs.

## Extended validation

Use the [community procedure](docs/p8-validation.md) and [blank CSV](docs/p8-matrix.csv) for role swaps, direct and VPN routes, longer play and repeated joins. Profiles in automated tests simulate capabilities. Only a live run can establish gameplay compatibility.

## Developer checks

[Build instructions](docs/development.md) · [ViceHook test host](tools/vicehook-smoke/README.md) · [Combat](docs/p3-combat.md) · [Appearance and vehicles](docs/appearance-vehicles.md)

From the repository root, compare two reviewed schema 3 reports locally.

~~~powershell
python tools/compare_reports.py host.txt guest.txt
~~~

Keep run labels outside the files. The tool cannot prove the pair came from the same session. A report mismatch is a reason to check the ZIP and retry with both PCs on the same build.
