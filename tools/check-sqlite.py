#!/usr/bin/env python3
"""Cross-check the C binding and SQLite application on all three hosts."""
import argparse
from collections import Counter
from pathlib import Path
import random
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def run(*cmd, data=b"", error=None):
    result = subprocess.run(cmd, input=data, capture_output=True, timeout=60)
    if result.returncode != int(bool(error)) or (
        error and (error not in result.stderr or result.stdout)
    ) or (not error and result.stderr):
        raise RuntimeError((cmd, result.returncode, result.stdout[:256], result.stderr[:1024]))
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", required=True, type=Path)
    panda = parser.parse_args().panda.resolve()
    with tempfile.TemporaryDirectory(prefix="panda-sqlite-") as temp:
        work = Path(temp)
        sdk = ROOT / "sdk/sqlite"
        api = work / "sqlite"
        adapter = work / "approved"
        project = ROOT / "examples/0.14/frequencies"
        wasm, native = work / "freq.wasm", work / "freq"
        run(panda, "pkg", "bind", sdk / "Panda.pandao", "-o", api)
        for name in ["Panda.pandao", "Panda.pandai"]:
            if (sdk / name).read_bytes() != (api / name).read_bytes():
                raise RuntimeError(f"binding needs regeneration: {name}")
        run("cc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", api / "adapter.c",
            ROOT / "sdk/bridge/sqlite.c", "-lsqlite3", "-o", adapter)
        run(panda, "build", project, "--locked", "-o", wasm)
        run(panda, "build", project, "--locked", "--target", "native", "-o", native)
        rng = random.Random(14)
        labels = ["🐼", "工程", "a\x00b", "Panda", "Robert'); DROP TABLE events;--"]
        cases = [
            ([], 1), (labels + labels[:2], 1), (labels + labels[:2], 2),
            (["same"] * 17, 18),
            ([str(rng.randrange(1100)) for _ in range(25000)], 10),
            (["p" * 65536, "z" * 65536, "z" * 65536], 1),
        ]
        for command in [[panda, "run", project, "--locked"],
                        ["node", ROOT / "tools/run-wasm.mjs", wasm], [native]]:
            run(*command, data=b"x", error=b"main failed: NativeError")
            grant = ["--allow-native", adapter, "--"]
            run(*command, *grant, "0", data=b"invalid", error=b"main failed: NativeError")
            run(*command, *grant, "1", data=b"x\n" * 250001, error=b"main failed: NativeError")
            for rows, minimum in cases:
                counts = sorted(Counter(rows).items(), key=lambda r: (-r[1], r[0].encode()))
                expected = "".join(f"{n} {word}\n" for word, n in counts if n >= minimum)
                data = ("\r\n\n".join(rows) + "\n").encode()
                output = run(*command, *grant, str(minimum), data=data)
                if output != expected.encode():
                    raise RuntimeError((command, minimum, len(rows), output[:100]))
    print(f"SQLite passed {3 * (len(cases) + 3)} host cases")


if __name__ == "__main__":
    main()
