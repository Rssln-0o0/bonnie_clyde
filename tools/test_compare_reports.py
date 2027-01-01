import tempfile
import unittest
from pathlib import Path
from compare_reports import METRICS, compare


class Compare(unittest.TestCase):
    def test_pair_and_invalid_inputs(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = (Path(root) / name for name in ("secret-host", "secret-guest"))
            data = ("Bonnie & Clyde 0.4.0-dev\nprotocol=11\nschema=3\nrole=host\n"
                    "runtime=WingVIn\nextra=secret\n" +
                    "".join(f"{key}=unknown\n" for key in METRICS))
            a.write_text(data)
            guest = data.replace("host", "guest").replace("WingVIn", "VODKA")
            b.write_text(guest)
            result = compare(b, a)
            self.assertNotIn("secret", result)
            self.assertLess(result.index("WingVIn"), result.index("VODKA"))
            for broken in (data, "", guest + "role=host\n", guest.replace("11", "10"),
                           guest.replace("unknown", "secret"), guest + "x=" + "x"*65536,
                           guest + "build_check=Same version, build differs\n"):
                b.write_text(broken)
                with self.assertRaises(ValueError):
                    compare(a, b)


class Paired(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.a, self.b = (Path(folder.name) / s for s in ("a", "b"))
        self.base = ("Bonnie & Clyde 0.4.5\nprotocol=11\nschema=3\nruntime=VODKA\n"
                     + "".join(f"{k}=0\n" for k in METRICS))
        self.capture = ("paired_ms=5100\npaired_older_events=0\npaired_requests=2\n"
                        "paired_confirmations=1\npaired_cancel_Timeout=1\n"
                        "paired_event_ms=0,Start\npaired_event_ms=500,MarkSent\n"
                        "paired_event_ms=500,Ride(Requested(0))\n"
                        "paired_event_ms=501,Ride(Observed(Some(-1)))\n"
                        "paired_event_ms=5100,MarkSent\n")
        self.peer = self.capture.replace("MarkSent", "MarkReceived")

    def run_pair(self, first, second):
        self.a.write_text(self.base + "role=host\n" + first)
        self.b.write_text(self.base + "role=guest\n" + second)
        return compare(self.b, self.a)

    def test_marks_and_deltas(self):
        result = self.run_pair(self.capture, self.peer + "extra=private-canary\n")
        self.assertIn("paired_cancel_Timeout", result)
        self.assertIn("4600", result)
        self.assertNotIn("private-canary", result)
        self.assertNotIn("Ride(", result)

    def test_partial_or_unmatched(self):
        for peer in ("", self.capture, self.peer.replace("0,Start", "0,Left"),
                     self.peer.replace("older_events=0", "older_events=1"),
                     self.peer.replace("5100,MarkReceived", "5100,Held")):
            result = self.run_pair(self.capture, peer)
            self.assertIn("unaligned", result)
            self.assertNotIn("4600", result)

    def test_invalid_or_oversized_events(self):
        for bad in ("paired_requests=3\n", "paired_event_ms=5101,MarkSent\n",
                    "paired_event_ms=10,MarkSent\n", "paired_requests_extra=private\n",
                    "paired_event_ms=5100,private\n", "paired_event_ms=5100,Held\n" * 60):
            with self.assertRaises(ValueError):
                self.run_pair(self.capture + bad, self.peer)

    def test_no_false_pairing_on_missing_field_or_mixed_sender(self):
        a = self.capture.replace("500,MarkSent", "500,MarkReceived")
        b = self.peer.replace("500,MarkReceived", "500,MarkSent")
        self.assertIn("unaligned", self.run_pair(a, b))
        with self.assertRaises(ValueError):
            self.run_pair(self.capture.replace("paired_ms=5100", "x=0"), self.peer)
        with self.assertRaises(ValueError):
            self.run_pair(self.capture, self.peer + "foot_snaps_per_min=private-canary\n")

    def test_exact_capacity_and_normalized_rates(self):
        a = self.capture + "paired_event_ms=5100,Held\n" * 59
        b = self.peer + "paired_event_ms=5100,Held\n" * 59
        result = self.run_pair(a + "foot_snaps_per_min=0.25\n", b)
        self.assertIn("0.25", result)
        self.assertIn("host sent", result)

    def test_single_mark_guest_leads(self):
        result = self.run_pair(self.peer.replace("5100,MarkReceived", "5100,Held"),
                               self.capture.replace("5100,MarkSent", "5100,Held"))
        self.assertIn("guest sent", result)
        self.assertNotIn("unaligned", result)


if __name__ == "__main__":
    unittest.main()
