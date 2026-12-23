"""Map the game's natives by topic, for co-op work.

The game registers its natives in blocks, one per script-command file, and
within a block the handlers are laid out in alphabetical order of their real
names. So an unnamed native sits between two named ones, and its real name
falls between theirs: "SET_VEHICLE_CAN_BREAK < ? < SET_VEHICLE_DENSITY..."
is most likely a SET_VEHICLE_C* or SET_VEHICLE_D* native.

Reads the larp-mod-api catalogue (every registered native: hash, handler,
argument slots, stub or not) and its names, and the natives this mod already
calls, and writes docs/game-map.md.

    python tools/map_natives.py
"""

import re
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
API = ROOT / "vendor" / "larp-mod-api" / "src"
MOD = ROOT / "mods" / "gta6coop" / "src"
OUT = ROOT / "docs" / "game-map.md"

# A gap this big between handlers starts a new block.
BLOCK_GAP = 0x20000

# Topic: (name, why it matters for co-op, pattern on the native's name or,
# for an unnamed one, on its bracketing names).
TOPICS = [
    ("network", "The game's own multiplayer layer: whether any of it is live",
     r"NETWORK|NET_|GAMER|SESSION|TUNABLE"),
    ("population", "What the guest's own game spawns, and how to stop or steer it",
     r"DENSITY|POPULATION|AMBIENT|SCENARIO|GENERATOR|CLEAR_AREA|ROAD|PED_PATH|DISPATCH|RANDOM_|BUDGET|NON_CREATION|POP_"),
    ("spawning", "Making copies: peds, vehicles, objects, models",
     r"CREATE_|CLONE_|DELETE_|REQUEST_MODEL|HAS_MODEL|MODEL_|SPAWN"),
    ("ped looks", "Clothes and appearance, so copies match the host's",
     r"OUTFIT|CLOTH|COMPONENT|VARIATION|APPEARANCE|META_PED|_PROP|HEAD_|HAIR|EMOTIONAL_PRESET"),
    ("vehicle state", "Paint, damage, doors, lights, siren, mods of a copied vehicle",
     r"VEHICLE_(C|D|E|L|M|S|T|W)|MOD_|LIVERY|COLOU?R|TINT|DIRT|MUD|SIREN|HORN|RADIO"),
    ("ped state", "What a copied ped is doing: health, armour, weapon, stance, ragdoll",
     r"PED_(HEALTH|ARMOUR|ARMOR|WEAPON|RAGDOLL|STAMINA|CONFIG|MOVE|MOTION|STANCE|DRUNK|DEAD|INJURED)|WEAPON|AMMO|RAGDOLL"),
    ("tasks and anims", "Replaying what the host's peds do",
     r"^TASK_|ANIM|SEQUENCE|SCENARIO_TASK|PLAY_ENTITY"),
    ("world state", "Clock, weather, interiors, doors, map state the two games must share",
     r"CLOCK|WEATHER|WIND|RAIN|SNOW|TIME|INTERIOR|DOOR_SYSTEM|IPL|MAP_ENTITY|PROP_SET|ENTITY_SET|ZONE"),
    ("missions and scripts", "Which scripts and missions run, and their state",
     r"SCRIPT|THREAD|MISSION|STORY|CUTSCENE|SAVEGAME|CHECKPOINT|REPLAY"),
    ("player and law", "Wanted level, crime, law, player control, respawn",
     r"PLAYER|WANTED|LAW|CRIME|POLICE|ARREST|RESURRECT|RESPAWN|CONTROL"),
    ("blips and ui", "Map blips, markers and on-screen messages for the other player",
     r"BLIP|WAYPOINT|GPS|UILOG|HUD|UIAPP|PROMPT"),
    ("entities", "Reading and moving entities: coords, velocity, ownership, decors",
     r"ENTITY|DECOR|ATTACH"),
]


def read_names():
    names = {}
    text = (API / "natives.rs").read_text(encoding="utf-8")
    for m in re.finditer(r"pub const (\w+): u64 = (0x[0-9a-f]+);", text):
        names.setdefault(int(m.group(2), 16), m.group(1))
    return names


def read_catalog():
    pat = r'hash: (0x[0-9a-f]+), rva: (0x[0-9a-f]+), args: "([^"]*)", result: "([^"]*)", stub: (\w+)'
    text = (API / "catalog.rs").read_text(encoding="utf-8")
    return sorted(
        (int(m.group(2), 16), int(m.group(1), 16), m.group(3), m.group(4), m.group(5) == "true")
        for m in re.finditer(pat, text)
    )


