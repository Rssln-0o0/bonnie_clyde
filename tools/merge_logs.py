#!/usr/bin/env python3
"""Merge the two players' gta6coop logs into one timeline.

    python tools/merge_logs.py host.log guest.log [--out merged.log] [--level debug]

Each game writes its own log with its own PC's clock. The mod measures how
far apart the two clocks are (`clock-offset` lines, from the ping round
trips) and this script uses that to put both logs on the first log's clock.
Without offset lines it falls back to the bug markers (F8) both logs hold.

The merged file starts with a summary: who played, how the clocks were
lined up, every marker, and every warning and error, then the timeline with
each line tagged by player.
"""

from __future__ import annotations

import argparse
import datetime as dt
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

LINE = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3})Z \+(\d+\.\d{3}) (ERROR|WARN |INFO |DEBUG|TRACE) (\S+)\s+(.*)$")
OFFSET = re.compile(r"offset_ms=(-?\d+) rtt_ms=([\d.]+) session=([0-9a-f]+)")
MARK = re.compile(r"MARK #(\d+) by (.+?) \((here|received)\)")
NAME = re.compile(r'settings: name "((?:[^"\\]|\\.)*)"')
SESSION = re.compile(r"session ([0-9a-f]{16})")
LEVELS = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"]


@dataclass
class Entry:
    ms: int  # Unix ms on this log's own PC
    level: str
    area: str
    text: str  # may hold several lines


@dataclass
class Log:
    path: Path
    entries: list[Entry] = field(default_factory=list)
    name: str = "?"
    tag: str = "?"
    sessions: set[str] = field(default_factory=set)

    def offsets(self) -> list[tuple[float, int, str]]:
        """(rtt, partner minus me, session) samples."""
        out = []
        for e in self.entries:
            if e.area == "clock" and (m := OFFSET.search(e.text)):
                out.append((float(m.group(2)), int(m.group(1)), m.group(3)))
        return out

    def marks(self) -> dict[tuple[str, int], tuple[int, str]]:
        """(by, id) -> (time, here/received)."""
        out = {}
        for e in self.entries:
            if e.area == "mark" and (m := MARK.search(e.text)):
                out.setdefault((m.group(2), int(m.group(1))), (e.ms, m.group(3)))
        return out


def to_ms(stamp: str) -> int:
    t = dt.datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%S.%f").replace(tzinfo=dt.timezone.utc)
    return round(t.timestamp() * 1000)


def read(path: Path) -> Log:
    log = Log(path)
    with path.open(encoding="utf-8", errors="replace") as f:
        for raw in f:
            raw = raw.rstrip("\n")
            m = LINE.match(raw)
            if m:
                log.entries.append(Entry(to_ms(m.group(1)), m.group(3).strip(), m.group(4), m.group(5)))
            elif log.entries and raw.strip().startswith("|"):
                # A continuation line (a dump or a panic's backtrace).
                log.entries[-1].text += "\n" + raw.strip()[1:].lstrip()
            elif raw.strip():
                log.entries.append(Entry(log.entries[-1].ms if log.entries else 0, "INFO", "?", raw))
    for e in log.entries:
        if log.name == "?" and (m := NAME.search(e.text)):
            log.name = m.group(1)
        for s in SESSION.findall(e.text):
            log.sessions.add(s)
    for e in log.entries:
        if m := OFFSET.search(e.text):
            log.sessions.add(m.group(3))
    return log


