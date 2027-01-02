"""Create and install offline, host-specific Panda archives. Python 3.9+."""
import argparse
from contextlib import contextmanager
from hashlib import sha256
import io
import json
import os
from pathlib import Path, PurePosixPath
import platform
import posixpath
import re
import stat
import subprocess
import sys
import tempfile
from urllib.parse import unquote, urlsplit
import zipfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
BIN = "bin/panda" + (".exe" if os.name == "nt" else "")
MANIFEST = "Panda.dist.json"
KIT_LICENSE = "docs/LICENSE"
LIMIT = 128 << 20
HOSTS = {"darwin": "macos", "linux": "linux", "win32": "windows"}
ARCHES = {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "arm64", "aarch64": "arm64"}
VERSION = re.compile(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}")
HEX = re.compile(r"[a-f0-9]{64}")
TOOLS = {"tools/" + name for name in (
    "run-wasm.mjs", "json.mjs", "decimal.mjs", "standard.mjs", "distribute.py",
    "memory-workloads.mjs", "agent-benchmark.py", "benchmark.py", "fuzz-programs.py", "check-workspace.py",
    "check-stream.py", "check-service.py", "check-numbers.py", "check-zlib.py", "check-sqlite.py",
    "check-time.py", "check-collection-limits.py", "test-agent-benchmark.py",
    "sdk_cases.py", "check-base64.py", "check-csv.py", "check-hex.py", "check-url.py",
    "check-log-summary.py",
)}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def host():
    system = HOSTS.get(sys.platform)
    arch = ARCHES.get(platform.machine().lower())
    require(system and arch, "unsupported host")
    return f"{system}-{arch}"


def digest(data):
    return sha256(data).hexdigest()


def validate_name(name):
    require(isinstance(name, str) and len(name) <= 1024, "invalid archive filename")
    for part in name.split("/"):
        require(re.fullmatch(r"[A-Za-z0-9_][-A-Za-z0-9_.]{0,239}", part)
                and not part.endswith(".")
                and not re.fullmatch(r"(con|prn|aux|nul|com[0-9]|lpt[0-9])",
                                     part.split(".")[0], re.I),
                f"non-portable archive filename {name!r}")
    require(name == BIN or name == "README.md" or name in TOOLS
            or re.fullmatch(r"tools/[-a-z]+\.(?:py|mjs)", name)
            or name.split("/", 1)[0] in {"docs", "examples", "benchmarks", "schemas", "sdk"},
            f"unexpected package member {name!r}")


def unique_keys(items):
    require(len(items) == len(dict(items)), "duplicate manifest key")
    return dict(items)


def checked_manifest(raw):
    require(len(raw) <= 4 << 20, "oversized distribution manifest")
    doc = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_keys)
    require(isinstance(doc, dict) and set(doc) == {"format", "version", "host", "files"}
            and type(doc["format"]) is int and doc["format"] == 1, "invalid distribution manifest")
    require(isinstance(doc["version"], str) and VERSION.fullmatch(doc["version"]),
            "expected an exact release version")
    require(doc["host"] == host(), f"expected a {host()} package")
    files = doc["files"]
    require(isinstance(files, dict) and 0 < len(files) <= 4096 and BIN in files,
            "invalid file inventory")
    seen = {}
    for name, expected in files.items():
        validate_name(name)
        require(isinstance(expected, str) and HEX.fullmatch(expected),
                f"invalid checksum for {name!r}")
        parts = name.split("/")
        for end in range(1, len(parts) + 1):
            key = "/".join(parts[:end])
            item = (key, end == len(parts))
            require(seen.setdefault(key.lower(), item) == item, f"conflicting path {key!r}")
    return doc


def binary_version(panda):
    version = subprocess.check_output([str(panda), "--version"], timeout=30, text=True).strip()
    require(version.startswith("panda ") and VERSION.fullmatch(version[6:]),
            "expected a Panda development compiler")
    return version[6:]


