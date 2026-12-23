"""Guess script names: words from many sources, singly and in pairs/triples, matched by joaat."""
import re, sys, pathlib, collections
M = 0xffffffff
def step(h, s):
    for c in s:
        h = (h + c) & M; h = (h + (h << 10)) & M; h ^= h >> 6
    return h
def fin(h):
    h = (h + (h << 3)) & M; h ^= h >> 11; return (h + (h << 15)) & M
work = pathlib.Path(sys.argv[1])
want = {}
for line in open(work / "script_names.tsv"):
    h, e, n = (line.rstrip("\n").split("\t") + [""])[:3]
    want[int(h, 16)] = (e, n)
srcs = [pathlib.Path(p) for p in sys.argv[2:]]
words = collections.Counter()
known = set()
for h, (e, n) in want.items():
    for x in (e, n):
        if x and not re.fullmatch(r"[0-9a-f]{16}", x): known.add(x)
whole = set(known)
for p in srcs:
    files = [p] if p.is_file() else [f for f in p.rglob("*") if f.is_file() and f.stat().st_size < 64 << 20]
    for f in files:
        b = f.read_bytes().lower()
        for m in re.finditer(rb"[a-z][a-z0-9_]{1,40}", b):
            s = m.group().decode(); whole.add(s)
            for t in re.split(r"[_0-9]+", s):
                if 2 <= len(t) <= 14: words[t] += 1
print(len(whole), "whole strings,", len(words), "words", file=sys.stderr)
found = {}
def hit(h, s):
    if h in want and h not in found: found[h] = s; print("  ", s, file=sys.stderr)
for s in whole: hit(fin(step(0, s.encode())), s)
top = [w for w, _ in words.most_common(6000)]
# known script names split into parts are good prefixes (compoundkolt..., front...)
pre = set(top[:1500])
for k in known:
    for i in range(3, len(k)): pre.add(k[:i])
pre = sorted(pre)
tb = [w.encode() for w in top]
for sep in (b"", b"_"):
    for a in pre:
        ha = step(0, a.encode() + sep)
        for w in tb:
            hit(fin(step(ha, w)), a + sep.decode() + w.decode())
print(len(found), "new", file=sys.stderr)
with open(work / "script_names2.tsv", "w") as o:
    for h, s in sorted(found.items(), key=lambda x: x[1]): o.write(f"{h:08x}\t{want[h][0]}\t{s}\n")
