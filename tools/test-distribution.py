"""Exercise an offline install, upgrade, rollback and a rejected activation."""
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch
import zipfile

sys.dont_write_bytecode = True
import distribute as dist


def run(*args, fail=False, cwd=None, env=None):
    proc = subprocess.run(args, capture_output=True, cwd=cwd, timeout=120, env=env)
    if proc.returncode != int(fail) or b"Traceback" in proc.stderr:
        raise AssertionError(f"{args}: {proc.returncode} {proc.stdout!r} {proc.stderr!r}")
    return proc.stdout


def tool(*args, fail=False):
    output = run(sys.executable, dist.__file__, *args, fail=fail)
    return None if fail else json.loads(output)


def previous_binary(root):
    if len(sys.argv) > 2:
        return Path(sys.argv[2]).resolve()
    # CI also exercises switching on hosts without a previous Panda build.
    code = root / "fixture.rs"
    code.write_text('fn main() { println!("panda 0.0.1"); }\n')
    fixture = root / Path(dist.BIN).name
    run("rustc", code, "-o", fixture)
    return fixture


def invalid_archives():
    binary = b"placeholder"
    metadata = dict(format=1, version="0.0.1", host=dist.host(), files={dist.BIN: dist.digest(binary)})
    for entry, manifest in [
        ("../outside", metadata),
        ("docs/../../outside", metadata),
        ("docs/CON.txt", metadata),
        ("docs/linked", metadata),
        (dist.BIN, dict(metadata, host="wrong")),
        (dist.BIN, dict(metadata, format=True)),
        (dist.BIN, dict(metadata, format=1.0)),
        (dist.BIN, dict(metadata, files={dist.BIN: "0" * 64})),
    ]:
        if entry != dist.BIN:
            manifest = dict(metadata, files={**metadata["files"], entry: dist.digest(binary)})
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            for name in {dist.BIN, dist.MANIFEST, entry}:
                info = zipfile.ZipInfo(name)
                info.create_system = 3
                info.external_attr = (0o120777 if name == "docs/linked" else 0o100644) << 16
                z.writestr(info, json.dumps(manifest).encode() if name == dist.MANIFEST else binary,
                           compress_type=zipfile.ZIP_DEFLATED)
        yield buf.getvalue()


def check_checkout_bytes(root, files):
    # Different hosts must get the same resource bytes before packaging.
    paths = sorted((set(files) - {dist.BIN, dist.KIT_LICENSE}) | {"LICENSE"})
    names = b"".join(path.encode() + b"\0" for path in paths)
    for mode in ("input", "true"):
        prefix = (root / mode).as_posix() + "/"
        subprocess.run(["git", "-c", f"core.autocrlf={mode}", "checkout-index",
                        f"--prefix={prefix}", "-z", "--stdin"],
                       cwd=dist.ROOT, input=names, check=True, timeout=120)
    changed = [p for p in paths
               if (root / "input" / p).read_bytes() != (root / "true" / p).read_bytes()]
    assert not changed, f"kit resources depend on core.autocrlf: {changed}"


def check_guides(files):
    # Every local link left in the kit must resolve against the kit alone.
    shipped = dist.locations(files)
    for name, data in files.items():
        if name.endswith(".md"):
            assert dist.offline_guide(name, data, shipped, shipped) == data
    assert dist.offline_guide("README.md", b"[LICENSE](LICENSE)", {"LICENSE"}, shipped) == (
        b"[LICENSE](docs/LICENSE)")
    assert dist.offline_guide("docs/tooling/guide.md", b"[MIT](../../LICENSE#notice)",
                              {"LICENSE"}, shipped) == b"[MIT](../LICENSE#notice)"
    name = "docs/guide.md"
    shipped = dist.locations({name, "examples/hello.panda"})
    tracked = shipped | {"tests/check.rs"}
    keep = (b"[examples](../examples) [hello](../examples/hello.panda#main)\n"
            b"[top](#top) [external](https://example.com) `[inline](missing)`\n"
            b"```panda\n[call](missing)\n```\n")
    data = keep + b"[`Array[T]`](../tests/check.rs) [check.rs](../tests/check.rs)\n"
    expected = keep + b"`Array[T]` (`tests/check.rs`) `tests/check.rs`\n"
    assert dist.offline_guide(name, data, tracked, shipped) == expected
    try:
        dist.offline_guide(name, b"[missing](../tests/missing.rs)", tracked, shipped)
    except ValueError as error:
        assert "unresolved link" in str(error)
    else:
        raise AssertionError("untracked source link survived packaging")


def check_license_inputs(compiler):
    tracked = dist.TOOLS | {"README.md"}
    for names, message in [(tracked, "untracked distribution input"),
                           (tracked | {"LICENSE", "docs/LICENSE"}, "conflicting path")]:
        with patch.object(dist.subprocess, "check_output", return_value="\0".join(names).encode()):
            try:
                dist.inputs(compiler)
            except ValueError as error:
                assert message in str(error)
            else:
                raise AssertionError("invalid license input survived packaging")


