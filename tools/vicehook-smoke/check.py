"""Run from an x64 MSVC developer prompt with an SDK inc directory and a trusted local B&C ASI."""
import ctypes as ct
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

CORE = """scriptRegister scriptUnregister scriptWait nativeInit nativePush64 nativeCall nativeExists
keyboardHandlerRegister keyboardHandlerUnregister blockGameInput drawRect drawText showNotification
logLine spawnPed getHookVersion getGameVersion"""
EXTRA = """scriptRegisterAdditionalThread pedWornKeys pedWornEquip pedWornRemove getVehicleParts
vehicleModFits addVehiclePart removeVehiclePart vehiclePlateGet vehiclePlateSet
drawTextFont drawPoly drawLine drawImage"""


def worker(folder, vk, legacy, footer):
    host = ct.CDLL(str(folder / "ViceHook.dll"))
    host.exercise.argtypes = [ct.c_wchar_p, ct.c_int, ct.c_int, ct.c_char_p]
    host.exercise.restype = ct.c_int
    result = host.exercise(str(folder / "bc_coop.asi"), int(vk), int(legacy), footer.encode() or None)
    if result:
        raise RuntimeError(f"ViceHook mock failed at check {result} in host.cpp")


def run(inc, asi, legacy=False, footer=""):
    if asi.suffix.lower() != ".asi":
        raise ValueError("Expected a local .asi")
    for extended, vk in [(False, 0x70), (True, 0x78)]:
        with tempfile.TemporaryDirectory(prefix="bc-vh-") as temp:
            folder = Path(temp)
            # Keep SDK declarations for type checking. Only the mock exports are linked.
            header = (inc / "main.h").read_text(encoding="utf-8-sig")
            (folder / "sdk.h").write_text(header.replace("__declspec(dllimport)", ""), encoding="utf-8")
            shutil.copyfile(inc / "types.h", folder / "types.h")
            names = CORE.split() + (EXTRA.split() if extended else [])
            (folder / "mock.def").write_text("EXPORTS\n" + "\n".join(names), encoding="ascii")
            shutil.copyfile(asi, folder / "bc_coop.asi")
            shutil.copyfile(Path(__file__).with_name("host.cpp"), folder / "host.cpp")
            subprocess.run(["cl", "/nologo", "/std:c++17", "/utf-8", "/LD", "host.cpp",
                            "/link", "/DEF:mock.def", "/OUT:ViceHook.dll"], cwd=folder, check=True)
            settings = folder / "bc_coop" / "settings.txt"
            if extended:
                settings.parent.mkdir()
                settings.write_text("menu_key = F9\n", encoding="ascii")
            subprocess.run([sys.executable, str(Path(__file__).resolve()), "--worker", temp, str(vk), str(int(legacy)), footer],
                           cwd=folder, timeout=45, check=True)
            if extended and settings.read_text(encoding="utf-8") != "menu_key = F9\n":
                raise ValueError("Saved binding changed")
            print(asi.name, "extended F9" if extended else "core F1", "10 reloads passed")


if __name__ == "__main__":
    if sys.argv[1] == "--worker":
        worker(Path(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5])
    else:
        run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), "--v030" in sys.argv[3:],
            sys.argv[sys.argv.index("--footer")+1] if "--footer" in sys.argv else "")
