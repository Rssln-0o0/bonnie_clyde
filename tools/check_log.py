#!/usr/bin/env python3
"""Checks one bc_coop log (or a bc_coop_bot log) after a test, and says what
needs looking at.

    python tools/check_log.py bc_coop-20261217-142648.log
    python tools/check_log.py coop.log --since 2026-12-17T15:00:00Z --json
    python tools/check_log.py --selftest

The log's lines look like
    2026-12-17T14:26:48.965Z +0.000 INFO  mod      message
(a message of several lines carries on in lines starting with "|").

It reports:
  - warnings and errors, by area, with the messages;
  - panics (the mod's own crashes);
  - frame gaps and the mod's own work time from the `perf` lines: a gap the
    mod explained ("no tick for N s": a loading screen or the pause menu) is
    a pause, not a failure; otherwise over 1000 ms fails, over 250 ms warns;
  - how often the partner's states went stale ("their latest state is ...")
    and the stand-in was removed ("nothing new from them ...");
  - natives missing in this game build;
  - the first answers of natives not yet confirmed in this build: send these;
  - the session summary's crowd, savesync and follow lines.

Exit code: 0 pass (warnings allowed), 1 fail, 2 bad arguments or no log.
Python 3 standard library only; the file is read a line at a time.
"""

import argparse
import io
import json
import re
import sys
from collections import Counter, OrderedDict
from datetime import datetime, timezone

LINE = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z) \+(\d+(?:\.\d+)?) (\w+)\s+(\S+)\s+(.*)$")
GAP = re.compile(r"\(worst (\d+(?:\.\d+)?) ms\)")
WORK = re.compile(r"mod work [\d.]+ ms average, worst (\d+(?:\.\d+)?) ms")
PAUSE = re.compile(r"no tick for (\d+(?:\.\d+)?) s")
STALE = re.compile(r"their latest state is (\d+(?:\.\d+)?) s old")
GONE = re.compile(r"nothing new from them for (\d+(?:\.\d+)?) s")
CAR_SNAP = re.compile(r"car snap: the copy was (\d+(?:\.\d+)?) m away.*their speed (\d+(?:\.\d+)?) m/s")
# More car snaps than this in any minute: the car copy jumps about.
SNAPS_PER_MIN_WARN = 20
# Behaviour checks added with 0.2.1: (key, area, text in the message).
CHECKS = [
    ("stand-in held through silence", "partner", "the stand-in waits where it is"),
    ("stand-in deleted for silence (0.2.0 behaviour)", "partner", "removing the stand-in"),
    ("host street waited while the host was quiet", "crowd", "its street waits as it is"),
    ("own street hidden (first ones logged)", "crowd", "hiding this game's own"),
    ("own street shown again", "crowd", "of this game's own people and vehicles again"),
    ("own street deleted (0.2.0 behaviour)", "crowd", "deleting ambient"),
    ("hidden car entered and shown", "crowd", "got into a hidden car"),
    ("save load told about the shared character", "save", "load asked: told first"),
    ("previous run looked at", "logshare", "the previous run's log"),
    ("logs sent to the partner", "logshare", "sent "),
    ("logs received from the partner", "logshare", "sent their log"),
    # The Co-op app on the game's phone (VISE), added after 0.2.1.
    ("phone: VISE found", "phone", "VISE's game UI found"),
    ("phone: no app (reasons)", "phone", "no Co-op app on the phone"),
    ("phone: tile added", "phone", "the Co-op app is on the phone"),
    ("phone: app opened", "phone", "the Co-op app was opened"),
    ("phone: app left with Back", "phone", "left the Co-op app"),
    ("phone: closed with the phone", "phone", "the phone was put away"),
    # The story companion and its PERSCHAR lookup (host).
    ("companion: story ped found", "companion", "found the story's ped"),
    ("companion: taken over", "companion", "took over the story's ped"),
    ("companion: let go", "companion", "let go of the story's ped"),
    ("perschar: about to call (last one before a crash names it)", "companion", "perschar: about to call"),
    ("perschar: index -> ped gave the found ped", "companion", "(index -> ped works)"),
    ("perschar: switched off for the run", "companion", "not asking the PERSCHAR natives again"),
    # Ending the guest's own missions on VODKA (follow_strict_vodka).
    ("vodka: would end (log only)", "follow", "vodka (log only): would end"),
    ("vodka: about to call an end native", "follow", "vodka: about to call"),
    ("vodka: script ended after an ask", "follow", "that native works in this build"),
    ("vodka: left running after asks", "follow", "still runs after"),
    ("vodka: switched off for the run", "follow", "no longer ending scripts this game run"),
    # The mission channel (host to guest).
    ("mission: host told the guest of a start", "mission", "told the guest the host's mission"),
    ("mission: guest heard a start", "mission", "started a mission:"),
    ("mission: host guessed an end", "mission", "stopped: guessing how it ended"),
    ("mission: host blips readable", "mission", "the host's mission blips can be read"),
    ("mission: host blips not readable", "mission", "not reading the host's blips"),
    ("mission: first blip on a copy", "mission", "first blip on a copy"),
    ("mission: blips fell back to map markers", "mission", "using map markers on the host's mission"),
    # Explosions, objects and pickups (objects.rs), swimming and fights (moves.rs).
    ("objects: host found an explosion", "objects", "an explosion (type"),
    ("objects: guest showed the host's explosion", "objects", "the host's explosion (type"),
    ("objects: guest took the host's pickup", "objects", "this player took the host's pickup"),
    ("objects: host gave the guest a pickup", "objects", "the guest took pickup"),
    ("objects: explosions off for the run", "objects", "explosions are not shared for the rest"),
    ("objects: objects off for the run", "objects", "objects are not shared for the rest"),
    ("moves: diving off for the run", "moves", "diving is not sent for the rest"),
    ("moves: melee off for the run", "moves", "melee is not sent for the rest"),
]
# Feature lines of the session summary shown in the report.
SUMMARY_KEYS = ("crowd", "savesync", "follow", "companion", "mission", "objects")

