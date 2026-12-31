"""Verify a local Panda kit against a trusted compiler and the checkout's license."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
import distribute as dist

SQUARE = "examples/0.1/square.panda"
MIDPOINT = b"""use std.math

fn main()
  uses Console

  do print(math.midpoint(-3, 0))
  do print(math.midpoint(Int.min, Int.max))
"""


def check_resources(resources, names):
    for name in ("README.md", "docs/tooling/installation.md", "docs/LICENSE", SQUARE):
        dist.require(name in names, f"missing kit resource {name}")
    license_hash = dist.file_hash(ROOT / "LICENSE")
    dist.require(dist.file_hash(resources / "docs/LICENSE") == license_hash,
                 "installed docs/LICENSE differs from the checkout license")
    shipped = dist.locations(names)
    for name in names:
        if name.lower().endswith(".md"):
            data = (resources / name).read_bytes()
            dist.require(data.strip(), f"empty guide {name}")
            dist.require(dist.offline_guide(name, data, shipped, shipped) == data,
                         f"non-local guide reference in {name}")
    return license_hash


def exercise(work, exe, resources, version):
    # Only the installed copy of the verified compiler runs. No host grants.
    env = dict(os.environ, HOME=str(work), USERPROFILE=str(work),
               TEMP=str(work), TMP=str(work), TMPDIR=str(work))

    def run(*args):
        result = subprocess.run([exe, *args], cwd=work, env=env, input=b"",
                                capture_output=True, timeout=120)
        dist.require(result.returncode == 0 and not result.stderr,
                     f"panda {args[0]} failed ({result.returncode}): {result.stderr[:500]!r}")
        return result.stdout

    dist.require(run("--version") == f"panda {version}\n".encode(),
                 "installed compiler version differs from the kit")
    run("init", "hello")
    report = json.loads(run("verify", "hello", "--json"))
    dist.require(report["version"] == 1 and report["ok"] is True and not report["diagnostics"]
                 and report["tests"] and all(test["passed"] is True for test in report["tests"])
                 and all(report["stages"][stage]["status"] == "passed"
                         for stage in ("check", "lint", "test")),
                 "panda verify hello did not pass all stages")
    dist.require(run("run", "hello", "--locked") == b"144\n", "unexpected hello output")
    dist.require(run("run", resources / SQUARE) == b"144\n", "unexpected square.panda output")
    (work / "midpoint.panda").write_bytes(MIDPOINT)
    dist.require(run("run", "midpoint.panda") == b"-2\n-1\n", "unexpected midpoint output")


def verify(kit, expected, panda):
    dist.require(dist.HEX.fullmatch(expected), "expected a lowercase SHA-256 digest")
    dist.plain(kit)
    with kit.open("rb") as archive:
        data = archive.read(dist.LIMIT + 1)
    dist.require(dist.digest(data) == expected, "archive SHA-256 mismatch")
    doc, files = dist.unpack(data)
    version = doc["version"]
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    release = re.search(r'^version = "([^"]+)"', cargo, re.M)
    dist.require(release and version == release[1], "kit and checkout versions differ")
    compiler_hash = dist.file_hash(panda)
    dist.require(os.access(panda, os.X_OK), "trusted compiler is not executable")
    dist.require(doc["files"][dist.BIN] == compiler_hash,
                 "kit compiler differs from the trusted executable")

    with tempfile.TemporaryDirectory(prefix="panda-verify-") as directory:
        work = Path(directory).resolve()
        prefix = work / "kit"
        dist.install(prefix, doc, files)
        info = dist.status(prefix)
        exe = prefix / dist.BIN
        resources = prefix / "versions" / version
        dist.require(info == {"active": version, "versions": [version],
                              "executable": str(exe), "resources": str(resources)},
                     "unexpected fresh installation status")
        dist.require(dist.file_hash(exe) == compiler_hash, "installed compiler changed")
        license_hash = check_resources(resources, doc["files"])
        exercise(work, exe, resources, version)
        dist.require(dist.status(prefix) == info, "installation changed during verification")
    return {"host": doc["host"], "compiler": version, "compilerSha256": compiler_hash,
            "kitSha256": expected, "licenseSha256": license_hash}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--kit", type=Path, required=True, help="local development kit ZIP")
    parser.add_argument("--sha256", required=True, help="trusted SHA-256 of the complete ZIP")
    parser.add_argument("--panda", type=Path, required=True, help="independently verified compiler")
    args = parser.parse_args()
    print(json.dumps(verify(args.kit, args.sha256, args.panda), sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError,
            zipfile.BadZipFile, zlib.error, EOFError, RuntimeError) as error:
        print(f"panda kit verification: {error}", file=sys.stderr)
        sys.exit(1)
