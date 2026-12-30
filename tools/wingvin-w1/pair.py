"""Build private Windows test archives from a single source snapshot."""
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def snapshot():
    files = [ROOT / name for name in ("Cargo.toml", "Cargo.lock", "LICENSE", "ATTRIBUTION.md",
                                      "UPSTREAM.md", ".github/INSTALL.txt", "tools/wingvin-w0/icon.svg")]
    for tree in ("mods", "vendor", "crates", "tools/wingvin-w1"):
        files.extend(p for p in (ROOT / tree).rglob("*") if p.is_file()
                     and not {"target", ".git", "__pycache__"}.intersection(p.relative_to(ROOT).parts))
    hashes = [f"{digest(p)}  {p.relative_to(ROOT).as_posix()}" for p in sorted(files)]
    return sha256("\n".join(hashes).encode()).hexdigest()


def verify_exports(path, wing):
    import shutil
    tool = shutil.which("dumpbin")
    if not tool:
        vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
        vs = subprocess.check_output([vswhere, "-latest", "-products", "*", "-requires",
                                      "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                                      "-property", "installationPath", "-utf8"], encoding="utf8").strip()
        tool = max(Path(vs).glob("VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe"))
    exports = subprocess.check_output([tool, "/exports", path], text=True, errors="replace")
    expected = {"pengvin_mod_entry"} if wing else {"larp_mod_main", "DllMain"}
    for name in ("pengvin_mod_entry", "larp_mod_main", "DllMain"):
        found = re.search(r"^\s*\d+\s+\w+\s+\w+\s+" + name + r"(?:\s+=\s+.*)?\s*$", exports, re.M) is not None
        if found != (name in expected):
            raise ValueError(f"Unexpected export status for {name} in {path.name}")


def archive(path, files, stamp):
    content = {name: p.read_bytes() for name, p in files.items()}
    content["BUILD.txt"] = stamp.encode()
    content["SHA256SUMS.txt"] = "".join(
        f"{sha256(data).hexdigest()}  {name}\n" for name, data in sorted(content.items())
    ).encode()
    with zipfile.ZipFile(path, "x", zipfile.ZIP_DEFLATED) as out:
        for name, data in content.items():
            out.writestr(name, data)
    with zipfile.ZipFile(path) as check:
        if check.namelist() != list(content) or any(check.read(k) != v for k, v in content.items()):
            raise ValueError(f"Archive verification failed for {path.name}")


def main(sdk, out):
    out.mkdir(parents=True, exist_ok=False)
    before = snapshot()
    now = str(int(time.time()))
    env = dict(os.environ, BC_PAIRED_BUILD_UNIX=now, CARGO_TARGET_DIR=str(out / "asi"))
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "bc_coop"],
                   check=True, cwd=ROOT, env=env)
    subprocess.run(["pwsh", "-NoProfile", "-File", str(HERE / "build.ps1"),
                    "-Upstream", str(sdk), "-Out", str(out / "wing")], check=True, cwd=ROOT, env=env)
    if snapshot() != before:
        raise RuntimeError("Source changed during the paired build")
    stamp = f"Private W2 test build {now}\nSource snapshot SHA256 {before}\nProtocol 11\n"
    asi = out / "asi/debug/bc_coop.dll"
    package = out / "wing/bonnie-clyde"
    verify_exports(asi, False)
    verify_exports(package / "bc_coop.dll", True)
    names = {"bc_coop.dll", "mod.toml", "icon.svg", "LICENSE", "ATTRIBUTION.md",
             "NATIVES-LICENSE", "PengVIn-SDK-LICENSE.txt"}
    if {p.name for p in package.iterdir()} != names:
        raise ValueError("Unexpected WingVIn package contents")
    if not re.search(r"^enabled\s*=\s*false\s*$", (package / "mod.toml").read_text(), re.M):
        raise ValueError("WingVIn package must start disabled")
    dist = out / "dist"
    dist.mkdir()
    wing = {"bonnie-clyde/" + name: package / name for name in sorted(names)}
    wing["README.md"] = HERE / "README.md"
    legacy = {"bc_coop.asi": asi, "INSTALL.txt": ROOT / ".github/INSTALL.txt",
              "LICENSE": ROOT / "LICENSE", "ATTRIBUTION.md": ROOT / "ATTRIBUTION.md",
              "NATIVES-LICENSE": ROOT / "vendor/larp-mod-api/NATIVES-LICENSE"}
    for loader, files in [("WingVIn", wing), ("ASI", legacy)]:
        files["UPSTREAM.md"] = ROOT / "UPSTREAM.md"
        files["W2-testing.md"] = HERE / "testing.md"
        archive(dist / f"Bonnie-Clyde-W2-{loader}.zip", files, stamp)
    (dist / "SHA256SUMS.txt").write_text("".join(
        f"{digest(p)}  {p.name}\n" for p in sorted(dist.glob("*.zip"))), encoding="ascii")
    print(f"Verified paired builds in {dist}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("Usage: python pair.py PINNED_SDK_CHECKOUT NEW_OUTPUT_DIRECTORY")
    main(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve())