FAIL_MS = 1000.0
WARN_MS = 250.0
# How much longer than the mod's "no tick for" a gap may be and still be that pause.
PAUSE_SLACK_MS = 250.0
# The most of each kind of message kept for the report.
KEEP = 40


def parse_time(text):
    """An ISO time as the log writes it, or as typed (Z or not, with or without
    milliseconds, a space or T): a UTC datetime."""
    t = text.strip().replace(" ", "T")
    if t.endswith("Z"):
        t = t[:-1]
    for fmt in ("%Y-%m-%dT%H:%M:%S.%f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d"):
        try:
            return datetime.strptime(t, fmt).replace(tzinfo=timezone.utc)
        except ValueError:
            pass
    raise ValueError(f"not a time: {text!r} (say 2026-12-17T15:00:00Z)")


class Report:
    def __init__(self, since=None):
        self.since = since
        self.lines = 0
        self.skipped = 0
        self.first = None
        self.last = None
        self.build = None
        self.levels = Counter()
        self.problems = OrderedDict()  # (level, area, msg) -> count
        self.problem_areas = Counter()  # "WARN area" -> count
        self.panics = []
        self.perf_lines = 0
        self.gaps = []  # (time, ms, explained)
        self.work = []  # (time, ms)
        self.pauses = []  # (time, secs)
        self.pending_pauses = []
        self.stale = 0
        self.stale_worst = 0.0
        self.gone = 0
        self.missing_natives = []
        self.natives_ok = None
        self.firsts = OrderedDict()  # msg -> (area, count, first time)
        self.last_msg = None  # the last line's message: "about to call X" there means X crashed the game
        self.summary = OrderedDict()  # "crowd" -> latest summary line
        self.crowd_lines = Counter()
        self.checks = Counter()
        self.snaps = []  # (unix secs, gap m, speed m/s)
        self._in_panic = False

    # ------------------------------------------------------------ reading

    def feed(self, raw):
        line = raw.rstrip("\r\n")
        m = LINE.match(line)
        if not m:
            # A continuation ("| ..."), or something else: part of a panic's
            # backtrace when one is open.
            if self._in_panic and self.panics and line.strip():
                p = self.panics[-1]
                if len(p["more"]) < 12:
                    p["more"].append(line.strip().lstrip("| ").rstrip())
            return
        when, _since, level, area, msg = m.groups()
        self._in_panic = False
        if self.since is not None and parse_time(when) < self.since:
            self.skipped += 1
            return
        self.lines += 1
        self.first = self.first or when
        self.last = when
        level = level.upper()
        self.levels[level] += 1
        if self.build is None and area == "mod" and "built" in msg:
            self.build = msg

        if level in ("WARN", "ERROR"):
            self.problem_areas[f"{level} {area}"] += 1
            key = (level, area, msg)
            if key in self.problems or len(self.problems) < 500:
                self.problems[key] = self.problems.get(key, 0) + 1
        if area == "panic" or "panicked" in msg:
            self.panics.append({"time": when, "area": area, "msg": msg, "more": []})
            self._in_panic = True

        if area == "perf":
            self.perf(when, level, msg)
        if area == "partner":
            s = STALE.search(msg)
            if s:
                self.stale += 1
                self.stale_worst = max(self.stale_worst, float(s.group(1)))
            if GONE.search(msg) and "removing the stand-in" in msg:
                self.gone += 1
            c = CAR_SNAP.search(msg)
            if c:
                self.snaps.append((parse_time(when).timestamp(), float(c.group(1)), float(c.group(2))))
        for key, a, text in CHECKS:
            if area == a and text in msg and not (key.startswith("logs sent") and "sent their log" in msg):
                self.checks[key] += 1
        if area == "native":
            if "missing in this game build" in msg:
                self.missing_natives.append(msg)
            elif "are in this game build" in msg:
                self.natives_ok = msg
        if "not in this build" in msg:
            self.missing_natives.append(f"{area}: {msg}")
        if "not yet confirmed in this build" in msg:
            if msg in self.firsts:
                a, n, t = self.firsts[msg]
                self.firsts[msg] = (a, n + 1, t)
            elif len(self.firsts) < 200:
                self.firsts[msg] = (area, 1, when)
        self.last_msg = msg
        if area == "summary":
            word = msg.split(":", 1)[0].strip()
            if word in SUMMARY_KEYS:
                self.summary[word] = f"{when} {msg}"
        if area == "crowd":
            for key in ("the guest hit", "sending the host's entities", "first round"):
                if key in msg:
                    self.crowd_lines[key] += 1
            if msg.startswith("IMPACT"):
                self.crowd_lines["IMPACT (bot)"] += 1

    def perf(self, when, level, msg):
        p = PAUSE.search(msg)
        if p:
            secs = float(p.group(1))
            # The mod may write the same pause twice; count it once.
            if not (self.pauses and self.pauses[-1] == (when, secs)):
                self.pauses.append((when, secs))
                self.pending_pauses.append(secs)
            return
        g = GAP.search(msg)
        if not g:
            return
        self.perf_lines += 1
        ms = float(g.group(1))
        explained = any(s * 1000.0 + PAUSE_SLACK_MS >= ms for s in self.pending_pauses) and ms > WARN_MS
        self.pending_pauses = []
        self.gaps.append((when, ms, explained))
        w = WORK.search(msg)
        if w:
            self.work.append((when, float(w.group(1))))

    # ------------------------------------------------------------ verdict

    def verdict(self):
        """(fails, warns): the reasons, in words."""
        fails, warns = [], []
        if self.lines == 0:
            fails.append("no log lines" + (" after --since" if self.since else ""))
        if self.panics:
            fails.append(f"{len(self.panics)} panic(s)")
        errors = self.levels.get("ERROR", 0)
        if errors:
            fails.append(f"{errors} ERROR line(s)")
        if self.last_msg and "about to call" in self.last_msg:
            fails.append(f"the log ends just before a risky native call, so it most likely crashed the game: {self.last_msg[:160]}")
        if self.missing_natives:
            fails.append(f"{len(self.missing_natives)} line(s) about natives missing in this build")
        bad_gaps = [g for g in self.gaps if not g[2] and g[1] > FAIL_MS]
        slow_gaps = [g for g in self.gaps if not g[2] and WARN_MS < g[1] <= FAIL_MS]
        bad_work = [w for w in self.work if w[1] > FAIL_MS]
        slow_work = [w for w in self.work if WARN_MS < w[1] <= FAIL_MS]
        if bad_gaps:
            fails.append(f"{len(bad_gaps)} unexplained frame gap(s) over {FAIL_MS:.0f} ms (worst {max(g[1] for g in bad_gaps):.0f} ms)")
        if bad_work:
            fails.append(f"the mod's own work took over {FAIL_MS:.0f} ms {len(bad_work)} time(s) (worst {max(w[1] for w in bad_work):.1f} ms)")
        if slow_gaps:
            warns.append(f"{len(slow_gaps)} frame gap(s) of {WARN_MS:.0f}-{FAIL_MS:.0f} ms (worst {max(g[1] for g in slow_gaps):.0f} ms)")
        if slow_work:
            warns.append(f"the mod's own work took {WARN_MS:.0f}-{FAIL_MS:.0f} ms {len(slow_work)} time(s) (worst {max(w[1] for w in slow_work):.1f} ms)")
        warnings = self.levels.get("WARN", 0)
        if warnings:
            warns.append(f"{warnings} WARN line(s)")
        if self.gone:
            warns.append(f"the stand-in was removed {self.gone} time(s) (nothing new from the partner)")
        if self.worst_snaps_per_min() > SNAPS_PER_MIN_WARN:
            warns.append(f"the car copy snapped {self.worst_snaps_per_min()} times in one minute (over {SNAPS_PER_MIN_WARN}: it jumps about)")
        if self.checks.get("own street deleted (0.2.0 behaviour)"):
            warns.append("this log deletes the guest's own street: an older build (0.2.0)")
        return fails, warns

    def worst_snaps_per_min(self):
        """The most car snaps within any 60 s."""
        t = [s[0] for s in self.snaps]
        best, j = 0, 0
        for i in range(len(t)):
            while t[i] - t[j] > 60:
                j += 1
            best = max(best, i - j + 1)
        return best

    def as_dict(self):
        fails, warns = self.verdict()
        return {
            "result": "FAIL" if fails else ("WARN" if warns else "PASS"),
            "fails": fails,
            "warns": warns,
            "lines": self.lines,
            "skipped_before_since": self.skipped,
            "first": self.first,
            "last": self.last,
            "build": self.build,
            "levels": dict(self.levels),
            "problems_by_area": dict(self.problem_areas),
            "problems": [{"level": l, "area": a, "msg": m, "count": n} for (l, a, m), n in self.problems.items()],
            "panics": self.panics,
            "perf": {
                "lines": self.perf_lines,
                "worst_gap_ms": max((g[1] for g in self.gaps if not g[2]), default=0.0),
                "worst_work_ms": max((w[1] for w in self.work), default=0.0),
                "pauses": [{"time": t, "secs": s} for t, s in self.pauses],
                "slow": [{"time": t, "gap_ms": ms} for t, ms, e in self.gaps if not e and ms > WARN_MS],
                "slow_work": [{"time": t, "work_ms": ms} for t, ms in self.work if ms > WARN_MS],
            },
            "partner": {"stale": self.stale, "stale_worst_secs": self.stale_worst, "removed": self.gone},
            "natives_ok": self.natives_ok,
            "missing_natives": self.missing_natives,
            "first_answers": [{"area": a, "msg": m, "count": n, "first": t} for m, (a, n, t) in self.firsts.items()],
            "summary": dict(self.summary),
            "crowd": dict(self.crowd_lines),
            "car_snaps": {
                "count": len(self.snaps),
                "worst_per_min": self.worst_snaps_per_min(),
                "worst_gap_m": max((s[1] for s in self.snaps), default=0.0),
                "avg_gap_m": round(sum(s[1] for s in self.snaps) / len(self.snaps), 2) if self.snaps else 0.0,
            },
            "checks": {k: self.checks.get(k, 0) for k, _, _ in CHECKS},
        }

    def text(self):
        d = self.as_dict()
        out = []
        say = out.append
        say(f"log: {d['lines']} lines, {d['first'] or '-'} to {d['last'] or '-'}" + (f" ({d['skipped_before_since']} before --since skipped)" if self.since else ""))
        if d["build"]:
            say(f"build: {d['build']}")
        say("levels: " + ", ".join(f"{k} {v}" for k, v in sorted(d["levels"].items())))

        say("")
        say(f"warnings and errors: {sum(self.problem_areas.values())}")
        for key, n in sorted(self.problem_areas.items(), key=lambda kv: -kv[1]):
            say(f"  {key}: {n}")
        for p in d["problems"][:KEEP]:
            say(f"    {p['level']} {p['area']}: {p['msg'][:200]}" + (f"  (x{p['count']})" if p["count"] > 1 else ""))
        if len(d["problems"]) > KEEP:
            say(f"    ... and {len(d['problems']) - KEEP} more different messages")

        say("")
        say(f"panics: {len(self.panics)}")
        for p in self.panics[:5]:
            say(f"  {p['time']} {p['area']}: {p['msg'][:300]}")
            for m in p["more"][:6]:
                say(f"      {m[:200]}")

        perf = d["perf"]
        say("")
        say(f"perf: {perf['lines']} lines; worst frame gap {perf['worst_gap_ms']:.0f} ms (pauses left out), worst mod work {perf['worst_work_ms']:.1f} ms")
        say(f"  pauses the mod explained (loading, pause menu): {len(perf['pauses'])}" + (", longest {:.1f} s".format(max(p['secs'] for p in perf['pauses'])) if perf["pauses"] else ""))
        for s in perf["slow"][:10]:
            say(f"  {'FAIL' if s['gap_ms'] > FAIL_MS else 'slow'} frame gap {s['gap_ms']:.0f} ms at {s['time']}")
        for s in perf["slow_work"][:10]:
            say(f"  {'FAIL' if s['work_ms'] > FAIL_MS else 'slow'} mod work {s['work_ms']:.1f} ms at {s['time']}")

        say("")
        say(f"partner: latest state stale {self.stale} time(s)" + (f" (up to {self.stale_worst:.1f} s)" if self.stale else "") + f"; stand-in removed for silence {self.gone} time(s)")

        cs = d["car_snaps"]
        say(f"car copy: {cs['count']} snap(s), worst {cs['worst_per_min']} in a minute, gap average {cs['avg_gap_m']} m, worst {cs['worst_gap_m']:.1f} m")

        say("")
        say("behaviour checks:")
        for k, n in d["checks"].items():
            say(f"  {k}: {n}")

        say("")
        if d["missing_natives"]:
            say("natives missing in this build:")
            for m in d["missing_natives"][:KEEP]:
                say(f"  {m[:300]}")
        else:
            say("natives: " + (d["natives_ok"] or "no missing natives reported"))

        say("")
        say(f"first answers of natives not yet confirmed in this build ({len(d['first_answers'])}): send these")
        for f in d["first_answers"][:KEEP]:
            say(f"  {f['area']}: {f['msg'][:200]}" + (f"  (x{f['count']})" if f["count"] > 1 else ""))

        say("")
        say("session summary:")
        for k in SUMMARY_KEYS:
            say(f"  {d['summary'].get(k, k + ': (no summary line: no session ended in this log)')[:400]}")
        if d["crowd"]:
            say("  crowd lines: " + ", ".join(f"{k} {v}" for k, v in d["crowd"].items()))

        say("")
        say(f"RESULT: {d['result']}")
        for f in d["fails"]:
            say(f"  FAIL: {f}")
        for w in d["warns"]:
            say(f"  warn: {w}")
        return "\n".join(out)


