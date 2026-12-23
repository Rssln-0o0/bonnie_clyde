import re, sys, pathlib, collections
M = 0xffffffff
def step(h, s):
    for c in s:
        h = (h + c) & M; h = (h + (h << 10)) & M; h ^= h >> 6
    return h
def fin(h):
    h = (h + (h << 3)) & M; h ^= h >> 11; return (h + (h << 15)) & M
work = pathlib.Path(sys.argv[1])
want = set(int(l.split()[0], 16) for l in open(work / "prog_hashes.txt"))
known = dict(l.rstrip("\n").split("\t") for l in open(work / "all_script_names.tsv"))
want -= set(int(h, 16) for h in known)
names = list(known.values())
# family prefixes: prefixes shared by 2+ known names
cnt = collections.Counter(n[:i] for n in names for i in range(4, len(n)))
fams = sorted(p for p, c in cnt.items() if c >= 2)
fams = [p for p in fams if not any(q != p and q.startswith(p) and cnt[q] == cnt[p] for q in fams)]
words = collections.Counter()
for f in sys.argv[2:]:
    for m in re.finditer(rb"[a-z]{3,12}", pathlib.Path(f).read_bytes().lower()): words[m.group().decode()] += 1
top = [w.encode() for w, _ in words.most_common(1500)]
print(len(fams), "families", len(want), "unnamed", file=sys.stderr)
found = {}
for p in fams:
    hp = step(0, p.encode())
    for a in top:
        ha = step(hp, a)
        h1 = fin(ha)
        if h1 in want and h1 not in found: found[h1] = p + a.decode(); print(" ", found[h1], file=sys.stderr)
        for b in top:
            h = fin(step(ha, b))
            if h in want and h not in found: found[h] = p + a.decode() + b.decode(); print(" ", found[h], file=sys.stderr)
with open(work / "script_names3.tsv", "w") as o:
    for h, s in sorted(found.items(), key=lambda x: x[1]): o.write(f"{h:08x}\t{s}\n")
print(len(found), "new", file=sys.stderr)
