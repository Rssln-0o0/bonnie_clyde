# Bonnie & Clyde · 0.3.0 roadmap

## 1. Make connections more reliable

- Reproduce failed joins over LAN, Radmin VPN and direct internet connections. Record handshake retries, packet loss and reconnect times separately for host and guest.
- Fix UDP port binding and retry behavior. Investigate the intermittent fixed-port connection timeout. Distinguish a busy port, wrong session code, incompatible protocol and unreachable peer in the UI.
- Improve network adapter selection and hole punching. Evaluate automatic NAT traversal before committing to a relay service.
- Check that losing connectivity briefly restores the session and that intentionally leaving ends it cleanly.

## 2. Keep sync changes focused

Prioritize problems caused by delayed or missing packets. Discard stale updates, refresh partner and vehicle state after reconnects and prevent duplicate replicas during recovery. Defer broader work on combat, police, robberies and animation until the connection layer is reliable.

## 3. Simplify the menus

Make the active adapter, address and port easy to find in Connect. Show connection progress, a useful failure reason and a retry action. Keep ping, packet loss and the last disconnect reason together in Diagnostics. Exclude private addresses and session codes from shared reports.

## When to move on

Repeat host and guest sessions on LAN, VPN and direct internet routes. Compare join success and recovery times with 0.2.0. Check dropped packets, brief outages, port conflicts and deliberate disconnects. Document any network setups that still require a VPN before shifting the main focus back to gameplay sync.
