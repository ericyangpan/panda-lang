"""Run shared CLI and file mutation cases on the host and extra test volumes."""

import errno
import os
from pathlib import Path
import plistlib
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager

MAC_VOLUMES = ("Case-sensitive APFS", "HFS+", "ExFAT", "MS-DOS FAT32")


def eject_image(image, mount):
    # Unmounting an APFS volume can remove its mount point before the backing
    # disk is released. Resolve the temporary image again on every attempt.
    target = image.resolve()
    for _ in range(3):
        info = plistlib.loads(subprocess.check_output(["hdiutil", "info", "-plist"]))
        disks = [entry["system-entities"][0]["dev-entry"] for entry in info["images"]
                 if entry.get("image-path") and Path(entry["image-path"]).resolve() == target]
        if not disks:
            if mount.is_mount():
                raise RuntimeError(f"cannot locate test image for {mount}")
            return
        device, = disks
        result = subprocess.run(["diskutil", "eject", device], capture_output=True)
        if result.returncode == 0:
            return
    result.check_returncode()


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
        eject_image(image, mount)


@contextmanager
def linked_directory(link, target):
    if os.name == "nt":
        # Directory junctions do not require Windows Developer Mode.
        subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", link, target], check=True)
    else:
        link.symlink_to(target, target_is_directory=True)
    try:
        if os.name == "nt" and link.lstat().st_reparse_tag != stat.IO_REPARSE_TAG_MOUNT_POINT:
            raise AssertionError(f"Expected a directory junction at {link}")
        if not link.samefile(target):
            raise AssertionError(f"{link} does not resolve to {target}")
        yield
    finally:
        if os.name == "nt":
            link.rmdir()
        else:
            link.unlink()


def check_roles(panda, app):
    # Include a loose source outside src/ to exercise destination checks
    # independently of package loading.
    scripts = app / "scripts"
    scripts.mkdir()
    (scripts / "loose.panda").write_bytes(b"fn main()\n  uses Console\n\n  do print(42)\n")
    producers = [
        ("doc",),
        ("build",),
        ("build", "--target", "native"),
        ("build", "src/main.panda"),
        ("build", "scripts/loose.panda", "--target", "native"),
    ]
    for name in ("child.panda", "child.PANDA"):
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

    foreign = app.parent / "outside"
    panda(app.parent, "init", "outside")
    (foreign / "keep").write_bytes(b"keep")
    (foreign / "input.panda").write_bytes(b"fn main()\n  uses Console\n\n  do   print(1)")
    (foreign / "Panda.lock").write_bytes(b"other lock")
    for prefix in ("src/target", "scripts/target"):
        slot = prefix + "/standalone/wasm"
        with linked_directory(app / slot, foreign):
            for command in producers:
                panda(app, *command, "-o", slot + "/keep", expect=1)
            for command in ("fmt", "fix", "check", "build", "run"):
                panda(app, command, slot + "/input.panda", expect=1)
                panda(app, command, slot, expect=1)
            panda(app, "pkg", "lock", slot, expect=1)
            assert (foreign / "input.panda").read_bytes() == b"fn main()\n  uses Console\n\n  do   print(1)"
            assert (foreign / "Panda.lock").read_bytes() == b"other lock"
            assert (foreign / "keep").read_bytes() == b"keep"
            assert not (foreign / "target").exists()

    panda(app, "verify")


def check_physical_roles(panda, mount):
    # A junction or symlink outside the project can hide the reserved leaf.
    panda(mount, "init", "outer")
    panda(mount, "init", "inner")
    panda(mount, "init", "consumer")
    outer = mount / "outer"
    consumer = mount / "consumer"
    inner = mount / "inner"
    alias = mount / "via"
    before = [(consumer / name).read_bytes() for name in ("Panda.toml", "Panda.lock")]
    for slot in ("src/child.panda", "src/target", "target/wasm", "target/standalone/native", "src"):
        root = outer / slot
        if slot == "src":
            root.rename(outer / "old")
        root.parent.mkdir(exist_ok=True, parents=True)
        inner.rename(root)
        with linked_directory(alias, root):
            panda(mount, "check", "via", expect=1)
            panda(root, "check", ".", expect=1)
            panda(root / "src", "build", "..", expect=1)
            panda(consumer, "pkg", "add", "inner", "--path", "../via", expect=1)
            assert [(consumer / name).read_bytes() for name in ("Panda.toml", "Panda.lock")] == before
            assert not (root / "target").exists()
        root.rename(inner)
    with linked_directory(alias, inner):
        panda(mount, "check", "via")
        panda(consumer, "pkg", "add", "inner", "--path", "../via")
        panda(consumer, "check", "--locked")


