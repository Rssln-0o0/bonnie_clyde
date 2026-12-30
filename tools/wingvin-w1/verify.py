"""Load only the trusted local W2 build and verify its Windows entry surface."""
import ctypes as ct
import sys
from pathlib import Path

def verify(path):
    plugin = ct.CDLL(str(path.resolve(strict=True)))
    for legacy in ("larp_mod_main", "DllMain"):
        if hasattr(plugin, legacy):
            raise RuntimeError(f"Unexpected legacy export {legacy}")
    entry = plugin.pengvin_mod_entry
    entry.argtypes = [ct.c_void_p, ct.c_void_p]
    entry.restype = ct.c_bool
    header = (ct.c_uint64 * 1)(1 | (8 << 32))
    callbacks = (ct.c_uint64 * 32)(256)
    if entry(None, callbacks) or entry(header, callbacks) or any(callbacks[1:]):
        raise RuntimeError("Invalid ABI header reached registration")
    print("WingVIn export and invalid-header rejection verified.")

if __name__ == "__main__":
    verify(Path(sys.argv[1]))