def local_roots():
    home = Path.home()
    return [(home, "/panda/user"), (ROOT, "/panda/compiler"),
            (Path(tempfile.gettempdir()), "/panda/tmp"),
            (Path(os.getenv("CARGO_HOME", home / ".cargo")), "/cargo"),
            (Path(os.getenv("RUSTUP_HOME", home / ".rustup")), "/rustup")]


def spellings(path):
    # rustc remaps textually. Include both a symlink spelling and its target.
    for name in (path.absolute(), path.resolve()):
        if name.parent != name:
            yield str(name)
            if os.name == "nt":
                yield name.as_posix()
                yield "\\\\?\\" + str(name)


def path_markers(extra, *, binary):
    roots = [p for p, _ in local_roots()] + list(extra)
    # Shared system defaults such as /tmp can also be ordinary OS constants.
    paths = {p for root in roots for p in spellings(root)
             if p not in {"/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"}}
    needles = {p.replace("\\", "/") for p in paths}
    if binary:
        needles.update(("/Users/", "/home/", "/.cargo/registry/src/", "/.rustup/toolchains/"))
    return {value.encode(encoding).lower()
            for path in needles for value in (path, path.replace("/", "\\"))
            for encoding in ("utf-8", "utf-16-le")}


def contains_path(data, markers):
    data = data.lower()
    return any(marker in data for marker in markers)


def check_paths(data, extra=()):
    """Inspect the final bytes, including native linker strings on Windows."""
    require(not contains_path(data, path_markers(extra, binary=True)),
            "artifact contains a local build path. Rebuild with tools/distribute.py build")


def check_kit_paths(files, compiler_dir):
    check_paths(files[BIN], [compiler_dir])
    # Inspect uncompressed resources too. The bundled checker itself
    # contains generic directory names, so match actual local roots here.
    markers = path_markers([compiler_dir], binary=False)
    for name, data in files.items():
        if name != BIN:
            require(not contains_path(data, markers), f"local build path in kit resource {name}")


def check_build_output(messages, binary):
    # A previous compiler can still exist at the requested path even when
    # this Cargo invocation wrote its executable somewhere else.
    outputs = []
    for line in messages.splitlines():
        if not line.startswith(b"{"):
            continue
        event = json.loads(line)
        if (event.get("reason") == "compiler-artifact" and event.get("executable")
                and event["target"]["name"] == "panda" and "bin" in event["target"]["kind"]
                and Path(event["manifest_path"]).resolve() == ROOT / "Cargo.toml"):
            outputs.append(Path(event["executable"]).resolve())
    require(outputs == [binary.resolve()],
            "Cargo did not report the expected Panda executable. Use Cargo with --target-dir support.")


