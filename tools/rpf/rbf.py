"""Read and write the game's RBF0 files (the .zmt UI layouts in ui_content.rpf).

RBF0, as the files show it:
  "RBF0", then FB FF and a u16 version (1).
  An element: u16 name index (a new name is spelled out after it: u16 length,
  the bytes), then three u16s; the third is the attribute count. Then the
  attributes, then the element's content, then FF FF.
  An attribute: u16 index with its kind in the top bits (0x6000: text, a u16
  length and the bytes); a new name is spelled out as for elements.
  Content: FD FF, a u32 length and the bytes (text, with its 0), or elements.
A value: u16 index with its kind in the top bits, the name as above, then
  the value: 0x1000 (integer) and 0x4000 (double) take 8 bytes, 0x2000 and
  0x3000 (true and false) none, 0x6000 (text) a u16 length and the bytes.
Some files have no FB FF header.
Names are numbered in the order they first appear, elements and attributes alike.

  python rbf.py check <folder>        round-trips every .zmt, byte for byte
  python rbf.py xml <file.zmt>        prints it as XML
  python rbf.py build <file.xml> <out.zmt>
"""
import struct
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

MAGIC = b"RBF0"
HEADER = 0xFFFB
CLOSE = 0xFFFF
TEXT = 0xFFFD
KIND_MASK = 0xF000
# Bytes a value of each kind takes.
VALUE_SIZE = {0x1000: 8, 0x2000: 0, 0x3000: 0, 0x4000: 8}


class Value:
    def __init__(self, name, kind, raw):
        self.name = name
        self.kind = kind
        self.raw = raw


class Element:
    def __init__(self, name, extra=(0, 0)):
        self.name = name
        # The two u16s before the attribute count; kept as they were.
        self.extra = extra
        self.attrs = []  # (name, kind, value bytes)
        self.content = []  # Element or bytes (text, with its 0)


class Reader:
    def __init__(self, data):
        if data[:4] != MAGIC:
            raise ValueError("not RBF0")
        self.d = data
        self.at = 4
        self.names = []

    def u16(self):
        v = struct.unpack_from("<H", self.d, self.at)[0]
        self.at += 2
        return v

    def u32(self):
        v = struct.unpack_from("<I", self.d, self.at)[0]
        self.at += 4
        return v

    def take(self, n):
        b = self.d[self.at:self.at + n]
        if len(b) != n:
            raise ValueError(f"short read at {self.at:#x}")
        self.at += n
        return b

    def name(self, index):
        if index == len(self.names):
            self.names.append(self.take(self.u16()).decode("ascii"))
        elif index > len(self.names):
            raise ValueError(f"name {index} before {len(self.names)} at {self.at:#x}")
        return self.names[index]

    def read(self):
        first = self.u16()
        version = None
        if first == HEADER:
            version = self.u16()
            first = self.u16()
        root = self.element(first)
        if self.at != len(self.d):
            raise ValueError(f"{len(self.d) - self.at} bytes after the root")
        return version, root

    def element(self, index):
        if index & KIND_MASK:
            raise ValueError(f"element index {index:#x} at {self.at - 2:#x}")
        e = Element(self.name(index))
        a, b, count = self.u16(), self.u16(), self.u16()
        e.extra = (a, b)
        for _ in range(count):
            raw = self.u16()
            kind, ai = raw & KIND_MASK, raw & ~KIND_MASK
            name = self.name(ai)
            if kind == 0x6000:
                value = self.take(self.u16())
            elif kind in VALUE_SIZE:
                value = self.take(VALUE_SIZE[kind])
            else:
                raise ValueError(f"attribute kind {kind:#x} at {self.at - 2:#x}")
            e.attrs.append((name, kind, value))
        while True:
            t = self.u16()
            if t == CLOSE:
                return e
            if t == TEXT:
                e.content.append(self.take(self.u32()))
            elif t & KIND_MASK:
                kind = t & KIND_MASK
                if kind == 0x6000:
                    name = self.name(t & ~KIND_MASK)
                    e.content.append(Value(name, kind, self.take(self.u16())))
                    continue
                if kind not in VALUE_SIZE:
                    raise ValueError(f"value kind {kind:#x} at {self.at - 2:#x}")
                name = self.name(t & ~KIND_MASK)
                e.content.append(Value(name, kind, self.take(VALUE_SIZE[kind])))
            else:
                e.content.append(self.element(t))


class Writer:
    def __init__(self):
        self.out = bytearray(MAGIC)
        self.names = {}

    def name(self, name, kind=0):
        if name in self.names:
            self.out += struct.pack("<H", self.names[name] | kind)
        else:
            i = len(self.names)
            self.names[name] = i
            b = name.encode("ascii")
            self.out += struct.pack("<HH", i | kind, len(b)) + b

    def write(self, version, root):
        if version is not None:
            self.out += struct.pack("<HH", HEADER, version)
        self.element(root)
        return bytes(self.out)

    def element(self, e):
        self.name(e.name)
        self.out += struct.pack("<HHH", e.extra[0], e.extra[1], len(e.attrs))
        for name, kind, value in e.attrs:
            self.name(name, kind)
            if kind == 0x6000:
                self.out += struct.pack("<H", len(value))
            self.out += value
        for c in e.content:
            if isinstance(c, Element):
                self.element(c)
            elif isinstance(c, Value):
                self.name(c.name, c.kind)
                if c.kind == 0x6000:
                    self.out += struct.pack("<H", len(c.raw))
                self.out += c.raw
            else:
                self.out += struct.pack("<HI", TEXT, len(c)) + c
        self.out += struct.pack("<H", CLOSE)


