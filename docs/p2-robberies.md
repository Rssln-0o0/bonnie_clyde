# P2 robbery and raid synchronization

Use separate test saves and a trusted partner. The game can autosave world changes and credits. Session data is cleared on disconnect. The mod does not undo game damage or money.

## Shared containers

Free Roam is automatic. In v0.4.5 RC1 a nearby guest can report a lock change for a known door. The host checks the door and reads back the result. A changed flag alone cannot establish physical passage or a scripted unlock. Inside the shared area, a player can report changes to nearby non-pickup objects. This uses the same object listing as the other free-roam features. The host reuses its existing scan. The guest scans at most every 300 ms when entity handles are available.

Each PC records an initial baseline. A new broken or fully looted state within 16 m is sent to the partner. The receiving PC checks player proximity, model and position within 20 cm in three dimensions. Ambiguous matches are skipped. It attempts native fragment breakage or the fully looted flag up to three times. Old packets cannot refill containers. Each PC remembers up to 512 changed sites for that session. This covers map objects at shops, camps and outposts that expose these flags. Unrelated nearby props can also qualify.

This is best-effort convergence. Simultaneous interactions can still reward both games before a report arrives. No inventory is removed. A scripted safe, separate door animation, glass pane, disappearing object or custom reward script may not expose either flag. A whole fragment break can look different from a single broken pane. An object must be observed before and after its change. Independent pickup claims and host door synchronization still use P1.

### Pickup priority and recovery

For nearby ordinary pickups the host assigns priority within 3 m, with ties going to the host. Priority stays with that player until they leave 4 m or the reservation expires. A link interruption releases temporary reservations. This cannot prevent simultaneous scripted rewards. Each peer periodically resends a nearby change from the current session to cover lost updates.

## Shared totals and delayed payment

Automatic credits default to off. Both players must enable them under Advanced → Synchronization before connecting to use the fence command. Balance sampling alone does not award money. An interrupted batch can leave a read-only reminder under Diagnostics → Recovery and feedback while the session remains open. Never re-enter a deposit until both balances are checked.

The local SDK has no verified native bag counter or Buck Me transaction identifier. Use the co-op console for the two missing signals. Only the carrier records their own loot. For two bags worth $3,000 in total, use these steps.

1. Enter `mod coop loot bags 2 3000`. Update this with your current count and combined value whenever they change. Repeating a total replaces it. Both players see the sum in the co-op HUD. Use `mod coop loot bags 0 0` to clear your carried amount.
2. Fence your bags through the game. Enter `mod coop loot fence` at deposit, before the payment arrives. Each player can have one pending batch. This moves only that carrier's recorded total into the pending amount. No cash is created by either command.
3. Keep the session connected. The seller watches for a single exact increase of $3,000 in GET_PED_MONEY. The game determines the delay. That gain bypasses the optional 50/50 split. A normal deposit yields $3,000 to the seller through the game and one $3,000 credit to the partner through SET_PED_MONEY. This runs independently of the standard money sharing switch.
4. Use `mod coop loot status` to inspect totals. If a pending amount is wrong or the sale was canceled, use `mod coop loot cancel` before a match and record the correct totals again. Canceling does not restore the carried count or change cash.

The sender repeats the deposit until the partner has seen the amount. A matching payment is acknowledged once per batch. A matching balance increase already seen by the partner during that batch suppresses an extra write. A failed write verification blocks further automatic credits for that session. Never assume an unreadable write failed. Check balances before repeating a sale.

The balance comparison cannot distinguish unrelated equal income, fees, multiple payments combined into one update, simultaneous spending or a bank balance that never appears in ped money. It can miss a payment or match the wrong gain. It cannot independently authenticate the partner's wallet. Only use this with a trusted partner. The shared counter does not grant physical inventory, permit one player to fence the other's physical bags, or authorize a scripted interaction. No pending payments survive disconnection.

## Integrated validation

- Start with both save balances recorded. Test host and guest breaking cases separately. Check an adjacent identical case and another floor. Compare the sites log on both PCs.
- Empty a safe or camp container. Attempt a second use, leave and return, then repeat with both players interacting at once. Record any item granted twice and whether the door, contents and interaction each synchronized.
- Record two bags worth $3,000 and a separate $500 bag on the other player. Check three bags and $3,500 on both HUDs. Repeat a command. Fence the two bags. Check the $500 remains carried.
- Check no early payment. Compare the actual Buck Me notification, both balances and loot logs. Repeat with classic sharing enabled and disabled, then swap carriers. Test spending, identical unrelated earnings, dropped packets and disconnection.
- Check that a second session starts empty and that old receipts never apply to the new partner.
