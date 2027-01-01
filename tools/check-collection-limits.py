"""Exercise growth beyond the public 2**24 initial collection length limit."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "benchmarks/large_collections"
LIMIT = 1 << 24
HALF = LIMIT // 2
# A map rebuilds its index at half load. The next distinct insertion requests
# twice the maximum initial array length. Existing values and snapshots survive.
CASES = {
    "growth": [HALF, HALF + 1, 0, HALF - 1, -7, HALF, "true"],
    "slice": [LIMIT + 2, 37, LIMIT + 1, -7, 31],
    "sort": [LIMIT + 1, -2, 9, 9, 9, -2],
    "merge": [LIMIT + 2, -1, 9, 9, 11, 9],
    "selected": [LIMIT + 1, 1, LIMIT - 1, LIMIT + 1],
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    args = parser.parse_args()
    # Run one process at a time. The largest case keeps over 16 million keys.
    with tempfile.TemporaryDirectory() as work:
        for name, rows in CASES.items():
            source = FIXTURES / (name + ".panda")
            expected = "".join(f"{value}\n" for value in rows).encode()
            for target in ("wasm", "native"):
                suffix = ".wasm" if target == "wasm" else (".exe" if os.name == "nt" else "")
                binary = Path(work) / (name + suffix)
                subprocess.run([args.panda.resolve(), "build", source, "--target", target,
                                "-o", binary], check=True, timeout=180)
                cmd = ["node", ROOT / "tools/run-wasm.mjs", binary] if target == "wasm" else [binary]
                run = subprocess.run(cmd, capture_output=True, timeout=180)
                if run.returncode or run.stderr or run.stdout != expected:
                    raise RuntimeError(f"{name} ({target}) expected {expected!r}, got {run!r}")
                print(f"{name} ({target}) passed", flush=True)


if __name__ == "__main__":
    main()