def check(stream, since=None):
    r = Report(since)
    for raw in stream:
        r.feed(raw)
    return r


# ---------------------------------------------------------------- self-test

GOOD = """\
2026-12-17T14:26:48.965Z +0.000 INFO  mod      bc_coop 0.2.0 (protocol 5), built 2026-12-17T14:13:41.000Z
2026-12-17T14:26:48.998Z +0.033 INFO  native   all 151 natives the mod uses are in this game build
2026-12-17T14:26:48.999Z +0.035 DEBUG perf     0 ticks, 0.0 ms apart on average (worst 0 ms); mod work 0.00 ms average, worst 0.0 ms
2026-12-17T14:26:49.062Z +0.098 INFO  story    GET_GAME_TIMER answers (true now; not yet confirmed in this build)
2026-12-17T14:26:50.062Z +1.098 INFO  story    GET_GAME_TIMER answers (true now; not yet confirmed in this build)
2026-12-17T14:42:16.929Z +927.943 INFO  perf     no tick for 970.4 s (a loading screen, the pause menu or a freeze)
2026-12-17T14:42:16.929Z +927.943 INFO  perf     no tick for 970.4 s (a loading screen, the pause menu or a freeze)
2026-12-17T14:42:17.336Z +928.342 DEBUG perf     115 ticks, 43.5 ms apart on average (worst 970424 ms); mod work 0.10 ms average, worst 0.2 ms
2026-12-17T14:43:00.000Z +971.000 INFO  partner  their latest state is 2.0 s old: the stand-in waits
2026-12-17T14:43:01.000Z +972.000 INFO  partner  their latest state is 2.4 s old: the stand-in waits
2026-12-17T14:43:05.000Z +976.000 INFO  crowd    GET_PED_NEARBY_PEDS first answer: 20 listed (not yet confirmed in this build)
2026-12-17T14:43:05.000Z +976.000 DEBUG perf     100 ticks, 50 ms apart on average (worst 300 ms); mod work 0.10 ms average, worst 0.2 ms
2026-12-17T14:53:57.381Z +1628.394 INFO  summary  crowd: sharing on; host: 0 sent in 0 rounds
2026-12-17T14:53:57.381Z +1628.394 INFO  summary  savesync: follow off; idle
2026-12-17T14:53:57.381Z +1628.394 INFO  summary  follow: listing not yet working
2026-12-17T14:53:57.390Z +1628.403 INFO  companion perschar: about to call _GET_PERSCHAR_INDEX_FROM_PED_INDEX(ped 1) (IDA-only: a crash here is the answer)
2026-12-17T14:53:57.391Z +1628.404 INFO  follow   vodka (log only): would end your own mission script 0x0199cf00: the host isn't running it (set follow_strict_vodka exit to end it)
2026-12-17T14:53:57.392Z +1628.405 INFO  mission  told the guest the host's mission 0x0c5eab74 started
2026-12-17T15:07:04.540Z +2415.542 WARN  state    both players play Lucia
2026-12-17T15:07:05.000Z +2416.000 INFO  partner  nothing new from them for 15.1 s (a loading screen?): the stand-in waits where it is
2026-12-17T15:07:06.000Z +2417.000 DEBUG partner  car snap: the copy was 12.50 m away (0.10 m up/down), their speed 30.0 m/s
2026-12-17T15:07:07.000Z +2418.000 DEBUG crowd    hiding this game's own vehicle 1:2: population type Some(2)
2026-12-17T15:07:08.000Z +2419.000 INFO  logshare the previous run's log x: it ended normally
2026-12-17T15:07:09.000Z +2420.000 INFO  save     load asked: told first: after loading
2026-12-17T15:07:10.000Z +2421.000 INFO  phone    VISE's game UI found: phone ok
2026-12-17T15:07:11.000Z +2422.000 INFO  phone    the Co-op app is on the phone (tile 3)
2026-12-17T15:07:12.000Z +2423.000 INFO  phone    the Co-op app was opened: the menu is on the phone's screen at [0.775, 0.445, 0.175, 0.485]
2026-12-17T15:07:13.000Z +2424.000 INFO  phone    left the Co-op app
"""

