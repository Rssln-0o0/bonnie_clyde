# Bonnie & Clyde · 0.3.0 roadmap

## 1. Make connections more reliable

- Reproduce failed joins over LAN, Radmin VPN and direct internet connections. Record handshake retries, packet loss and reconnect times separately for host and guest.
- Verify the v0.2.5 port and retry changes on different networks. Investigate failed joins and host crashes separately.
- Compare direct and self-hosted connections. A public relay remains undecided.
- Check that losing connectivity briefly restores the session and that intentionally leaving ends it cleanly.

## 2. Keep sync changes focused

Prioritize problems caused by delayed or missing packets. Discard stale updates, refresh partner and vehicle state after reconnects and prevent duplicate replicas during recovery. Defer broader work on combat, police, robberies and animation until the connection layer is reliable.

## 3. Simplify the menus

Explore invitation codes with host approval. Preserve manual joining for LAN and VPN players and when a service is unavailable. Keep private information out of shared reports.

## When to move on

Repeat host and guest sessions on LAN, VPN and direct internet routes. Compare join success and recovery times with 0.2.5. Check dropped packets, brief outages, port conflicts and deliberate disconnects. Document any network setups that still require a VPN before shifting the main focus back to gameplay sync.