def check_spelling(panda, mount, decomposes):
    name = "Café"
    panda(mount, "init", name, "--name", "cafe")
    app = mount / name
    panda(mount, "verify", name)
    panda(mount, "init", "측정", "--name", "sensor", "--lib")
    panda(app, "pkg", "add", "sensor", "--path", "../측정")
    panda(app, "verify")
    for _ in range(2):
        panda(mount, "build", name)
        panda(app, "doc", "-o", "Résumé")
    assert (app / "target/wasm/Café.wasm").read_bytes().startswith(b"\0asm")
    report = app / "Résumé"
    before = report.read_bytes()
    panda(app, "build", "-o", "RÉSUMÉ", expect=1)
    assert report.read_bytes() == before
    if decomposes:
        panda(app, "build", "-o", "Re\u0301sume\u0301")
        assert report.read_bytes().startswith(b"\0asm")
        panda(app, "doc", "-o", "Résumé")
        assert report.read_bytes() == before
        assert os.listdir(app).count("Re\u0301sume\u0301") == 1
    else:
        # A spelling-preserving volume must refuse both directions of an alias.
        panda(app, "build", "-o", "Re\u0301sume\u0301", expect=1)
        (app / "cafe\u0301.txt").write_bytes(b"keep")
        panda(app, "build", "-o", "café.txt", expect=1)
        assert (app / "cafe\u0301.txt").read_bytes() == b"keep"
    (app / "Kä").write_bytes(b"keep")
    panda(app, "build", "-o", "Kä", expect=1)
    assert (app / "Kä").read_bytes() == b"keep"


def check_parallel_builds(panda, app, default):
    # Exercise OS-level coordination between independent processes. One
    # output shares its parent with the lock, the other two do not.
    lock = app / "Panda.lock"
    expected = lock.read_bytes()
    wasm = default.read_bytes()
    local = app / "local.wasm"
    external = app.parent / "external.wasm"
    with ThreadPoolExecutor(max_workers=4) as pool:
        for initial in (None, b"stale", expected):
            if initial is None:
                lock.unlink()
            else:
                lock.write_bytes(initial)
            default.unlink()
            local.write_bytes(b"old")
            external.unlink(missing_ok=True)
            flags = ("--locked",) if initial == expected else ()
            jobs = [
                pool.submit(panda, app, "build", *flags),
                pool.submit(panda, app, "build", *flags, "-o", local.name),
                pool.submit(panda, app, "build", *flags, "-o", "../external.wasm"),
                pool.submit(panda, app, "pkg", "lock"),
            ]
            for job in jobs:
                job.result()
            assert lock.read_bytes() == expected
            for output in (default, local, external):
                assert output.read_bytes() == wasm
                assert not list(output.parent.glob(".panda-stage-*"))
    panda(app, "verify")


def check_cross_volume(panda, root, mount):
    # Keep the project and its lock on one side, the dependency and output
    # on the other. Exercise both directions, with and without prior outputs.
    for project, other in ((root / "original", mount), (mount / "copy", root)):
        library = other / "matrix_lib"
        output = other / "remote.wasm"
        panda(other, "init", library.name, "--lib")
        relative = Path(os.path.relpath(library, project)).as_posix()
        panda(project, "pkg", "add", library.name, "--path", relative)
        panda(project, "build", "--locked", "-o", output)
        assert output.read_bytes().startswith(b"\0asm")

        with (library / "src/math/square.panda").open("ab") as source:
            source.write(b"\n# A new dependency revision.\n")
        output.write_bytes(b"previous")
        lock = project / "Panda.lock"
        before = lock.read_bytes()
        panda(project, "build", "--locked", "-o", output, expect=1)
        assert output.read_bytes() == b"previous" and lock.read_bytes() == before
        panda(project, "build", "-o", output)
        assert output.read_bytes().startswith(b"\0asm") and lock.read_bytes() != before
        panda(project, "check", "--locked")
        panda(project, "doc", "--locked", "-o", other / "remote.md")
        assert not list(other.glob(".panda-stage-*"))
        assert not list(project.glob(".panda-stage-*"))
        panda(project, "pkg", "remove", library.name)


