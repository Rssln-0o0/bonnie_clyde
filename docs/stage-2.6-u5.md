# Stage 2.6 U5 | Independent wearable item sync

> **Earlier development reference.** This page records the build or experiment named below. For current [installation and migration](install.md), [first session](guide.md) or [candidate validation](p8-validation.md), follow the linked guides.

This is development source. The existing Stage 2.5 archive predates this work.

## Runtime and ownership

On the first script tick, B&C checks for the equip native and one matching executable image of build 1794606036 (1.0.2.1). The six required entry points must match their expected signatures on executable pages. The checks repeat when the script thread changes. Incompatible runtimes omit the outfit capability. The ASI path continues using the optional ViceHook exports. No change to protocol 11, vehicle providers or user preferences.

Each client publishes supported worn item keys for Jason or Lucia. Only matching remote stand-ins are eligible for edits. The built-in provider checks incoming keys against the target body, submits one resource request at a time and waits across script ticks for up to six seconds. It checks the resulting outfit for up to one second after an edit. A timeout consumes a retry. Only confirmed additions may be removed. The existing two attempts per item and periodic reconciliation apply. Switching outfits, losing the replica, stale state, story holds and disconnects cancel pending work. Cancellation stops future edits. It cannot undo an operation already accepted by the game.

The provider reads game-owned records using bounded copies. Calling matched internal functions still depends on the game ABI and timing. Incorrect assumptions can crash the process. A match on disk does not guarantee the same mapping at runtime. No inventory, save or local player mutation is intended. Test with trusted peers and backed-up saves.

## Coverage and evidence

- U5.0 and U5.1 cover source attribution, the runtime gate and capability negotiation. See ATTRIBUTION.md.
- U5.2 and U5.3 cover enumeration, direct record keys, fallback construction and validation against the target body. Protocol 11 allows up to 64 unique clothing items. Unsupported key variants can be skipped.
- U5.4 through U5.6 cover asynchronous streaming, application, removal, retries and cancellation. The built-in path verifies the exact key before recording ownership.
- U5.7 covers hair and accessories only when they are keyed equipment. Tattoos, makeup, facial morphs, standalone colour layers, dirt and wetness have no dedicated provider.
- U5.8 includes synthetic record and queue tests, an offline image check, and bidirectional UDP tests with simulated loader profiles. Runtime and performance acceptance remain open.

## Live checks

1. Open Diagnostics > Customization. Record the runtime and Outfit provider. With Built-in 1.0.2.1, run Check local look and car in solo free roam for both characters. Compare rebuilt counts before and after changing one item. No keys are printed. A collection copy alone does not enable sync.
2. With the same development revision on both PCs, check the negotiated outfit channel. Start with a hat, then a top, trousers, shoes and a hairstyle. Observe both directions. Check the original local character remains untouched.
3. Change the outfit during streaming. Separate, reconnect, force a replica refresh and return from a story hold. Verify no obsolete edit, duplicate accessory or default body removal.
4. Repeat with WingVIn, VODKA and Larp, then mix a built-in provider with a supported ASI peer. Disable sync on one peer and verify edits stop. Compare frame times at idle, during outfit changes and while driving. Check the appearance report for built-in confirmations and failures.
5. For vehicles see [Stage 2.6 U6](stage-2.6-u6.md). Do not promote this feature on the basis of offline tests alone.
