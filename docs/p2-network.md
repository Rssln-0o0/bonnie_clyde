# Optional internet assistance

Ordinary Host, Join and NAT punch still work without external services. Assisted pairing requires compatible builds on both PCs. The v0.3.0 release uses protocol 10. Development builds of v0.4.0 require [protocol 11](p3-combat.md) on both PCs for every route. The assisted transport adds its own envelope, so an ordinary Join cannot connect to an assisted host.

For a first game on Wi-Fi, Ethernet or Radmin VPN, use [the regular connection guide](guide.md) instead. Open **Connect → Advanced** for these settings.

## Manual NAT punch

Agree on a session code and exchange your public IPv4 addresses privately. In **Connect → Advanced**, the host selects **Host with NAT punch** and enters the guest’s public address. The guest selects **Join with NAT punch** and enters the host’s public address at the same time. Include the port after a colon if it differs from 30140. If your router changes the port or there is no response, try the regular Radmin steps or private pairing below.

## Choose a mode

| Connect menu | What to configure | Who receives traffic |
|---|---|---|
| Host with STUN | BC_STUN on the host | The chosen STUN servers receive Binding requests. Share the observed endpoint privately with a friend using **Join a friend**. |
| Host or Join via coordinator | BC_COORDINATOR and BC_PAIR_KEY on both PCs | A private service exchanges observed peer addresses. Both players try direct UDP first. |
| Assisted pairing with fallback | Also set BC_RELAY=1 on both PCs and the service | The service may forward game traffic if direct communication fails. |

Set variables before starting the game or launcher. In PowerShell, assignments using `$env:` apply to the current process and its children. Restart an already-running launcher so it inherits the values. Use numeric IPv4 addresses and ports. No service runs automatically.

## Check an observed address

Set `BC_STUN` to one or two comma-separated IPv4:port endpoints of STUN servers you trust and are authorized to use. For comparison use different server IPs. The following addresses are documentation examples. Replace them before use.

```powershell
$env:BC_STUN = '192.0.2.10:3478,198.51.100.10:3478'
```

Select **Connect → Advanced → Host with STUN** or run `mod coop discover`. This opens an ordinary hosting session. Read **Observed IPv4** under **Connect → Advanced**. The observation is from the actual game socket and can change over time. A destination-dependent mapping may make this address unusable for your friend.

The client checks the response source, transaction ID and IPv4 XOR-MAPPED-ADDRESS using [RFC 8489](https://www.rfc-editor.org/rfc/rfc8489.html#section-14.2). It tries four times and refreshes after 45 seconds. No reply means the mapping is unknown. Comparing two observations does not classify firewall filtering or implement all [RFC 5780 behavior tests](https://www.rfc-editor.org/rfc/rfc5780.html#section-4.3). STUN is optional during coordinated pairing and never redirects gameplay.

## Set up the private service

1. Run `bc_pair` on a trusted, reachable machine with a dedicated UDP port. Allow only that port for the service. The example uses UDP 30141. Build from the repository with `cargo build --release --locked -p coop-net --bin bc_pair` or use the packaged helper.
2. Generate a fresh random key once on the service machine. Keep it private and transfer it to the two players through a trusted channel. Use separate keys and service instances for different pairs. Keep it out of public chat, bug reports and screenshots.
3. Set the same key on each PC. Set the coordinator to the service machine's reachable IPv4 address and port. Keep all three clocks within 30 seconds of each other.
4. Select **Connect → Advanced → Host via coordinator** on one PC and **Join via coordinator** on the other. Console equivalents are `mod coop pair host` and `mod coop pair join`. The ordinary session code must match. To retry pairing, select the same assisted action again. Use **Retry last address** for ordinary joins only.
5. End the session with Disconnect. Stop the helper with Ctrl+C when finished.

Service, in PowerShell in the helper directory

```powershell
$env:BC_PAIR_KEY = .\bc_pair.exe key
# Save this value privately before starting the service.
$env:BC_RELAY = '1'  # omit for direct pairing only
.\bc_pair.exe 0.0.0.0:30141
```

Both players, before launching the game from that environment

```powershell
$env:BC_PAIR_KEY = '<same 64 hex digits>'
$env:BC_COORDINATOR = '203.0.113.10:30141'  # replace with real service
$env:BC_RELAY = '1'  # omit to prohibit forwarding
```

**Privacy and cost.** The helper is a private, single-pair UDP service. No public coordinator or relay is provided. Anyone with the key is trusted, including the operator. Frames carry a keyed integrity tag. Traffic is unencrypted. Peers and the service learn network addresses. Do not post the key, full logs or screenshots of Connect. Rotate a disclosed key. The operator bears bandwidth costs. Keep the service private and apply firewall and bandwidth limits. This is a custom UDP relay, with no TURN or TCP fallback. Networks blocking outbound UDP still need another route.

## Recovery and troubleshooting

- A healthy pair renews registration every five seconds. Entries expire after 20 seconds. An established direct route can continue through a coordinator outage. New discovery and relay forwarding need the service online.
- After six seconds without a successful round trip the guest switches paths if all three participants allow relay. The host follows authenticated guest traffic. The guest retries the alternate path every six seconds until replies resume or the session ends. A changed mapped port updates routing. A changed process identity requires a fresh game handshake.
- **No authenticated reply** means check the service address, key, clock and UDP access. **Waiting for peer** means the other slot has no current registration. Verify the players selected opposite roles. **Registration stale** means the last service response is at least 20 seconds old.
- **Diagnostics → Network** shows RTT variation, gaps in player state sequence numbers, timeouts and recoveries. Sequence gaps can include reordered packets. The last disconnect reason stays local. **Diagnostics → Recovery and feedback → Save local diagnostics** includes counters from the current or most recently ended session. Export before starting another session.
- For field testing, compare direct, assisted and VPN joins with the same mod and runner versions. Record time to join, selected route, round trips, state gaps and recovery after a short outage. Check both ends after a restart and a deliberate leave. Local simulations cannot establish internet success rates.
