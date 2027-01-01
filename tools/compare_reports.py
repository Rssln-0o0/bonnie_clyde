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



CANCEL = ("Timeout", "ChangedCar", "Driver", "Unsafe", "SeatTaken", "WrongSeat",
          "TooFar", "Left", "Interrupted", "Refused")
PAIRED = tuple("paired_" + k for k in (
    "ms", "older_events", "callback_gaps_250ms", "slow_motion_samples",
    "large_car_corrections", "car_placements", "ped_placements", "unstable_holds",
    "roll_angles", "took_wheel", "gave_wheel", "cosmetic_deferrals", "door_transitions",
    "door_verified", "door_failed", "npc_hits", "npc_deaths", "npc_reactions",
    "site_verified", "site_exhausted", "wanted_changes", "stalls", "stale_holds",
    "corrected_resumes", "local_driver_changes", "remote_driver_changes", "requests",
    "confirmations", "seat_unknown", "seat_driver", "seat_requested", "seat_other",
)) + tuple("paired_cancel_" + k for k in CANCEL)
EVENT = re.compile(
    r"Start|Joined|Left|CallbackGap|Held|Resumed|StreamResumed|Stall|MarkSent|MarkReceived|"
    r"(?:Local|Remote)(?:Driver|Passenger|Exit)|CorrectionAfterResume|VehicleChanged|"
    r"Ride\((?:(?:Requested|Confirmed)\([0-9]{1,3}\)|Observed\((?:None|Some\(-?[0-9]{1,3}\))\)"
    r"|Cancelled\((?:" + "|".join(CANCEL) + r")\))\)"
)
EXTRA = ("foot_active_ms", "foot_snaps_per_min", "foot_repeats_per_min",
         "vehicle_spawns", "door_probes", "door_repeated", "door_peak_slice_us",
         "parts_verified", "parts_failed", "slow_callbacks", "idle_ticks")


def paired_rows(host, guest, left, right):
    if not left and not right:
        return []
    rows = ["Paired capture totals (missing fields shown as unknown)"]
    for key in PAIRED:
        if key in host or key in guest:
            rows.append(f"{key:32} {host.get(key, 'unknown'):>14} {guest.get(key, 'unknown'):>14}")

    def marks(fields, events):
        # Matching order is useful only for a single sender in one uninterrupted run.
        if (not events or events[0][1] != "Start"
                or int(fields["paired_older_events"])
                or any(name in ("Left", "Joined", "Start") for _, name in events[1:])):
            return []
        return [(ms, name) for ms, name in events if name in ("MarkSent", "MarkReceived")]

    a, b = marks(host, left), marks(guest, right)
    if (not a or len(a) != len(b) or len({name for _, name in a}) != 1
            or any(x[1] == y[1] for x, y in zip(a, b))):
        return rows + ["Markers unaligned. Check opt-in, reconnects, truncation and missing marks."]
    sender = "host" if a[0][1] == "MarkSent" else "guest"
    rows.append(f"Candidate marks ({sender} sent). Milliseconds since first mark on each PC.")
    for i, ((t, _), (u, _)) in enumerate(zip(a, b), 1):
        rows.append(f"mark {i:<27} {t-a[0][0]:>14} {u-b[0][0]:>14}")
    return rows


def read(path):
    with path.open("rb") as source:
        data = source.read(65537)
    if len(data) > 65536:
        raise ValueError
    header, *lines = data.decode("utf-8").splitlines()
    if not re.fullmatch(r"Bonnie & Clyde \d+\.\d+\.\d+(?:-[a-z0-9.-]+)?", header):
        raise ValueError
    fields = {}
    events = []
    for line in lines:
        key, sep, value = line.partition("=")
        if key == "paired_event_ms":
            stamp, _, phase = value.partition(",")
            if (len(events) >= 64 or not re.fullmatch(r"[0-9]{1,20}", stamp)
                    or not EVENT.fullmatch(phase) or events and int(stamp) < events[-1][0]):
                raise ValueError
            events.append((int(stamp), phase))
            continue
        if key.startswith("paired_") and (
                key not in PAIRED or not re.fullmatch(r"[0-9]{1,20}", value)):
            raise ValueError
        if key in EXTRA and not re.fullmatch(r"unknown|[0-9]{1,20}(?:\.[0-9]{1,2})?", value):
            raise ValueError
        if not key or not sep or key in fields:
            raise ValueError
        fields[key] = value
    if (fields["schema"] != "3" or fields["role"] not in ("host", "guest")
            or fields["runtime"] not in RUNTIMES or not re.fullmatch(r"[0-9]{1,10}", fields["protocol"])):
        raise ValueError
    for key in METRICS:
        if not re.fullmatch(r"unknown|[0-9]{1,20}(?:\.[0-9])?", fields[key]):
            raise ValueError
    if events or any(k in fields for k in PAIRED):
        if (not events or "paired_ms" not in fields or "paired_older_events" not in fields
                or events[-1][0] > int(fields["paired_ms"])):
            raise ValueError
    return header, fields, events


def compare(first, second):
    a, x, left = read(first)
    b, y, right = read(second)
    if (x["role"] == y["role"] or a != b or x["protocol"] != y["protocol"]
            or any(f.get("build_check") in ("Different version", "Same version, build differs")
                   for f in (x, y))):
        raise ValueError
    host, guest = x, y
    if x["role"] == "guest":
        host, guest = y, x
        left, right = right, left
    rows = [f"{'metric':32} {'host':>14} {'guest':>14}",
            f"{'runtime':32} {host['runtime']:>14} {guest['runtime']:>14}"]
    for key in METRICS:
        rows.append(f"{key:32} {host[key]:>14} {guest[key]:>14}")
    for key in EXTRA:
        if key in host or key in guest:
            rows.append(f"{key:32} {host.get(key, 'unknown'):>14} {guest.get(key, 'unknown'):>14}")
    rows.extend(paired_rows(host, guest, left, right))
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