def exercise(compiler, root, mount, filesystem):
    def panda(cwd, *args, expect=0):
        result = subprocess.run([compiler, *args], cwd=cwd, capture_output=True)
        if result.returncode != expect:
            raise RuntimeError(f"{filesystem}: {args}: {result!r}")

    probe = mount / "Probe"
    probe.write_bytes(b"probe")
    sensitive = not (mount / "probe").exists()
    if filesystem in MAC_VOLUMES:
        assert sensitive == (filesystem == "Case-sensitive APFS")
    probe = mount / "é"
    probe.write_bytes(b"probe")
    decomposes = "e\u0301" in os.listdir(mount)
    if filesystem in MAC_VOLUMES:
        assert decomposes == (filesystem != "Case-sensitive APFS")
    check_spelling(panda, mount, decomposes)
    marked = "Foo_\u0301Bar"
    panda(mount, "init", marked, expect=1)
    assert not (mount / marked).exists()
    panda(mount, "init", marked, "--name", "foo_bar")
    panda(mount / marked, "verify")
    nested = mount / "parent/target/standalone/wasm"
    nested.mkdir(parents=True)
    panda(nested, "init", "--name", "inner", "--lib")
    panda(mount, "init", "parent", expect=1)
    assert not (mount / "parent/Panda.toml").exists()
    panda(nested, "verify")
    panda(root, "init", "original")
    shutil.copytree(root / "original", mount / "copy")
    panda(mount / "copy", "verify")
    if filesystem != "host":
        assert root.stat().st_dev != mount.stat().st_dev, "expected two distinct filesystems"
    check_cross_volume(panda, root, mount)
    panda(mount, "init", "气象站", "--name", "weather_station")
    panda(mount, "init", "Sensors", "--lib")
    app = mount / "气象站"
    (app / "Panda.lock").unlink()
    panda(app, "pkg", "lock")
    panda(app, "pkg", "add", "sensors", "--path", "../sensors", expect=1)
    panda(app, "pkg", "add", "sensors", "--path", "../Sensors")
    main = app / "src/main.panda"
    main.write_text("fn main()\n  uses Console\n\n  do   print(42)", encoding="utf-8")
    panda(app, "fmt")
    assert main.read_bytes() == b"fn main()\n  uses Console\n\n  do print(42)\n"
    check_roles(panda, app)
    check_physical_roles(panda, mount)
    panda(app, "build")
    wasm = app / "target/wasm/气象站.wasm"
    original = wasm.read_bytes()
    assert original.startswith(b"\0asm")
    panda(app, "pkg", "pack", "--source", "-o", "../export")
    panda(mount / "export", "build", "--locked", "-o", "../export.wasm")
    assert (mount / "export.wasm").read_bytes() == original
    check_parallel_builds(panda, app, wasm)
    panda(app, "doc", "-o", "TARGET/wasm/气象站.wasm", expect=1)
    assert wasm.read_bytes() == original
    main.write_text("fn main()\n  uses Console\n\n  do print(43)\n", encoding="utf-8")
    panda(app, "build")
    assert wasm.read_bytes() != original
    panda(app, "doc", "-o", "api.md")
    assert b"weather_station" in (app / "api.md").read_bytes()
    panda(app, "build", "--target", "native")
    native = "气象站.exe" if os.name == "nt" else "气象站"
    assert (app / "target/native" / native).stat().st_size > 0
    panda(app, "build", "src/main.panda")
    assert (app / "src/target/standalone/wasm/main.wasm").is_file()
    if sensitive:
        (app / "src/MATH.PANDA").write_bytes(b"")
        panda(app, "verify", expect=1)


def volume_cases(compiler, root, mount, filesystem):
    exercise(compiler, root, mount, filesystem)
    # Probe each fixture independently. A volume without hard links can still
    # support directory symlinks, and a noexec mount can still build binaries.
    skip = []
    try:
        os.link(mount / "Probe", mount / "alias")
    except OSError as error:
        if error.errno not in (errno.ENOTSUP, errno.EPERM):
            raise
        skip.append("hard_links_")
    else:
        if filesystem in ("ExFAT", "MS-DOS FAT32"):
            raise AssertionError("expected a volume without hard links")
    with socket.socket(socket.AF_UNIX) as sock:
        try:
            sock.bind(str(mount / "socket"))
        except OSError as error:
            if error.errno != errno.ENOTSUP:
                raise
            skip.append("unix_socket_")
    if sys.platform == "linux" and os.statvfs(mount).f_flag & os.ST_NOEXEC:
        skip.append("default_artifacts_are_disjoint_across_scopes_and_targets")

    cases = [
        "names::", "paths::", "publication::", "project::files::tests",
        "project::install::", "project::manifest::", "project::tests::revisions_are_checked",
        "project::tests::batch_name_checks", "project::generate::",
        "archives::hard_links_to_precompiled_inputs",
    ]
    print(f"{filesystem} unavailable fixtures: {', '.join(skip) or 'none'}", flush=True)
    subprocess.run(
        ["cargo", "test", "--locked", "--lib", "--test", "projects", "--quiet",
         "--", *cases, *(arg for name in skip for arg in ("--skip", name))],
        env=dict(os.environ, TMPDIR=str(mount)), check=True,
    )
    print(f"{filesystem} passed", flush=True)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory() as scratch:
        directory = Path(scratch)
        host = directory / "host"
        host.mkdir()
        exercise(binary, directory, host, "host")
    if os.name == "nt":
        print("Windows directory junction protections passed", flush=True)
    print("Host filesystem passed", flush=True)
    if sys.platform == "darwin":
        for kind in MAC_VOLUMES:
            with tempfile.TemporaryDirectory() as scratch:
                directory = Path(scratch)
                with volume(directory, kind) as mounted:
                    volume_cases(binary, directory, mounted, kind)
    if sys.platform == "linux":
        shared = Path("/dev/shm")
        if os.path.ismount(shared) and os.access(shared, os.W_OK | os.X_OK):
            with tempfile.TemporaryDirectory() as scratch:
                with tempfile.TemporaryDirectory(dir=shared) as mounted:
                    volume_cases(binary, Path(scratch), Path(mounted), "/dev/shm")