def check_build_output(root):
    expected = root / "isolated" / "release" / Path(dist.BIN).name
    expected.parent.mkdir(parents=True)
    expected.write_bytes(b"previous compiler")

    def artifact(path, manifest=dist.ROOT / "Cargo.toml"):
        return json.dumps({"reason": "compiler-artifact", "target": {"name": "panda", "kind": ["bin"]},
                           "executable": str(path), "manifest_path": str(manifest), "fresh": True}).encode()

    current = artifact(expected)
    finished = b'{"reason":"build-finished","success":true}'
    dist.check_build_output(current + b"\n" + finished, expected)
    for output in (finished, artifact(root / expected.name), artifact(expected, root / "Cargo.toml")):
        try:
            dist.check_build_output(output, expected)
        except ValueError as error:
            assert "--target-dir" in str(error)
        else:
            raise AssertionError("unconfirmed compiler accepted for distribution")


def exercise(root, compiler):
    check_build_output(root)
    for spelling in [str(root / "private.rs"), "/home/other/.cargo/dep.rs",
                     r"C:\Users\other\project\main.rs"]:
        for encoding in ("utf-8", "utf-16-le"):
            try:
                dist.check_paths(b"\0binary" + spelling.encode(encoding) + b"\0", [root])
            except ValueError as error:
                assert "local build path" in str(error)
                assert spelling not in str(error)
            else:
                raise AssertionError("private path passed distribution checks")
    # Literal examples of generic prefixes are safe. An absolute local
    # path copied into a guide or generated sample must block the archive.
    files = {dist.BIN: b"compiler", "docs/guide.md": b"/Users/ /home/"}
    dist.check_kit_paths(files, root)
    for encoding in ("utf-8", "utf-16-le"):
        spelling = str(root / "private")
        files["docs/guide.md"] = spelling.encode(encoding)
        try:
            dist.check_kit_paths(files, root)
        except ValueError as error:
            assert "docs/guide.md" in str(error) and spelling not in str(error)
        else:
            raise AssertionError("local path in a kit resource survived packaging")
    check_license_inputs(compiler)
    release = tool("create", "--panda", compiler, "--out", root / "one")
    other = tool("create", "--panda", compiler, "--out", root / "two")
    new = release["version"]
    assert release["sha256"] == other["sha256"]
    current = [release["archive"], "--sha256", release["sha256"]]
    tool("create", "--panda", compiler, "--out", root / "one", fail=True)
    package = dist.unpack(Path(current[0]).read_bytes())
    check_checkout_bytes(root, package[0]["files"])
    check_guides(package[1])
    license_bytes = (dist.ROOT / "LICENSE").read_bytes()
    assert "LICENSE" not in package[1] and package[1]["docs/LICENSE"] == license_bytes
    assert package[0]["files"]["docs/LICENSE"] == dist.digest(license_bytes)
    fresh = ["--prefix", root / "fresh"]
    info = tool("install", *current, *fresh)
    assert info["active"] == new and tool("status", *fresh) == info
    notice = Path(info["resources"]) / "docs/LICENSE"
    assert notice.read_bytes() == license_bytes
    notice.write_bytes(b"modified")
    tool("status", *fresh, fail=True)
    prefix = root / "开发 Panda"
    dest = ["--prefix", prefix]
    tool("install", current[0], "--sha256", "0" * 64, *dest, fail=True)
    assert not prefix.exists()
    for data in [*invalid_archives(), b"truncated"]:
        bad = root / "bad.zip"
        bad.write_bytes(data)
        tool("install", bad, "--sha256", dist.digest(data), *dest, fail=True)
        assert not prefix.exists() and not (root / "outside").exists()
    existing = root / "unrelated"
    existing.mkdir()
    (existing / "keep").write_bytes(b"mine")
    tool("install", *current, "--prefix", existing, fail=True)
    assert (existing / "keep").read_bytes() == b"mine"
    earlier = previous_binary(root)
    old = dist.binary_version(earlier)
    previous = dist.bundle(old, {dist.BIN: earlier.read_bytes()})
    archived = root / "previous.zip"
    archived.write_bytes(previous)
    original = [archived, "--sha256", dist.digest(previous)]
    info = tool("install", *original, *dest)
    legacy = Path(info["resources"])
    assert not (legacy / "docs/LICENSE").exists()
    exe = Path(info["executable"])
    assert dist.binary_version(exe) == old
    tool("install", *current, *dest, fail=True)
    tool("rollback", *dest, fail=True)
    with patch.object(dist.os, "replace", side_effect=OSError("busy")):
        try:
            dist.switch(prefix, update=package)
        except OSError as error:
            assert str(error) == "busy"
        else:
            raise AssertionError("should reject failed activation")
    assert dist.binary_version(exe) == old and tool("status", *dest)["active"] == old
    info = tool("upgrade", *current, *dest)
    assert info["active"] == new and info["versions"] == [old, new]
    assert (Path(info["resources"]) / "docs/LICENSE").read_bytes() == license_bytes
    assert not (legacy / "docs/LICENSE").exists()
    assert dist.binary_version(exe) == new
    tool("upgrade", *current, *dest, fail=True)
    tool("upgrade", *original, *dest, fail=True)
    tool("rollback", "--version", "5.0.0", *dest, fail=True)
    assert tool("rollback", *dest)["active"] == old
    assert dist.binary_version(exe) == old
    assert tool("upgrade", *current, *dest)["active"] == new
    assert dist.binary_version(exe) == new
    assets = Path(info["resources"])
    assert (assets / "sdk/std/map.panda").is_file()
    # Resolve the installed projects and their relative dependencies from
    # outside the checkout. Include standalone scripts and design examples.
    examples = assets / "examples"
    packages = sorted(examples.rglob("Panda.toml"))
    scripts = sorted(examples.glob("*/*.panda"))
    assert packages and scripts
    for manifest in packages:
        run(exe, "verify", manifest.parent, cwd=root)
    for source in scripts:
        run(exe, "check", source, cwd=root)
        run(exe, "lint", source, cwd=root)
    codecs = ("base64", "csv", "hex", "url")
    for name in codecs:
        run(exe, "verify", assets / "sdk" / name, cwd=root)
    for check in (*codecs, "log-summary", "numbers", "service", "sqlite", "stream", "time",
                  "workspace", "zlib"):
        run(sys.executable, assets / f"tools/check-{check}.py", "--help", cwd=root)
    run(sys.executable, assets / "tools/test-agent-benchmark.py", exe, cwd=root)
    app = assets / "examples/0.4/report"
    expected = run(exe, "run", app, "--locked", cwd=root)
    assert expected.startswith(b"42\n")
    wasm = root / "report.wasm"
    run(exe, "build", app, "--locked", "-o", wasm, cwd=root)
    assert run("node", assets / "tools/run-wasm.mjs", wasm, cwd=root) == expected
    assert not (assets / "tools/__pycache__").exists()
    run(exe, "init", "demo", cwd=root)
    for name in codecs:
        run(exe, "pkg", "add", name, "--sdk", cwd=root / "demo")
        source = Path(name) / "src" / f"{name}.panda"
        assert (root / "demo/vendor" / source).read_bytes() == (assets / "sdk" / source).read_bytes()
    run(exe, "verify", "demo", cwd=root)
    run(exe, "build", "demo", "--locked", "--target", "native", cwd=root)
    assert run(root / ("demo/target/native/demo" + exe.suffix), cwd=root) == b"144\n"
    if sys.platform == "darwin":
        # Exercise the executable independently of both the checkout and its
        # installed resources. No SDK discovery, assemblers or linkers in PATH.
        empty = root / "empty"
        empty.mkdir()
        isolated = {key: str(empty) for key in ("PATH", "SDKROOT", "DEVELOPER_DIR")}
        compiler_copy = root / "standalone panda"
        shutil.copy2(exe, compiler_copy)
        assert (assets / "docs/licenses/llvm.txt").is_file()
        for mode in ("size", "balanced", "speed"):
            output = root / f"program-{mode}"
            run(compiler_copy, "build", app, "--locked", "--target", "native",
                "--optimize", mode, "-o", output, cwd=root, env=isolated)
            assert run(output, cwd=root, env=isolated) == expected
        gui = root / "DeepSeek"
        run(compiler_copy, "build", examples / "desktop/deepseek", "--locked",
            "--target", "native", "--host", "gui", "-o", gui, cwd=root, env=isolated)
        run("codesign", "--verify", "--strict", gui, cwd=root)
        for executable in (compiler_copy, gui):
            deps = run("otool", "-L", executable, cwd=root).splitlines()[1:]
            assert deps and all(line.strip().startswith((b"/usr/lib/", b"/System/Library/"))
                                for line in deps), deps
    assert tool("status", *dest) == info
    # A modified stable executable must survive even a requested rollback.
    exe.write_bytes(b"local change")
    tool("status", *dest, fail=True)
    tool("rollback", "--version", old, *dest, fail=True)
    assert exe.read_bytes() == b"local change"
    shutil.copyfile(compiler, exe)
    (assets / "sdk/std/map.panda").write_bytes(b"changed")
    tool("status", *dest, fail=True)
    print(json.dumps({"host": release["host"], "previous": old, "active": new,
                      "projectsVerified": len(packages), "scriptsChecked": len(scripts),
                      "sha256": release["sha256"], "archiveBytes": Path(current[0]).stat().st_size,
                      "previousCompiler": "Panda" if len(sys.argv) > 2 else "fixture"}))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        exercise(Path(temp), Path(sys.argv[1]).resolve())