def load(path):
    return Reader(Path(path).read_bytes()).read()


def dump(version, root):
    return Writer().write(version, root)


# XML: attributes as they are; text without its 0 (a text with no 0 is
# marked rbf-raw="1"); the two extra u16s as rbf-extra="a,b" when not 0,0.
def typed_text(kind, raw):
    if kind == 0x1000:
        return str(struct.unpack("<q", raw)[0])
    if kind == 0x4000:
        return repr(struct.unpack("<d", raw)[0])
    return ""


def typed_raw(kind, text):
    if kind == 0x1000:
        return struct.pack("<q", int(text))
    if kind == 0x4000:
        return struct.pack("<d", float(text))
    return b""


def plain(b):
    """Whether XML keeps these bytes as they are: no control characters but
    tab and newline, no CR, no leading or trailing space."""
    return all(c >= 0x20 or c in (9, 10) for c in b) and b == b.strip(b" ")


def to_xml(e):
    x = ET.Element(e.name)
    for name, kind, value in e.attrs:
        # Typed attributes read "rbf:<kind>:<value>"; text ones as they are.
        x.set(name, value.decode("latin-1") if kind == 0x6000 else f"rbf:{kind:#x}:{typed_text(kind, value)}")
    if e.extra != (0, 0):
        x.set("rbf-extra", f"{e.extra[0]},{e.extra[1]}")
    for c in e.content:
        if isinstance(c, Element):
            x.append(to_xml(c))
        elif isinstance(c, Value):
            v = ET.SubElement(x, c.name)
            v.set("rbf-kind", f"{c.kind:#x}")
            if c.kind == 0x1000:
                v.set("value", str(struct.unpack("<q", c.raw)[0]))
            elif c.kind == 0x4000:
                v.set("value", repr(struct.unpack("<d", c.raw)[0]))
            elif c.kind == 0x6000:
                v.set("value", c.raw.decode("latin-1"))
        else:
            t = ET.SubElement(x, "rbf-text")
            body = c[:-1] if c.endswith(b"\0") else c
            if not c.endswith(b"\0"):
                t.set("rbf-raw", "1")
            if plain(body):
                t.text = body.decode("latin-1")
            else:
                t.set("rbf-hex", body.hex())
    return x


def from_xml(x):
    extra = tuple(int(v) for v in x.get("rbf-extra", "0,0").split(","))
    e = Element(x.tag, extra)
    for k, v in x.attrib.items():
        if k == "rbf-extra":
            continue
        if v.startswith("rbf:0x"):
            _, kind, text = v.split(":", 2)
            kind = int(kind, 16)
            e.attrs.append((k, kind, typed_raw(kind, text)))
        else:
            e.attrs.append((k, 0x6000, v.encode("latin-1")))
    for c in x:
        if c.get("rbf-kind"):
            kind = int(c.get("rbf-kind"), 16)
            raw = b""
            if kind == 0x1000:
                raw = struct.pack("<q", int(c.get("value")))
            elif kind == 0x4000:
                raw = struct.pack("<d", float(c.get("value")))
            elif kind == 0x6000:
                raw = c.get("value").encode("latin-1")
            e.content.append(Value(c.tag, kind, raw))
        elif c.tag == "rbf-text":
            b = bytes.fromhex(c.get("rbf-hex")) if c.get("rbf-hex") is not None else (c.text or "").encode("latin-1")
            e.content.append(b if c.get("rbf-raw") else b + b"\0")
        else:
            e.content.append(from_xml(c))
    return e


def main(argv):
    if len(argv) >= 2 and argv[0] == "check":
        good = bad = 0
        for p in sorted(Path(argv[1]).rglob("*.zmt")):
            data = p.read_bytes()
            if data[:4] != MAGIC:
                continue
            try:
                version, root = Reader(data).read()
                again = dump(version, root)
                xml = ET.tostring(to_xml(root))
                again2 = dump(version, from_xml(ET.fromstring(xml)))
                if again != data or again2 != data:
                    raise ValueError("differs after a round trip")
                good += 1
            except Exception as err:  # noqa: BLE001 - report every file
                bad += 1
                if bad <= 15:
                    print(f"{p}: {err}")
        print(f"{good} round-tripped, {bad} failed")
        return 1 if bad else 0
    if len(argv) == 2 and argv[0] == "xml":
        version, root = load(argv[1])
        x = to_xml(root)
        if version is not None:
            x.set("rbf-version", str(version))
        ET.indent(x)
        sys.stdout.write(ET.tostring(x, encoding="unicode") + "\n")
        return 0
    if len(argv) == 3 and argv[0] == "build":
        x = ET.parse(argv[1]).getroot()
        v = x.attrib.pop("rbf-version", None)
        version = int(v) if v is not None else None
        Path(argv[2]).write_bytes(dump(version, from_xml(x)))
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
