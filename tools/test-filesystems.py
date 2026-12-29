"""Run shared CLI cases on the host and disposable macOS volumes."""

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


@contextmanager
def linked_directory(link, target):
    if os.name == "nt":
        # Directory junctions do not require Windows Developer Mode.
        subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", link, target], check=True)
    else:
        link.symlink_to(target, target_is_directory=True)
    try:
        yield
    finally:
        if os.name == "nt":
            link.rmdir()
        else:
            link.unlink()


def check_roles(panda, app, links):
    # Include a loose source outside src/ to exercise destination checks
    # independently of package loading.
    scripts = app / "scripts"
    scripts.mkdir()
    (scripts / "loose.pnd").write_bytes(b"do print(42)\n")
    producers = [
        ("doc",),
        ("build",),
        ("build", "--target", "native"),
        ("build", "src/main.pnd"),
        ("build", "scripts/loose.pnd", "--target", "native"),
    ]
    for name in ("child.pnd", "child.PND"):
        panda(app, "init", f"src/{name}", "--lib", expect=1)
        assert not (app / "src" / name).exists()

    for prefix in ("target", "src/target", "scripts/target"):
        for suffix in ("", "/standalone", "/standalone/wasm", "/native"):
            slot = prefix + suffix
            dest = app / slot
            dest.parent.mkdir(parents=True, exist_ok=True)
            for command in producers:
                panda(app, *command, "-o", slot, expect=1)
            panda(app, "init", slot, "--lib", expect=1)
            assert not dest.exists()

    for prefix in ("target", "src/target"):
        conflict = app / prefix / "standalone" / "NATIVE"
        conflict.write_bytes(b"keep")
        panda(app, "verify", expect=1)
        panda(app, "build", expect=1)
        assert conflict.read_bytes() == b"keep"
        conflict.unlink()

    if links:
        foreign = app.parent / "outside"
        panda(app.parent, "init", "outside")
        (foreign / "keep").write_bytes(b"keep")
        (foreign / "input.pnd").write_bytes(b"do   print(1)")
        (foreign / "Panda.lock").write_bytes(b"other lock")
        for prefix in ("src/target", "scripts/target"):
            slot = prefix + "/standalone/wasm"
            with linked_directory(app / slot, foreign):
                for command in producers:
                    panda(app, *command, "-o", slot + "/keep", expect=1)
                for command in ("fmt", "fix", "check", "build", "run"):
                    panda(app, command, slot + "/input.pnd", expect=1)
                    panda(app, command, slot, expect=1)
                panda(app, "pkg", "lock", slot, expect=1)
                assert (foreign / "input.pnd").read_bytes() == b"do   print(1)"
                assert (foreign / "Panda.lock").read_bytes() == b"other lock"
                assert (foreign / "keep").read_bytes() == b"keep"
                assert not (foreign / "target").exists()

    panda(app, "verify")


def exercise(compiler, root, mount, filesystem):
    def panda(cwd, *args, expect=0):
        result = subprocess.run([compiler, *args], cwd=cwd, capture_output=True)
        if result.returncode != expect:
            raise RuntimeError(f"{filesystem}: {args}: {result!r}")

    probe = mount / "Probe"
    probe.write_bytes(b"probe")
    sensitive = not (mount / "probe").exists()
    if filesystem != "host":
        assert sensitive == (filesystem == "Case-sensitive APFS")
    if filesystem == "ExFAT":
        try:
            os.link(probe, mount / "alias")
        except OSError as error:
            if error.errno not in (errno.ENOTSUP, errno.EPERM):
                raise
        else:
            raise AssertionError("expected a volume without hard links")

    marked = "Foo_\u0301Bar"
    panda(mount, "init", marked, expect=1)
    assert not (mount / marked).exists()
    panda(mount, "init", marked, "--name", "foo_bar")
    panda(mount / marked, "verify")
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
    check_roles(panda, app, filesystem != "ExFAT")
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
    native = "气象站.exe" if os.name == "nt" else "气象站"
    assert (app / "target/native" / native).stat().st_size > 0
    panda(app, "build", "src/main.pnd")
    assert (app / "src/target/standalone/wasm/main.wasm").is_file()
    if sensitive:
        (app / "src/MATH.PND").write_bytes(b"")
        panda(app, "verify", expect=1)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory() as scratch:
        directory = Path(scratch)
        host = directory / "host"
        host.mkdir()
        exercise(binary, directory, host, "host")
    print("Host filesystem passed", flush=True)
    if sys.platform != "darwin":
        sys.exit(0)
    for kind in ("Case-sensitive APFS", "ExFAT"):
        with tempfile.TemporaryDirectory() as scratch:
            directory = Path(scratch)
            with volume(directory, kind) as mounted:
                exercise(binary, directory, mounted, kind)
                # Use the same deterministic mid-write interleavings as host CI.
                subprocess.run(
                    ["cargo", "test", "--locked", "--lib", "project::files::tests"],
                    env=dict(os.environ, TMPDIR=str(mounted)), check=True,
                )
        print(f"{kind} passed")