def used_by_mod():
    used = set()
    for f in MOD.rglob("*.rs"):
        text = f.read_text(encoding="utf-8")
        used.update(re.findall(r"nat!\([^,]+,\s*([A-Z_][A-Z0-9_]+)", text))
        used.update(re.findall(r'\("([A-Z_][A-Z0-9_]+)",\s*n::', text))
    return used


def main():
    names = read_names()
    cat = read_catalog()
    used = used_by_mod()

    def key(s):
        return s.lstrip("_")

    # Blocks, then each unnamed native bracketed by its named neighbours.
    blocks, cur = [], []
    for row in cat:
        if cur and row[0] - cur[-1][0] > BLOCK_GAP:
            blocks.append(cur)
            cur = []
        cur.append(row)
    blocks.append(cur)

    entries = []  # (rva, hash, args, result, stub, name, prev, next)
    for b in blocks:
        named = [(i, names[row[1]]) for i, row in enumerate(b) if row[1] in names]
        for i, (rva, h, a, r, s) in enumerate(b):
            nm = names.get(h, "")
            prev = "" if nm else next((n for j, n in reversed(named) if j < i), "")
            nxt = "" if nm else next((n for j, n in named if j > i), "")
            entries.append((rva, h, a, r, s, nm, prev, nxt))

    by_topic = defaultdict(set)
    for e in entries:
        nm, prev, nxt = e[5], e[6], e[7]
        for tid, _, pat in TOPICS:
            p = re.compile(pat)
            if (nm and p.search(key(nm))) or (not nm and (p.search(key(prev)) or p.search(key(nxt)))):
                by_topic[tid].add(e)

    stubs = sum(1 for e in entries if e[4])
    named_count = sum(1 for e in entries if e[5])
    lines = [
        "# Map of the game's natives for co-op",
        "",
        "Generated by `tools/map_natives.py` from the larp-mod-api catalogue: do not edit by hand. What it",
        "means for co-op is in `docs/game-map-notes.md`.",
        "",
        f"The build registers {len(entries)} natives in {len(blocks)} blocks: {named_count} have a name,",
        f"{len(entries) - named_count} do not, and {stubs} are stubs (they only answer a constant and do nothing).",
        "",
        "**Reading an unnamed row.** Inside a block the handlers are in alphabetical order of their real names,",
        "so an unnamed native's real name falls between its two named neighbours. `SET_VEHICLE_CAN_BREAK < ? <",
        "_SET_VEHICLE_DENSITY_MULTIPLIER_CAP` is a `SET_VEHICLE_C*` or `SET_VEHICLE_D*` native. Some names in the",
        "catalogue are made up (they start with `_`) and can be out of order, so a bracket is a strong hint, not",
        "a fact.",
        "",
        "**Arguments.** `i` 32-bit, `f` float, `b` byte, `q` 64-bit (often a pointer for an answer), `v` 16 bytes",
        "(a vector or an entity guid), `?` not read. **used** marks natives this mod already calls.",
        "",
    ]
    for tid, title, _ in TOPICS:
        rows = sorted(by_topic[tid])
        live_named = [e for e in rows if e[5] and not e[4]]
        unnamed = [e for e in rows if not e[5]]
        stubbed = [e for e in rows if e[4]]
        lines += [
            f"## {tid.capitalize()}",
            "",
            title + ".",
            "",
            f"{len(live_named)} named and live, {len(unnamed)} unnamed, {len(stubbed)} stubs.",
            "",
            "| Handler | Hash | Args | Result | Name, or where its name falls | |",
            "|---|---|---|---|---|---|",
        ]
        for rva, h, a, r, s, nm, prev, nxt in rows:
            what = f"`{nm}`" if nm else f"{prev or '(start)'} < ? < {nxt or '(end)'}"
            mark = "stub" if s else ("used" if nm in used else "")
            lines.append(f"| {rva:#09x} | `{h:016x}` | {a or '-'} | {r or '-'} | {what} | {mark} |")
        lines.append("")
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {OUT}: {sum(len(v) for v in by_topic.values())} rows")
    for tid, _, _ in TOPICS:
        rows = by_topic[tid]
        print(f"  {tid:22} {sum(1 for e in rows if e[5] and not e[4]):4} named live  "
              f"{sum(1 for e in rows if not e[5]):4} unnamed  {sum(1 for e in rows if e[4]):3} stubs")


if __name__ == "__main__":
    main()
