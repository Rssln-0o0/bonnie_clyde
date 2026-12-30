"""Compare two local schema 3 diagnostics. Never print untrusted report text."""
import argparse
import re
from pathlib import Path

RUNTIMES = ("WingVIn", "VODKA", "Larp", "ViceHook")
METRICS = (
    "rtt_samples", "rtt_p50_ms", "rtt_p95_ms", "jitter_ms", "gap_pct",
    "buffer_ms", "large_car_corrections", "motion_evictions", "frame_stalls",
    "queue_drops", "state_stalls", "network_recoveries", "sync_recoveries",
    "join_refusals", "join_timeouts", "send_errors", "vanished",
    "balance_changes", "sites", "states",
)


def read(path):
    with path.open("rb") as source:
        data = source.read(65537)
    if len(data) > 65536:
        raise ValueError
    header, *lines = data.decode("utf-8").splitlines()
    if not re.fullmatch(r"Bonnie & Clyde \d+\.\d+\.\d+(?:-[a-z0-9.-]+)?", header):
        raise ValueError
    fields = {}
    for line in lines:
        key, sep, value = line.partition("=")
        if not key or not sep or key in fields:
            raise ValueError
        fields[key] = value
    if (fields["schema"] != "3" or fields["role"] not in ("host", "guest")
            or fields["runtime"] not in RUNTIMES or not fields["protocol"].isdigit()):
        raise ValueError
    for key in METRICS:
        if not re.fullmatch(r"unknown|[0-9]{1,20}(?:\.[0-9])?", fields[key]):
            raise ValueError
    return header, fields


def compare(first, second):
    a, x = read(first)
    b, y = read(second)
    if (x["role"] == y["role"] or a != b or x["protocol"] != y["protocol"]
            or any(f.get("build_check") in ("Different version", "Same version, build differs")
                   for f in (x, y))):
        raise ValueError
    host, guest = (x, y) if x["role"] == "host" else (y, x)
    rows = [f"{'metric':24} {'host':>14} {'guest':>14}",
            f"{'runtime':24} {host['runtime']:>14} {guest['runtime']:>14}"]
    for key in METRICS:
        rows.append(f"{key:24} {host[key]:>14} {guest[key]:>14}")
    rows.append("Confirm run label and build separately. Counters alone cannot verify gameplay.")
    return "\n".join(rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("first", type=Path)
    parser.add_argument("second", type=Path)
    args = parser.parse_args()
    try:
        print(compare(args.first, args.second))
    except (OSError, ValueError, KeyError):
        parser.exit(2, "Use one readable schema 3 report per role from the same build.\n")
