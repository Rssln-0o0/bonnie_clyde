"""Pack one local development DLL. Do not run on third-party binaries."""
import ctypes as ct
from hashlib import sha256
from pathlib import Path
import re
import subprocess
import sys
import tomllib
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def smoke(path):
    plugin = ct.CDLL(str(path))
    for name in ("DllMain", "larp_mod_main", "pengvin_mod_entry", "bc_standalone_host"):
        if not hasattr(plugin, name):
            raise ValueError(f"Missing entry {name}")
    if plugin.bc_standalone_host() != 1:
        raise ValueError("Wrong standalone host marker")
    entry = plugin.pengvin_mod_entry
    entry.argtypes = [ct.c_void_p, ct.c_void_p]
    entry.restype = ct.c_bool
    header = (ct.c_uint64 * 1)(1 | (8 << 32))
    callbacks = (ct.c_uint64 * 32)(256)
    if entry(None, callbacks) or entry(header, callbacks) or any(callbacks[1:]):
        raise ValueError("Invalid SDK header admitted")


def package(dll, dest, sdk_license, version):
    if dll.name != "bc_coop.dll" or not re.fullmatch(r"[0-9a-zA-Z.-]+", version):
        raise ValueError("Unexpected library or version")
    manifest = tomllib.loads((HERE / "mod.toml").read_text(encoding="utf8"))
    if (manifest["library"], manifest["enabled"], manifest["version"], manifest["abi"]) != (dll.name, False, version, "1.10"):
        raise ValueError("Launcher metadata does not match the build")
    # One process per load exercises process attach/detach without a game.
    for _ in range(10):
        subprocess.run([sys.executable, __file__, "--smoke", dll], check=True, timeout=15)
    files = {
        "bonnie-clyde/bc_coop.dll": dll,
        "bonnie-clyde/mod.toml": HERE / "mod.toml",
        "bonnie-clyde/icon.svg": HERE.parent / "wingvin-w0/icon.svg",
        "INSTALL.md": HERE / "INSTALL.md",
        "docs/p2-network.md": ROOT / "docs/p2-network.md",
        "docs/p2-robberies.md": ROOT / "docs/p2-robberies.md",
        "docs/p3-combat.md": ROOT / "docs/p3-combat.md",
        "docs/install.md": ROOT / "docs/install.md",
        "docs/guide.md": ROOT / "docs/guide.md",
        "UPSTREAM.md": ROOT / "UPSTREAM.md",
        "LICENSE": ROOT / "LICENSE",
        "ATTRIBUTION.md": ROOT / "ATTRIBUTION.md",
        "FONT-LICENSE": ROOT / "mods/bc_coop/assets/FONT-LICENSE",
        "NATIVES-LICENSE": ROOT / "vendor/larp-mod-api/NATIVES-LICENSE",
        "PengVIn-SDK-LICENSE.txt": sdk_license,
    }
    data = {name: path.read_bytes() for name, path in files.items()}
    data["SHA256SUMS.txt"] = "".join(
        f"{sha256(blob).hexdigest()}  {name}\n" for name, blob in sorted(data.items())
    ).encode()
    dest.mkdir()
    output = dest / f"Bonnie-Clyde-{version}-universal.zip"
    with zipfile.ZipFile(output, "x", zipfile.ZIP_DEFLATED) as archive:
        for name, content in data.items():
            archive.writestr(name, content)
    with zipfile.ZipFile(output) as archive:
        if archive.namelist() != list(data) or any(archive.read(n) != blob for n, blob in data.items()):
            raise ValueError("Archive verification failed")
    output.with_suffix(".zip.sha256").write_text(
        f"{sha256(output.read_bytes()).hexdigest()}  {output.name}\n", encoding="ascii")
    print("10 isolated export checks passed. Verified", output)


if __name__ == "__main__":
    if sys.argv[1] == "--smoke":
        smoke(Path(sys.argv[2]).resolve(strict=True))
    else:
        package(*map(Path, sys.argv[1:4]), sys.argv[4])
