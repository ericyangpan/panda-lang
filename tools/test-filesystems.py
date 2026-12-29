"""Run the same project lifecycle on disposable macOS volumes."""

import errno
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from contextlib import contextmanager


@contextmanager
def volume(root, filesystem):
    image = root / "test.dmg"
    mount = root / "volume"
    mount.mkdir()
    subprocess.run(
        ["hdiutil", "create", "-quiet", "-size", "256m", "-fs", filesystem,
         "-volname", "PandaTest", image], check=True,
    )
    subprocess.run(
        ["hdiutil", "attach", "-quiet", "-nobrowse", "-mountpoint", mount, image],
        check=True,
    )
    try:
        yield mount
    finally:
        subprocess.run(["hdiutil", "detach", "-quiet", mount], check=True)


def exercise(compiler, root, mount, filesystem):
    def panda(cwd, *args, expect=0):
        result = subprocess.run([compiler, *args], cwd=cwd, capture_output=True)
        if result.returncode != expect:
            raise RuntimeError(f"{filesystem}: {args}: {result!r}")

    probe = mount / "Probe"
    probe.write_bytes(b"probe")
    assert (mount / "probe").exists() == (filesystem == "ExFAT")
    if filesystem == "ExFAT":
        try:
            os.link(probe, mount / "alias")
        except OSError as error:
            if error.errno not in (errno.ENOTSUP, errno.EPERM):
                raise
        else:
            raise AssertionError("expected a volume without hard links")

    panda(root, "init", "original")
    shutil.copytree(root / "original", mount / "copy")
    panda(mount / "copy", "verify")
    panda(mount, "init", "气象站", "--name", "weather_station")
    panda(mount, "init", "Sensors", "--lib")
    app = mount / "气象站"
    (app / "Panda.lock").unlink()
    panda(app, "pkg", "lock")
    panda(app, "pkg", "add", "sensors", "--path", "../sensors", expect=1)
    panda(app, "pkg", "add", "sensors", "--path", "../Sensors")
    main = app / "src/main.pnd"
    main.write_text("do   print(42)", encoding="utf-8")
    panda(app, "fmt")
    assert main.read_bytes() == b"do print(42)\n"
    panda(app, "verify")
    panda(app, "build")
    wasm = app / "target/wasm/气象站.wasm"
    original = wasm.read_bytes()
    assert original.startswith(b"\0asm")
    panda(app, "doc", "-o", "TARGET/wasm/气象站.wasm", expect=1)
    assert wasm.read_bytes() == original
    main.write_text("do print(43)\n", encoding="utf-8")
    panda(app, "build")
    assert wasm.read_bytes() != original
    panda(app, "doc", "-o", "api.md")
    assert b"weather_station" in (app / "api.md").read_bytes()
    panda(app, "build", "--target", "native")
    assert (app / "target/native/气象站").stat().st_size > 0
    panda(app, "build", "src/main.pnd")
    assert (app / "src/target/standalone/wasm/main.wasm").is_file()
    if filesystem == "Case-sensitive APFS":
        (app / "src/MATH.PND").write_bytes(b"")
        panda(app, "verify", expect=1)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True)
    for kind in ("Case-sensitive APFS", "ExFAT"):
        with tempfile.TemporaryDirectory() as scratch:
            directory = Path(scratch)
            with volume(directory, kind) as mounted:
                exercise(binary, directory, mounted, kind)
        print(f"{kind} passed")