def line_up(a: Log, b: Log) -> tuple[int, str]:
    """B's clock minus A's, in ms, and how it was found."""
    samples = [(rtt, off, "from A's clock-offset lines") for rtt, off, _ in a.offsets()]
    samples += [(rtt, -off, "from B's clock-offset lines") for rtt, off, _ in b.offsets()]
    if samples:
        rtt, off, how = min(samples)
        return off, f"{how}: the quickest of {len(samples)} round trips ({rtt:.1f} ms), so good to about {rtt / 2:.0f} ms"
    # Markers: each is logged where it was made and where it was received,
    # so B - A is about the difference less the (unknown) trip time.
    am, bm = a.marks(), b.marks()
    pairs = []
    for key, (ta, wa) in am.items():
        if key in bm:
            tb, wb = bm[key]
            if wa == "here" and wb == "received":
                pairs.append(tb - ta)
            elif wa == "received" and wb == "here":
                pairs.append(tb - ta)
    if pairs:
        pairs.sort()
        return pairs[len(pairs) // 2], f"from {len(pairs)} bug marker(s) in both logs (no clock-offset lines): good to the network delay, a few tens of ms"
    return 0, "NOT lined up: neither clock-offset lines nor shared markers (were the two games ever connected?). Times are each PC's own clock"


def stamp(ms: int) -> str:
    t = dt.datetime.fromtimestamp(ms / 1000, dt.timezone.utc)
    return t.strftime("%H:%M:%S.") + f"{ms % 1000:03d}"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("first", type=Path, help="one player's log (its clock is used)")
    ap.add_argument("second", type=Path, help="the other player's log")
    ap.add_argument("--out", type=Path, help="where to write (default: merged-<first>.log beside the first)")
    ap.add_argument("--level", default="debug", choices=[l.lower() for l in LEVELS], help="the most detailed level to keep (default debug)")
    args = ap.parse_args()

    a, b = read(args.first), read(args.second)
    a.tag, b.tag = "A", "B"
    width = max(len(a.name), len(b.name), 1)
    offset, how = line_up(a, b)
    keep = LEVELS[: LEVELS.index(args.level.upper()) + 1]

    out = args.out or args.first.with_name(f"merged-{args.first.stem}.log")
    lines: list[str] = []
    w = lines.append
    w("gta6coop merged log")
    w("=" * 70)
    for log in (a, b):
        counts = {lv: sum(1 for e in log.entries if e.level == lv) for lv in LEVELS}
        span = (stamp(log.entries[0].ms), stamp(log.entries[-1].ms)) if log.entries else ("-", "-")
        w(f"{log.tag} = {log.name}: {log.path.name}, {len(log.entries)} lines ({counts['ERROR']} errors, {counts['WARN']} warnings), {span[0]} to {span[1]} UTC on its own clock")
    common = a.sessions & b.sessions
    if a.sessions and b.sessions and not common:
        w(f"WARNING: the logs name different sessions (A {sorted(a.sessions)}, B {sorted(b.sessions)}): are they from the same test?")
    elif common:
        w(f"session(s) in both: {', '.join(sorted(common))}")
    w(f"B's clock is {offset:+d} ms from A's, {how}.")
    w("All times below are UTC on A's clock.")
    w("")

    def shifted(log: Log, e: Entry) -> int:
        return e.ms - offset if log is b else e.ms

    marks = sorted(
        ((shifted(log, e), log, e) for log in (a, b) for e in log.entries if e.area == "mark"),
        key=lambda x: x[0],
    )
    w("Markers")
    w("-" * 70)
    for ms, log, e in marks or []:
        w(f"{stamp(ms)}  [{log.name:<{width}}] {e.text}")
    if not marks:
        w("(none)")
    w("")
    problems = sorted(
        ((shifted(log, e), log, e) for log in (a, b) for e in log.entries if e.level in ("ERROR", "WARN")),
        key=lambda x: x[0],
    )
    w("Warnings and errors")
    w("-" * 70)
    for ms, log, e in problems:
        first, *rest = e.text.split("\n")
        w(f"{stamp(ms)}  [{log.name:<{width}}] {e.level:<5} {e.area:<8} {first}" + (f"  (+{len(rest)} more lines)" if rest else ""))
    if not problems:
        w("(none)")
    w("")
    w("Timeline")
    w("-" * 70)
    merged = sorted(
        ((shifted(log, e), i, log, e) for log in (a, b) for i, e in enumerate(log.entries) if e.level in keep),
        key=lambda x: (x[0], x[2].tag, x[1]),
    )
    for ms, _, log, e in merged:
        head = f"{stamp(ms)}  [{log.name:<{width}}] {e.level:<5} {e.area:<8} "
        first, *rest = e.text.split("\n")
        w(head + first)
        for more in rest:
            w(" " * (len(head) - 2) + "| " + more)
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"wrote {out} ({len(merged)} lines; B {offset:+d} ms from A, {how})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
