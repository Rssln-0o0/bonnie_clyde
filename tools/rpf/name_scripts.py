import re, sys, pathlib
def joaat(s):
    h = 0
    for c in s.lower().encode():
        h = (h + c) & 0xffffffff; h = (h + (h << 10)) & 0xffffffff; h ^= h >> 6
    h = (h + (h << 3)) & 0xffffffff; h ^= h >> 11; h = (h + (h << 15)) & 0xffffffff
    return h
work = pathlib.Path(sys.argv[1]); exe = pathlib.Path(sys.argv[2])
want = {}
for line in open(work / "prog_hashes.txt"):
    h, e = line.split(); want[int(h, 16)] = e
cands = set()
pat = re.compile(rb"[A-Za-z0-9_@\-\.]{3,64}")
for f in list((work / "raw").rglob("*.zscript")) + [exe] + list((work / "common").rglob("*.meta")):
    for m in pat.finditer(f.read_bytes()):
        s = m.group().decode()
        cands.add(s); cands.add(s.split(".")[0])
# UTF-16 strings in exe
for m in re.finditer(rb"(?:[A-Za-z0-9_][\x00]){3,64}", exe.read_bytes()):
    cands.add(m.group().decode("utf-16le"))
found = {}
for s in cands:
    h = joaat(s)
    if h in want and h not in found: found[h] = s.lower()
print(len(cands), "candidates;", len(found), "of", len(want), "scripts named", file=sys.stderr)
with open(work / "script_names.tsv", "w") as o:
    for h, e in sorted(want.items(), key=lambda x: found.get(x[0], "~")):
        o.write(f"{h:08x}\t{e}\t{found.get(h, '')}\n")
