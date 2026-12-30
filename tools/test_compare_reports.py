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


if __name__ == "__main__":
    unittest.main()
