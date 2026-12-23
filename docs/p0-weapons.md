# Free-roam weapons on protocol 8

This source revision supersedes the early P0 package. That archive lacks the changes below. Keep both players on the same revision for the eventual integrated test.

## Controls

After hosting or joining, hold the weapon and open F1 > Weapon sync. The panel shows both weapon hashes, the requested playback mode and the partner reload flag. An older peer may omit these fields.

| Menu or typed command | Effect on the other PC |
| --- | --- |
| suppressor auto | Use the game weapon-type silence flag. If unavailable, use normal playback. |
| suppressor on | Skip the replica bullet, including its sound and tracer. Use this for detachable suppressors. |
| suppressor off | Request normal shot playback even for a weapon type that reports silent. |

In the console, prefix each command with `mod coop`. The override follows the weapon hash for the session. Two copies of one model share it. Change it when removing an attachment. Leaving resets overrides.

## What to expect

The game exposes a weapon-type query. It cannot distinguish two inventory items of the same type. We have no confirmed native for reading or rendering individual attachments. The model query and reload request still need live validation. A replica without an inventory stays unarmed because equipping it can crash VODKA.

The mod sends a shot count and one aim point per update. The receiver limits playback to six audible shots per update. Packet loss can drop shots. The receiver skips replays while reloading or waiting for the right weapon. The normal on-foot replay uses zero damage. Quiet events do not decide NPC awareness, police dispatch or hit outcomes. This change does not implement vehicle shooting, ammo sharing or authoritative damage.

## Integrated validation checklist

After the project build, use the bot first. Start with an inventory-backed partner. Compare the actual held weapon and the partner panel. Pause between commands to let the game receive each state.

1. Enter `weapon`, then `aim on`. Wait for the confirmed weapon log. Enter `shoot 1`. Check for one audible replay.
2. Enter `suppressor on`, then `shoot 3`. Check for three quiet events and no replica gunfire.
3. Enter `reload`. Watch the two-second flag. Check for one request and record whether the game plays the animation. An accepted request alone does not prove it played.
4. Enter `suppressor off`, then `shoot 1`. Confirm normal playback returns. Switch weapons during a burst and check for stale shots.
5. Repeat during lag, rejoin, loading and recovery from a downed state. Confirm no delayed replay. On a bare replica expect skipped shots and no equip or reload calls.
6. Reserve the two-player session for attachment changes, role reversal and the pawn shop. Use matching log marks. Compare the weapon hashes, quiet and skipped counts, wanted stars and visible officers separately.
