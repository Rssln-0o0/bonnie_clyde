# Bonnie & Clyde v0.4.0 community validation

Check the footer on both PCs. RC2 should show v0.4.0-rc.2 and Protocol 11 together, once per menu and text editor. Compare the exact archives as well. Use one coordinated test round. The maintainer assigns rows from [the matrix](p8-matrix.csv) across volunteers who already have a working installation. Each pair only runs its assigned rows. Keep the filled-in copy private. No account, uploads or coordinator service are required.

## Before playing

1. Use a backed-up disposable save. Stay in free roam. Stop if the game crashes, hangs, shows graphical instability, or changes a save unexpectedly.
2. Set A and B once per pair. Record the exact B&C package revision and actual loader versions in the two build and loader columns. Use the same mod build on both PCs. A WingVIn ABI number alone cannot identify the installed launcher version.
3. A row specifies who hosts. Swap the host for the return run, even on identical runtimes. Use a fresh session for each row. For high-latency tests, assign A and B at random. Try direct UDP where reachable and Radmin separately. Keep unavailable routes marked blocked. Do not infer a VPN from the report's UDP label.
4. Before the test, compare the same idle scene with B&C disabled, v0.3.0 where compatible and the candidate. Keep graphics settings and frame cap fixed. Mark unavailable controls explicitly. Record frame times, CPU, private memory, handles and threads locally. Do not share process lists or desktop screenshots.

## One route for both views

At each checkpoint compare what A and B see. Record the first divergence using the step number, the action and a short description. Use pass, fail or blocked for each view and ledger column. Never enter names, addresses, codes, account balances, detailed locations or raw logs.

1. Join, meet on foot, turn away and return. Check both replicas, names, distance, health, appearance and ping. Open and close the menu. Check input, alerts, ALT+TAB and recording if available.
2. Walk, sprint and stop. Compare a personal vehicle, its supported parts and plate. Enter, swap driver and passenger, drive fast, brake and exit.
3. Try suppressed and ordinary shots, melee and one explosion. Check wanted response, NPC targets, visible hits and damage once per action.
4. Break a display case, open a safe, collect a bag and clear a raid. Try a second pickup. Compare both ledgers before and after depositing and after a delayed payout if supported. Explicitly mark unavailable game integration blocked. A packet counter cannot prove a bank credit.
5. Check guard warnings and recovery without progressing a story mission. Check death, revival, a loading transition, a brief connection interruption and a manual resync. Confirm both views recover without repeated damage or credits.
6. Save a report on both PCs before leaving. Leave deliberately and confirm no automatic rejoin, stray replica or frozen controls. Recheck idle resource use. After a failed join export immediately before retrying.

## Reports

Open **Diagnostics > Recovery and feedback > What gets exported?**, then **Save local diagnostics**. The mod creates a numbered file in its local logs folder. Export works while logging is off. The last snapshot survives session cleanup in memory until another session replaces it or the process exits. A crash can lose that snapshot. Raw log sharing is separate.

Review files before sharing. Keep run labels outside the files, for example R01/host.txt and R01/guest.txt. Fill in the report columns with role labels only. Compare locally from the repository root with Python 3.

~~~powershell
python tools/compare_reports.py R01/host.txt R01/guest.txt
~~~

The tool reads schema 3 only. It checks roles, version, protocol and known build mismatches. It cannot establish that two reports came from the same session. Confirm the assigned label and exact build separately. Reports summarize each local session. RTT percentiles use up to 128 recent samples. Sequence gaps include late traffic. Sync recoveries and network reconnects are different counters. A saved snapshot describes the capture instant, even after disconnect.

## Extended checks and release decision

- R41–R44 cover the long-distance pair. Compare routes only when both succeeded.
- R45–R46 each require two continuous hours. Repeat the route, sample resources every 15 minutes and again after leaving. Compare against the controls. Watch for sustained growth, stuck threads and frame-time spikes.
- R47 requires 20 complete joins and leaves. Alternate host, reuse the port and check cleanup after every cycle. Keep the first and last report pairs and any failure pair.
- Record pass only when both views and ledgers agree, required duration or cycles complete, and no blocker remains. Record blocked when evidence is missing. A reproducible crash, hang, leaked worker, persistent one-way visibility, duplicated damage or reward, save corruption, private report data or repeatable idle regression blocks promotion. Keep repro steps and repeat affected rows after fixes.

## Maintainer checks without a game

~~~powershell
cargo test --offline -p coop-net --test stability
python -B tools/test_compare_reports.py
~~~

The stability test uses two local UDP endpoints across threaded and frame-polled modes. To lengthen the first threaded cycle, set BC_SOAK_SECONDS to the desired duration in seconds in a temporary shell. Loopback verifies transport behavior only. Keep every live row pending until the corresponding evidence arrives.
