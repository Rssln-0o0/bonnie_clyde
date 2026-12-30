"""Check W0 log evidence. Launcher and visual checks still need human observation."""
import argparse
import re
from pathlib import Path

def check(path):
    events, processes = [], set()
    for index, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        m = re.fullmatch(r"(\d+) \d+ms pid=(\d+) tid=(\d+) (.+)", line)
        if not m or int(m[1]) != index:
            raise ValueError(f"{path.name} invalid record {index}")
        processes.add(m[2])
        events.append(m[4])
    if (len(processes) != 1 or not events[0].startswith("entry abi=1 host_bytes=")
            or events[-2:] != ["shutdown", "end released=true pass=true"]
            or "wrong-thread" in events):
        raise ValueError(f"{path.name} incomplete or unsafe cycle")
    for sequence in (["tick", "ready", "player=ok"], ["F6=hidden", "F6=shown"], ["overlay"], ["udp=ok"]):
        start = 0
        for name in sequence:
            if name not in events[start:]:
                raise ValueError(f"{path.name} missing or out of order {name}")
            start = events.index(name, start) + 1
    return processes.pop()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--mock", action="store_true", help="only for smoke.exe output")
    args = parser.parse_args()
    paths = sorted(args.folder.glob("*/probe-*.log" if args.mock else "probe-*.log"),
                   key=lambda p: p.stat().st_mtime_ns, reverse=True)[:10]
    if len(paths) != 10:
        raise SystemExit(f"Expected ten cycles, found {len(paths)}")
    try:
        count = len({check(p) for p in paths})
    except ValueError as e:
        raise SystemExit(str(e)) from e
    if args.mock:
        print("Ten simulated host logs checked. Live support remains unverified.")
    elif count != 10:
        raise SystemExit(f"Only {count} distinct processes. Check the launcher logs for PID reuse.")
    else:
        print("Ten complete logs. Confirm discovery, disabled start, icon, HUD and clean exits separately.")

if __name__ == "__main__":
    main()