def build(target, install):
    target = target.resolve()
    rustc = os.getenv("RUSTC", "rustc")
    sysroot = Path(subprocess.check_output([rustc, "--print", "sysroot"], cwd=ROOT,
                                           encoding="utf-8").rstrip("\r\n"))
    require(sysroot.is_absolute(), "expected an absolute rustc sysroot")
    roots = [*local_roots(), (target, "/panda/target"), (sysroot, "/rustc")]
    if install:
        install = install.resolve()
        roots.append((install, "/panda/install"))
        args = ["install", "--path", str(ROOT), "--root", str(install)]
        binary = install / BIN
    else:
        args = ["build", "--release", "--message-format=json-render-diagnostics"]
        binary = target / "release" / Path(BIN).name
    # macOS kits always include LLVM and LLD. Other platforms can build the
    # same in-process driver with a prepared host-specific LLVM tree.
    if sys.platform == "darwin" or os.environ.get("PANDA_LLVM_DIR"):
        args.extend(["--features", "embedded-llvm"])
    # Applies to dependencies too. Cargo 1.88 does not accept trim-paths.
    # Last match wins, so bind the most specific directory last.
    remaps = {key: to for root, to in roots for key in spellings(root)}
    env = os.environ.copy()
    if sys.platform == "darwin":
        env["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
    flags = env.get("CARGO_ENCODED_RUSTFLAGS", "\x1f".join(env.get("RUSTFLAGS", "").split()))
    options = [flags] if flags else []
    for key in sorted(remaps, key=lambda path: (len(path), path)):
        require("\x1f" not in key, "invalid build path separator")
        options.append(f"--remap-path-prefix={key}={remaps[key]}")
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(options)
    cargo = subprocess.run(["cargo", *args, "--locked", "--target-dir", str(target)],
                           cwd=ROOT, env=env, check=True, stdout=None if install else subprocess.PIPE)
    if not install:
        check_build_output(cargo.stdout, binary)
    data = binary.read_bytes()
    check_paths(data, [target, sysroot / "lib/rustlib"])
    return {"compiler": str(binary), "version": binary_version(binary), "sha256": digest(data)}


def locations(names):
    return set(names) | {str(p) for name in names for p in PurePosixPath(name).parents}


# The guides use inline links, sometimes with a type such as `Array[T]` in
# the label. Ignore inline code and fenced samples containing Panda calls.
DOC_LINK = re.compile(r"`+[^`\n]*`+|!?\[((?:[^\[\]\n]|\[[^\[\]\n]*\])*)\]\(([^()\s]+)\)")


def offline_guide(name, data, tracked, shipped):
    def replace(match):
        label, href = match.groups()
        if href is None:
            return match[0]
        url = urlsplit(href)
        if url.scheme or url.netloc or not url.path:
            return match[0]
        path = posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(url.path)))
        if path in shipped:
            return match[0]
        if path == "LICENSE" and KIT_LICENSE in shipped:
            target = posixpath.relpath(KIT_LICENSE, posixpath.dirname(name))
            return match[0].replace(f"]({href})", f"]({url._replace(path=target).geturl()})")
        require(path in tracked and (path.startswith(("src/", "tests/", ".github/", "tools/"))
                                    or path in {"Cargo.toml", "Cargo.lock", "build.rs"}),
                f"unresolved link in {name}: {href}")
        # A local kit needs to remain readable without a repository URL.
        if label.strip("`") in {path, posixpath.basename(path)}:
            return f"`{path}`"
        return f"{label} (`{path}`)"

    result = []
    fence = None
    for line in data.decode().splitlines(keepends=True):
        marker = line.lstrip()[:3]
        if marker in ("```", "~~~"):
            if fence is None:
                fence = marker
            elif marker == fence:
                fence = None
        elif fence is None:
            line = DOC_LINK.sub(replace, line)
        result.append(line)
    return "".join(result).encode()


