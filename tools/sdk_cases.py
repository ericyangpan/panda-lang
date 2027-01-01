"""Check a public SDK consumer on the embedded Wasm, Node and native hosts."""

from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def _run(label, command, data=b"", timeout=120):
    try:
        result = subprocess.run(command, input=data, capture_output=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise SystemExit(f"{label}: {error}") from error
    if result.returncode or result.stderr:
        raise SystemExit(f"{label} exited {result.returncode}: {result.stderr[:2048]!r}")
    return result.stdout


@contextmanager
def build(panda, package, program):
    """Build a temporary consumer of sdk/<package> and yield a byte-for-byte checker."""
    root = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix=f"panda-{package}-") as tmp:
        work = Path(tmp)
        source = root / "sdk" / package
        library = work / package
        shutil.copytree(source / "src", library / "src")
        shutil.copyfile(source / "Panda.toml", library / "Panda.toml")
        app = work / "consumer"
        (app / "src").mkdir(parents=True)
        (app / "src" / "main.panda").write_bytes(program.encode())
        (app / "Panda.toml").write_bytes((
            '[package]\nname = "consumer"\nversion = "0.1.0"\n\n'
            f'[dependencies]\n{package} = {{ path = "../{package}", version = "*" }}\n'
        ).encode())
        _run(f"{package} lock", [panda, "pkg", "lock", app])
        wasm = work / "program.wasm"
        native = work / ("program.exe" if os.name == "nt" else "program")
        for target, path in [("wasm", wasm), ("native", native)]:
            _run(f"{package} {target}", [panda, "build", app, "--locked", "--target", target, "-o", path])

        def check(data, expected, label="cases", timeout=120):
            for host, command in [
                ("embedded", [panda, "run", app, "--locked"]),
                ("node", ["node", root / "tools" / "run-wasm.mjs", wasm]),
                ("native", [native]),
            ]:
                key = f"{package} {label} {host}"
                actual = _run(key, command, data, timeout)
                if actual != expected:
                    offset = next((i for i, (a, b) in enumerate(zip(actual, expected)) if a != b),
                                  min(len(actual), len(expected)))
                    raise SystemExit(
                        f"{key} at byte {offset}: expected {expected[offset:offset + 80]!r}, "
                        f"got {actual[offset:offset + 80]!r}"
                    )

        yield check
