import json, re, sys, pathlib
api = pathlib.Path(sys.argv[1])
names = {}
for m in re.finditer(r"pub const (\w+): u64 = (0x[0-9a-f]+);", (api / "natives.rs").read_text(encoding="utf-8")):
    names.setdefault(int(m.group(2), 16), m.group(1))
out = {}
pat = r'hash: (0x[0-9a-f]+), rva: (0x[0-9a-f]+), args: "([^"]*)"'
for m in re.finditer(pat, (api / "catalog.rs").read_text(encoding="utf-8")):
    h, rva = int(m.group(1), 16), m.group(2)
    nm = names.get(h, "N_%016x" % h)
    out[f"{nm}({m.group(3)})"] = {"rva": rva}
json.dump({"natives": out}, open(sys.argv[2], "w"))
print(len(out), sum(1 for k in out if not k.startswith("N_")))