BAD = """\
2026-12-17T10:00:00.000Z +0.000 INFO  mod      bc_coop 0.2.0 (protocol 6), built 2026-12-17T09:00:00.000Z
2026-12-17T10:00:00.010Z +0.010 WARN  native   2 of 151 natives are missing in this game build: FOO, BAR
2026-12-17T10:00:01.000Z +1.000 ERROR panic    on thread "main": panicked at mods/bc_coop/src/crowd.rs:10:5:
                                                | index out of bounds
                                                | stack backtrace:
2026-12-17T10:00:02.000Z +2.000 DEBUG perf     10 ticks, 500 ms apart on average (worst 4000 ms); mod work 1.00 ms average, worst 1500.0 ms
2026-12-17T10:00:03.000Z +3.000 INFO  partner  nothing new from them for 10.0 s: removing the stand-in
2026-12-17T10:00:04.000Z +4.000 WARN  crowd    copy 5 failed
2026-12-17T10:00:05.000Z +5.000 WARN  crowd    copy 5 failed
"""


def selftest():
    good = check(io.StringIO(GOOD)).as_dict()
    assert good["result"] == "WARN", good  # one WARN line and a 300 ms gap
    assert good["lines"] == 28, good["lines"]
    assert good["car_snaps"] == {"count": 1, "worst_per_min": 1, "worst_gap_m": 12.5, "avg_gap_m": 12.5}, good["car_snaps"]
    ch = good["checks"]
    assert ch["stand-in held through silence"] == 1 and ch["stand-in deleted for silence (0.2.0 behaviour)"] == 0, ch
    assert ch["own street hidden (first ones logged)"] == 1 and ch["previous run looked at"] == 1, ch
    assert ch["save load told about the shared character"] == 1 and ch["logs sent to the partner"] == 0, ch
    assert ch["phone: VISE found"] == 1 and ch["phone: tile added"] == 1 and ch["phone: app opened"] == 1, ch
    assert ch["phone: app left with Back"] == 1 and ch["phone: no app (reasons)"] == 0, ch
    assert good["perf"]["worst_gap_ms"] == 300.0, good["perf"]
    assert len(good["perf"]["pauses"]) == 1, "the doubled pause line counts once"
    assert good["partner"] == {"stale": 2, "stale_worst_secs": 2.4, "removed": 0}
    assert not good["missing_natives"] and good["natives_ok"].startswith("all 151")
    firsts = {f["msg"]: f["count"] for f in good["first_answers"]}
    assert firsts == {"GET_GAME_TIMER answers (true now; not yet confirmed in this build)": 2, "GET_PED_NEARBY_PEDS first answer: 20 listed (not yet confirmed in this build)": 1}, firsts
    assert set(good["summary"]) == {"crowd", "savesync", "follow"}
    assert ch["perschar: about to call (last one before a crash names it)"] == 1, ch
    assert ch["vodka: would end (log only)"] == 1 and ch["vodka: about to call an end native"] == 0, ch
    assert ch["mission: host told the guest of a start"] == 1 and ch["mission: guest heard a start"] == 0, ch
    assert good["problems_by_area"] == {"WARN state": 1}
    assert not good["fails"]

    bad = check(io.StringIO(BAD)).as_dict()
    assert bad["result"] == "FAIL", bad
    assert len(bad["panics"]) == 1 and "index out of bounds" in bad["panics"][0]["more"][0], bad["panics"]
    assert any("panic" in f for f in bad["fails"])
    assert any("ERROR" in f for f in bad["fails"])
    assert any("natives missing" in f for f in bad["fails"])
    assert any("frame gap" in f for f in bad["fails"]), bad["fails"]
    assert any("mod's own work" in f for f in bad["fails"]), bad["fails"]
    assert bad["partner"]["removed"] == 1
    assert bad["checks"]["stand-in deleted for silence (0.2.0 behaviour)"] == 1
    assert bad["problems_by_area"] == {"WARN native": 1, "ERROR panic": 1, "WARN crowd": 2}
    assert [p["count"] for p in bad["problems"] if p["area"] == "crowd"] == [2]

    since = check(io.StringIO(BAD), parse_time("2026-12-17T10:00:03Z")).as_dict()
    assert since["lines"] == 3 and since["skipped_before_since"] == 4, since
    assert since["result"] == "WARN" and not since["panics"], since

    crashed = check(io.StringIO(GOOD.strip() + "\n2026-12-17T14:53:58.000Z +1629.000 INFO  follow   vodka: about to call TERMINATE_THREAD(7) on your own mission script 0x1\n")).as_dict()
    assert any("TERMINATE_THREAD" in f for f in crashed["fails"]), crashed["fails"]
    assert not any("about to call" in f for f in good["fails"]), good["fails"]

    empty = check(io.StringIO("")).as_dict()
    assert empty["result"] == "FAIL"

    # The text report and JSON both come out.
    assert "RESULT: FAIL" in check(io.StringIO(BAD)).text()
    json.dumps(bad)
    assert parse_time("2026-12-17 15:00") == datetime(2026, 12, 17, 15, 0, tzinfo=timezone.utc)
    print("check_log self-test: ok")
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description="Check a bc_coop log after a test.")
    ap.add_argument("log", nargs="?", help="the log file")
    ap.add_argument("--since", help="only lines at or after this UTC time (2026-12-17T15:00:00Z)")
    ap.add_argument("--json", action="store_true", help="print the report as JSON")
    ap.add_argument("--selftest", action="store_true", help="run the built-in tests")
    a = ap.parse_args(argv)
    if a.selftest:
        return selftest()
    if not a.log:
        ap.print_usage(sys.stderr)
        return 2
    try:
        since = parse_time(a.since) if a.since else None
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    try:
        with open(a.log, encoding="utf-8", errors="replace") as f:
            r = check(f, since)
    except OSError as e:
        print(f"could not read {a.log}: {e}", file=sys.stderr)
        return 2
    d = r.as_dict()
    if a.json:
        print(json.dumps(d, indent=2))
    else:
        print(r.text())
    return 1 if d["result"] == "FAIL" else 0


if __name__ == "__main__":
    sys.exit(main())