def resources():
    # Only tracked resources enter a kit. Never walk build trees or vendor caches.
    paths = set(subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0"))
    names = {p for p in paths if p.startswith(("docs/", "examples/", "benchmarks/", "schemas/", "sdk/"))}
    names |= TOOLS | {"README.md"}
    # Keep the license under docs/ so existing format-1 installers accept it.
    require(KIT_LICENSE not in names, f"conflicting path {KIT_LICENSE!r}")
    sources = {name: name for name in names}
    sources[KIT_LICENSE] = "LICENSE"
    require(set(sources.values()) <= paths, "untracked distribution input")
    tracked, shipped = locations(paths), locations(sources)
    files = {}
    for name, source in sorted(sources.items()):
        path = ROOT / source
        require(path.is_file() and not linked(path), f"missing or linked input {source}")
        data = path.read_bytes()
        files[name] = offline_guide(name, data, tracked, shipped) if name.endswith(".md") else data
    return files


def inputs(panda):
    return {BIN: panda.read_bytes(), **resources()}


def bundle(version, files):
    raw = (json.dumps({"format": 1, "host": host(), "version": version,
                      "files": {name: digest(data) for name, data in files.items()}},
                      sort_keys=True, indent=2) + "\n").encode()
    checked_manifest(raw)
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as output:
        for name, content in sorted({**files, MANIFEST: raw}.items()):
            entry = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = (stat.S_IFREG | (0o755 if name == BIN else 0o644)) << 16
            output.writestr(entry, content, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return data.getvalue()


def check_macos_compiler(panda):
    # A local Cargo build can have the same version but rely on external tools.
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        empty = root / "empty"
        empty.mkdir()
        isolated = {key: str(empty) for key in ("PATH", "SDKROOT", "DEVELOPER_DIR")}
        source = ROOT / "examples/0.1/countdown.panda"
        output = root / "countdown"
        result = subprocess.run([panda.resolve(), "build", source, "--target", "native",
                                 "-o", output], cwd=root, env=isolated, capture_output=True,
                                timeout=90)
        require(result.returncode == 0 and output.is_file(),
                "the macOS kit requires a compiler with embedded LLVM and LLD. "
                "Rebuild with tools/distribute.py build")


def create(panda, out):
    version = binary_version(panda)
    expected = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)
    require(expected and expected[1] == version, "compiler and checkout versions differ")
    if sys.platform == "darwin":
        check_macos_compiler(panda)
    files = inputs(panda)
    check_kit_paths(files, panda.parent)
    data = bundle(version, files)
    unpack(data)
    path = out / f"panda-{version}-{host()}.zip"
    out.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as f:
        f.write(data)
    return {"archive": str(path), "sha256": digest(data), "host": host(), "version": version}


def unpack(data):
    require(len(data) <= LIMIT, "archive exceeds the size limit")
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        members = z.infolist()
        require(len(members) <= 4097 and sum(item.file_size for item in members) <= LIMIT,
                "oversized distribution")
        names = set()
        for item in members:
            name = item.filename
            require(name == item.orig_filename and name not in names and not item.is_dir()
                    and stat.S_ISREG(item.external_attr >> 16)
                    and item.compress_type == zipfile.ZIP_DEFLATED and not item.flag_bits & 1,
                    "duplicate or unsupported archive entry")
            names.add(name)
        require(MANIFEST in names, "missing distribution manifest")
        doc = checked_manifest(z.read(MANIFEST))
        require(names == {*doc["files"], MANIFEST}, "archive does not match inventory")
        files = {name: z.read(name) for name in names}
    for name, expected in doc["files"].items():
        require(digest(files[name]) == expected, f"checksum mismatch for {name}")
    return doc, files


def linked(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    return stat.S_ISLNK(info.st_mode) or bool(getattr(info, "st_file_attributes", 0) & 0x400)


def plain(path, directory=False):
    require(not linked(path) and (path.is_dir() if directory else path.is_file()),
            f"missing or linked installation path {path}")


def file_hash(path):
    plain(path)
    with path.open("rb") as f:
        data = f.read(LIMIT + 1)
    require(len(data) <= LIMIT, f"oversized file {path}")
    return digest(data)


def inspect_version(root, version):
    plain(root, True)
    plain(root / MANIFEST)
    with (root / MANIFEST).open("rb") as stream:
        doc = checked_manifest(stream.read((4 << 20) + 1))
    require(doc["version"] == version, "installed version name mismatch")
    for name, expected in doc["files"].items():
        path = root / name
        for parent in reversed(path.relative_to(root).parents):
            plain(root / parent, True)
        require(file_hash(path) == expected, f"modified installed file {path}")
    return doc["files"][BIN]


def key(version):
    return tuple(map(int, version.split(".")))


def status(prefix):
    plain(prefix, True)
    plain(prefix / "bin", True)
    versions = prefix / "versions"
    plain(versions, True)
    actual = file_hash(prefix / BIN)
    entries = {}
    for path in versions.iterdir():
        require(VERSION.fullmatch(path.name), f"unexpected version directory {path}")
        entries[path.name] = inspect_version(path, path.name)
    matches = [v for v, value in entries.items() if value == actual]
    require(len(matches) == 1, "active compiler differs from its installed copy")
    return {"active": matches[0], "versions": sorted(entries, key=key),
            "executable": str(prefix / BIN), "resources": str(versions / matches[0])}


@contextmanager
def exclusive(prefix):
    plain(prefix, True)
    lock = prefix / ".panda-install.lock"
    guard = lock.open("xb")
    try:
        with guard:
            yield
    finally:
        lock.unlink()


def write_version(directory, version, files):
    directory.mkdir()
    for name, data in files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as f:
            f.write(data)
        if name == BIN:
            path.chmod(0o755)
    inspect_version(directory, version)


def activate(prefix, work, version, current=None):
    source = prefix / "versions" / version
    expected = inspect_version(source, version)
    staged = work / "new-compiler"
    with staged.open("xb") as f:
        f.write((source / BIN).read_bytes())
    staged.chmod(0o755)
    require(file_hash(staged) == expected, "compiler changed during activation")
    if current is not None:
        previous = prefix / "versions" / current / BIN
        require(file_hash(prefix / BIN) == file_hash(previous), "active compiler changed")
    os.replace(staged, prefix / BIN)


def install(prefix, doc, files):
    require(not prefix.exists() and not linked(prefix), "install requires a new prefix")
    prefix.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=prefix.parent) as tmp:
        root = Path(tmp) / "kit"
        (root / "versions").mkdir(parents=True)
        (root / "bin").mkdir()
        version = doc["version"]
        write_version(root / "versions" / version, version, files)
        activate(root, Path(tmp), version)
        status(root)
        require(not prefix.exists() and not linked(prefix), "installation prefix changed")
        root.rename(prefix)


def switch(prefix, update=None, selected=None):
    with exclusive(prefix), tempfile.TemporaryDirectory(dir=prefix) as tmp:
        info = status(prefix)
        current = info["active"]
        work = Path(tmp)
        if update is None:
            options = [v for v in info["versions"] if key(v) < key(current)]
            require(options and (selected is None or selected in options),
                    "no matching earlier version is installed")
            version = selected or options[-1]
        else:
            doc, files = update
            version = doc["version"]
            require(key(version) > key(current), "upgrade requires a newer version")
            destination = prefix / "versions" / version
            if version in info["versions"]:
                require(files[MANIFEST] == (destination / MANIFEST).read_bytes(),
                        "another build of this version is installed")
            else:
                require(all(file_hash(prefix / "versions" / v / BIN) != doc["files"][BIN]
                            for v in info["versions"]), "duplicate compiler binary")
                write_version(work / version, version, files)
                (work / version).rename(destination)
        activate(prefix, work, version, current)


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    compile_cmd = commands.add_parser("build", help="build a path-remapped release compiler from source")
    compile_cmd.add_argument("--target-dir", type=Path, default=ROOT / "target")
    compile_cmd.add_argument("--install", type=Path, help="install a seed under this prefix")
    pack = commands.add_parser("create", help="build an archive from a matching local compiler")
    pack.add_argument("--panda", type=Path, required=True)
    pack.add_argument("--out", type=Path, required=True)
    for name in ["install", "upgrade", "rollback", "status"]:
        cmd = commands.add_parser(name)
        cmd.add_argument("--prefix", type=Path, required=True)
        if name in ("install", "upgrade"):
            cmd.add_argument("archive", type=Path)
            cmd.add_argument("--sha256", required=True, help="trusted SHA-256 of the complete archive")
        elif name == "rollback":
            cmd.add_argument("--version", help="select an earlier installed version")
    args = parser.parse_args()
    if args.action == "build":
        return build(args.target_dir, args.install)
    if args.action == "create":
        return create(args.panda.resolve(), args.out)
    prefix = args.prefix.expanduser().absolute()
    if args.action in ("install", "upgrade"):
        require(HEX.fullmatch(args.sha256), "expected a lowercase SHA-256 digest")
        with args.archive.open("rb") as f:
            data = f.read(LIMIT + 1)
        require(digest(data) == args.sha256, "archive SHA-256 mismatch")
        package = unpack(data)
        if args.action == "install":
            install(prefix, *package)
        else:
            switch(prefix, update=package)
    elif args.action == "rollback":
        switch(prefix, selected=args.version)
    return status(prefix)


if __name__ == "__main__":
    try:
        print(json.dumps(run(), sort_keys=True))
    except (OSError, ValueError, subprocess.SubprocessError, zipfile.BadZipFile, zlib.error,
            EOFError, RecursionError) as error:
        print(f"panda distribution: {error}", file=sys.stderr)
        sys.exit(1)
