"""Build and verify one development candidate from three pinned Panda checkouts.

All inputs are from a trusted checkout or the same CI run. Receipts bind bytes,
not publisher identity. No operation in this tool pushes, deploys or signs.
"""
import argparse
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from zipfile import BadZipFile, ZIP_DEFLATED, ZipFile

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import distribute as dist
import git_checkout
from distribute import file_hash, require
from verify_vsix import verify_vsix

PINS = ROOT / ".github/ecosystem.json"
SYSTEMS = {"macos": "darwin", "linux": "linux", "windows": "win32"}
SHA = re.compile("[0-9a-f]{40}")
PYTHON = (sys.executable, "-B")
KIT_TOOL = ROOT / "tools/verify-kit.py"
CORPUS = ROOT / "tools/check-release.py"
MANIFEST = "ecosystem.json"


def load(data):
    return json.loads(data, object_pairs_hook=dist.unique_keys)


def read(path):
    dist.plain(path)
    return load(path.read_bytes())


def dump(path, data):
    path.write_bytes((json.dumps(data, sort_keys=True, indent=2, allow_nan=False) + "\n").encode())


def captured(*args, cwd=ROOT):
    return subprocess.check_output(args, cwd=cwd).decode().strip()


def version():
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    label = re.search(r'^version = "([^"]+)"', cargo, re.M)[1]
    require(dist.VERSION.fullmatch(label), "expected exact compiler version")
    return label


def revision(path):
    head = git_checkout.checkout(path, path.name, strict=True)["revision"]
    require(SHA.fullmatch(head), "expected full Git commit")
    return head


def pins():
    dist.plain(PINS)
    committed = subprocess.check_output(
        ["git", "show", "HEAD:.github/ecosystem.json"], cwd=ROOT, env=git_checkout.git_environment())
    require(PINS.read_bytes() == committed, "ecosystem pins differ from the committed version")
    selected = load(committed)
    require(set(selected) == {"website", "tooling", "archives"}, "unexpected ecosystem pin fields")
    for key in ("website", "tooling"):
        require(SHA.fullmatch(selected[key]), f"pin {key} to a full commit")
    require(isinstance(selected["archives"], dict), "invalid archive pins")
    for label, entry in selected["archives"].items():
        require(dist.VERSION.fullmatch(label) and label != version()
                and set(entry) == {"website", "sha256"} and SHA.fullmatch(entry["website"])
                and dist.HEX.fullmatch(entry["sha256"]), "invalid archive pin")
    return selected


def edition_upgrades(website):
    """Map original, reproducible snapshots to their published site content."""
    path = website / "release/edition-upgrades.json"
    if not path.exists():
        return {}
    upgrades = read(path)
    for label, entry in upgrades.items():
        require(dist.VERSION.fullmatch(label) and set(entry) == {"sourceSha256", "publishedSha256"}
                and all(dist.HEX.fullmatch(digest) for digest in entry.values()),
                "invalid website edition upgrade")
    return upgrades


def check_editions(website, selected):
    """Reject a release that would replace any retained website edition."""
    release = read(website / "release/ecosystem.json")
    history = read(website / "release/archives.json")
    current = release["compilerVersion"]
    editions = release["website"]["editions"]
    preview = version()
    require(history == selected["archives"],
            "archive pins in .github/ecosystem.json differ from the retained website editions")
    require(current in editions, "missing release edition")
    if preview != current:
        require(current in history, "missing last published release edition")
        require(read(website / "release/preview.json")["compilerVersion"] == preview,
                "website preview targets another compiler")
    upgrades = edition_upgrades(website)
    for label, upgrade in upgrades.items():
        require(label in history and history[label]["sha256"] == upgrade["publishedSha256"]
                and (label == current or label not in editions or editions[label] in upgrade.values()),
                "website edition upgrade differs from its release")
    # The last public tree of an independent preview can differ from the
    # original candidate. Editions already archived by that candidate cannot.
    for label, digest in editions.items():
        if label != current:
            published = upgrades.get(label, {}).get("publishedSha256", digest)
            require(label in history and history[label]["sha256"] == published,
                    f"missing or changed release archive {label}")
    for label in history:
        require(dist.key(label) < dist.key(preview) and
                (label in editions or dist.key(current) < dist.key(label)),
                f"unexpected archive version {label}")


def check_inputs(website, tooling, panda):
    selected = pins()
    require(revision(website) == selected["website"], "check out the pinned website revision")
    check_editions(website, selected)
    if tooling is not None:
        require(revision(tooling) == selected["tooling"], "check out the pinned tooling revision")
        require(file_hash(tooling / "grammars/panda.tmLanguage.json") ==
                file_hash(website / "vendor/panda.tmLanguage.json"), "website grammar differs from tooling")
    if panda is not None:
        require(tooling is not None, "supply --tooling to check compiler contracts")
        env = dict(os.environ, PANDA=str(panda.resolve()))
        subprocess.run(["node", "scripts/verify-docs.js", "--diff"], cwd=website, env=env, check=True)
        subprocess.run(["node", "scripts/grammar.mjs"], cwd=tooling, env=env, check=True)
    print("Verified companion inputs and retained website editions")


def sources():
    selected = pins()
    return {"compiler": revision(ROOT), "website": selected["website"], "tooling": selected["tooling"]}


@contextmanager
def new_directory(dest):
    """A failed attempt never leaves a partially validated candidate."""
    require(not dest.exists() and not dest.is_symlink(), f"choose a new output directory: {dest}")
    dest.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        folder = Path(tmp) / "out"
        folder.mkdir()
        yield folder
        folder.rename(dest)


def files(root):
    dist.plain(root, True)
    for item in sorted(root.rglob("*")):
        require(not dist.linked(item), f"linked artifact: {item.name}")
        if not item.is_dir():
            dist.plain(item)
            yield item


def inventory(root, exclude=()):
    """Digest an unambiguous list of exact relative names and file digests."""
    rows = [[item.relative_to(root).as_posix(), file_hash(item)]
            for item in files(root) if item not in exclude]
    require(rows, f"missing files in {root.name}")
    data = json.dumps(sorted(rows), separators=(",", ":")).encode()
    return {"files": len(rows), "sha256": sha256(data).hexdigest()}


def validate_host(report, kit, refs, expected):
    """Validate the actual archive, not just the producer's JSON report."""
    installation, corpus = report["installation"], report["corpus"]
    host = installation["host"]
    system, arch = host.split("-")
    require(system in SYSTEMS and arch in {"x86_64", "arm64"} and corpus["platform"] == SYSTEMS[system],
            "host and corpus platform disagree")
    label = version()
    require(report["format"] == 1 and report["sourceRevisions"] == refs, "host used different sources")
    require(corpus["compiler"] == installation["compiler"] == label, "host compiler version mismatch")
    require(kit.name == f"panda-{label}-{host}.zip", "kit filename does not match the host")
    dist.plain(kit)
    require(kit.stat().st_size <= dist.LIMIT, "oversized kit")
    require(file_hash(kit) == installation["kitSha256"], "kit digest mismatch")
    binary = "bin/panda.exe" if system == "windows" else "bin/panda"
    with ZipFile(kit) as archive:
        members = archive.infolist()
        require(len(members) <= 4097 and sum(item.file_size for item in members) <= dist.LIMIT
                and all(stat.S_ISREG(item.external_attr >> 16) and item.compress_type == ZIP_DEFLATED
                        and not item.flag_bits & 1 and item.orig_filename == item.filename
                        for item in members), "unsupported kit entries")
        require(archive.getinfo(dist.MANIFEST).file_size <= 4 << 20, "oversized kit manifest")
        manifest = load(archive.read(dist.MANIFEST))
        # The executable is host-specific. Re-derive every other byte from
        # this checkout, even if all producers omitted the same resource.
        trusted = {**expected["resources"], binary: installation["compilerSha256"]}
        names = set(trusted) | {dist.MANIFEST}
        require(set(manifest) == {"format", "host", "version", "files"}
                and type(manifest["format"]) is int and manifest["format"] == 1
                and manifest["host"] == host and manifest["version"] == label
                and manifest["files"] == trusted and names == set(archive.namelist())
                and len(names) == len(members),
                "archive inventory mismatch")
        for name, digest in manifest["files"].items():
            require(sha256(archive.read(name)).hexdigest() == digest, "changed resource " + name)
    require(manifest["files"][binary] == installation["compilerSha256"] == corpus["compilerSha256"],
            "different compiler tested and packaged")
    require(manifest["files"]["docs/LICENSE"] == installation["licenseSha256"] == file_hash(ROOT / "LICENSE"),
            "kit license differs from source")
    require(dist.HEX.fullmatch(corpus["referenceSha256"]), "missing reference build")
    require(corpus["hostRuns"] == expected["hostRuns"] > 0, "incomplete release corpus")
    native_zlib = system != "windows"
    require(corpus.get("zlib") == ("native passed" if native_zlib else "unsupported target rejected"),
            "missing zlib platform check")
    modules = len(expected["wasm"])
    require(corpus.get("pathChecks") == {
        "compilers": 2, "native": modules + int(native_zlib),
        "wasm": modules * 2, "libraryFiles": len(expected["packages"]),
    }, "incomplete build path checks")
    for field, group in (("wasmSha256", "wasm"), ("packageSha256", "packages")):
        values = corpus[field]
        require(values and sorted(values) == expected[group] and
                all(dist.HEX.fullmatch(value) for value in values.values()), f"incomplete {group} digests")
    return system, {field: corpus[field] for field in ("compiler", "hostRuns", "wasmSha256", "packageSha256")}


def corpus_inventory():
    expected = load(captured(*PYTHON, CORPUS, "--inventory"))
    expected["resources"] = {name: dist.digest(data) for name, data in dist.resources().items()}
    return expected


def build_host(args):
    refs = sources()
    panda, reference = args.panda.resolve(), args.reference.resolve()
    require(not panda.samefile(reference), "supply a separately built reference executable")
    with new_directory(args.output) as out:
        corpus = load(captured(*PYTHON, CORPUS, "--panda", panda, "--reference", reference, "--json"))
        built = dist.create(panda, out)
        kit = Path(built["archive"])
        installation = load(captured(*PYTHON, KIT_TOOL, "--kit", kit,
                                     "--sha256", built["sha256"], "--panda", panda))
        report = {"format": 1, "sourceRevisions": refs, "installation": installation, "corpus": corpus,
                  "toolchain": {"rustc": captured("rustc", "--version"), "node": captured("node", "--version"),
                                "python": sys.version.split()[0]}}
        validate_host(report, kit, refs, corpus_inventory())
        require(sources() == refs, "checkout changed during host verification")
        dump(out / "host.json", report)
    print(f"Verified {built['version']} for {built['host']} with {corpus['hostRuns']} host runs")


def prepare_editors(tooling, website, refs, dest, compiler):
    # vsce reads the epoch in local time when writing the ZIP timestamps.
    epoch = captured("git", "show", "-s", "--format=%ct", refs["tooling"], cwd=tooling)
    env = dict(os.environ, PANDA=str(compiler), SOURCE_DATE_EPOCH=epoch, TZ="UTC")
    for command in (["vsix"], ["jetbrains"], ["zed", "--", "--release"], ["neovim"]):
        subprocess.run(["npm", "run", *command], cwd=tooling, env=env, check=True)
    report = load(captured("node", "scripts/check-bundles.mjs", cwd=tooling))
    require(report["compiler"] == version() and report["sourceExtension"] == ".panda",
            "editor version or extension mismatch")
    require(report["grammarSha256"] == file_hash(website / "vendor/panda.tmLanguage.json"),
            "tooling and website grammars differ")
    require(report["editors"]["zed"]["revision"] == refs["tooling"], "stale Zed grammar")
    vsix = tooling / "editors/vscode/panda.vsix"
    verify_vsix(tooling, vsix)
    dest.mkdir()
    shutil.copyfile(vsix, dest / "panda.vsix")
    for editor in ("neovim", "jetbrains", "zed"):
        source = tooling / "dist" / editor
        signature = inventory(source)
        require(inventory(shutil.copytree(source, dest / editor)) == signature,
                f"{editor} changed while packaging")
    return report


def preserve_editions(website):
    selected = pins()["archives"]
    if not selected:
        return
    upgrades = edition_upgrades(website)
    # Only execute a reviewed, pinned history. A fresh worktree keeps old
    # build scripts and their dependencies out of the live website checkout.
    with tempfile.TemporaryDirectory() as directory:
        old_sites = []
        trees = []
        try:
            for label, source in selected.items():
                folder = Path(directory) / label
                subprocess.run(["git", "worktree", "add", "--detach", folder, source["website"]],
                               cwd=website, check=True)
                trees.append(folder)
                require(revision(folder) == source["website"], "archive checkout mismatch")
                subprocess.run(["npm", "ci", "--ignore-scripts", "--no-audit", "--no-fund"],
                               cwd=folder, check=True)
                subprocess.run(["npm", "test"], cwd=folder, check=True)
                receipt = read(folder / "dist/archive-receipt.json")
                digest = upgrades.get(label, {}).get("sourceSha256", source["sha256"])
                require(receipt["trees"] == {label: digest}, f"unexpected edition {label}")
                old_sites.append(folder / "dist")
            subprocess.run(["node", "scripts/archives.js", *old_sites], cwd=website, check=True)
        finally:
            for folder in trees:
                subprocess.run(["git", "worktree", "remove", "--force", folder], cwd=website, check=True)


def site_facts(site, verification):
    label = version()
    registry, history = read(site / "versions.json"), read(site / "archive-receipt.json")
    require(registry["format"] == 1 and registry["preview"] == label and registry["default"] is None,
            "expected a development preview")
    require(history["manifestSha256"] == file_hash(site / "versions.json"), "stale version registry")
    previous = pins()["archives"]
    targets = {label, *previous}
    require(len(registry["versions"]) == len(targets) and
            {entry["version"] for entry in registry["versions"]} == targets and
            set(history["trees"]) == targets, "missing or unexpected documentation edition")
    for entry in registry["versions"]:
        name = entry["version"]
        current = name == label
        require(entry["path"] == f"/v/{name}/" and entry["status"] == ("preview" if current else "archive"),
                "bad edition path or status")
        if not current:
            require(history["trees"][name] == previous[name]["sha256"], "archive content changed")
    catalog = read(site / "capabilities.json")
    examples = read(site / "std/examples.json")
    require(catalog["compiler"] == examples["compiler"] == verification["compiler"] == label,
            "site does not target the selected compiler")
    names = {item["name"] for item in catalog["symbols"] if item["kind"] == "function"}
    require(len(catalog["symbols"]) == verification["symbols"] and
            set(examples["examples"]) == names and len(names) == verification["examples"] > 0,
            "missing documentation or example")
    for path in (site / "next", site / "v" / label):
        require(read(path / "capabilities.json") == catalog, "stale versioned catalog")
        indexed = read(path / "std/examples.json")
        require(indexed["compiler"] == label and set(indexed["examples"]) == names,
                "stale versioned examples")
        for name in names:
            for field in ("source", "output", "command"):
                require(indexed["examples"][name][field] == examples["examples"][name][field],
                        f"stale {field} in {name}")
    entrypoints = ("capabilities.json", "std/examples.json", "llms.txt", "llms-full.txt", "versions.json")
    return {"base": f"/v/{label}/", "symbols": verification["symbols"], "examples": len(names),
            "entrypointSha256": {item: file_hash(site / item) for item in entrypoints},
            "editions": history["trees"]}


def shipping_data(folder, refs, local):
    """Recompute the public manifest from receipts and the staged payload."""
    evidence, site, editors = folder / "evidence", folder / "site", folder / "editors"
    require({p.name for p in folder.iterdir()} == {"evidence", "site", "editors", "kits"},
            "unexpected candidate contents")
    docs = read(evidence / "docs.json")
    require(docs["strict"] is True and all(docs[name] == {"revision": rev, "dirty": False}
                                          for name, rev in refs.items()),
            "strict verification of exactly these sources is required")
    bundles = read(evidence / "editors.json")
    require(bundles["compiler"] == version() and bundles["sourceExtension"] == ".panda"
            and bundles["editors"]["zed"]["revision"] == refs["tooling"]
            and bundles["editors"]["vscode"]["sha256"] == file_hash(editors / "panda.vsix"),
            "editor bundle receipt mismatch")
    inventory_expected = corpus_inventory()
    baseline = None
    hosts = {}
    platforms = set()
    kits = set()
    dist.plain(folder / "kits", True)
    for path in sorted(evidence.glob("host-*.json")):
        report = read(path)
        kit = report["installation"]
        host = kit["host"]
        require(re.fullmatch(r"(macos|linux|windows)-(arm64|x86_64)", host)
                and path.name == f"host-{host}.json", "unexpected host receipt name")
        filename = f"panda-{version()}-{host}.zip"
        system, portable = validate_host(report, folder / "kits" / filename, refs, inventory_expected)
        require(system not in platforms, "duplicate host platform")
        require(baseline is None or baseline == portable, "portable build results differ on " + host)
        platforms.add(system)
        kits.add(filename)
        baseline = portable
        hosts[host] = {"file": filename, "sha256": kit["kitSha256"], "compilerSha256": kit["compilerSha256"],
                       "toolchain": report["toolchain"]}
    require({f.name for f in (folder / "kits").iterdir()} == kits, "unexpected kit inventory")
    require(len(hosts) == 1 if local else platforms == set(SYSTEMS),
            "expected one local host" if local else "expected macOS, Linux and Windows")
    tested = read(evidence / "build.json")
    require(tested["host"] in hosts and
            hosts[tested["host"]]["compilerSha256"] == docs["compilerBinarySha256"],
            "documentation and installed compiler differ")
    return {
        "format": 1, "channel": "development", "compilerVersion": version(),
        "verificationScope": "local" if local else "cross-platform",
        "sourceRevisions": refs, "kits": hosts,
        "portable": {"hostRuns": baseline["hostRuns"], "wasm": len(baseline["wasmSha256"]),
                     "libraries": len(baseline["packageSha256"])},
        "website": {**site_facts(site, docs["verification"]),
                    **inventory(site, exclude=(site / MANIFEST,))},
        "editors": {"version": bundles["toolingVersion"], "compiler": bundles["compiler"],
                    "platform": tested["host"], "vsixSha256": file_hash(editors / "panda.vsix"),
                    "textMateSha256": bundles["grammarSha256"], **inventory(editors)},
        "evidence": inventory(evidence),
    }


def check(folder, refs, local):
    expected = shipping_data(folder, refs, local)
    require(read(folder / "site" / MANIFEST) == expected, "candidate manifest or payload changed")
    print(f"Verified Panda {version()} ({expected['verificationScope']}) at {refs['compiler']}")


def assemble(args):
    refs = sources()
    website = args.website.resolve()
    tooling = args.tooling.resolve()
    require(revision(website) == refs["website"] and revision(tooling) == refs["tooling"],
            "check out the website and tooling commits from .github/ecosystem.json")
    check_editions(website, pins())
    require(len(args.host) == (1 if args.local else len(SYSTEMS)), "wrong number of host inputs")
    with new_directory(args.output) as out:
        evidence = out / "evidence"
        kits = out / "kits"
        evidence.mkdir()
        kits.mkdir()
        for src in args.host:
            report = read(src / "host.json")
            name = report["installation"]["host"]
            require(re.fullmatch(r"(macos|linux|windows)-(arm64|x86_64)", name), "unexpected host")
            record = evidence / f"host-{name}.json"
            require(not record.exists(), "duplicate host receipt")
            filename = f"panda-{version()}-{name}.zip"
            dist.plain(src / filename)
            shutil.copyfile(src / filename, kits / filename)
            dump(record, report)
        # Strict checks rebuild the compiler and execute the website's real
        # programs. A previous successful report cannot satisfy this command.
        subprocess.run([*PYTHON, ROOT / "tools/check-docs.py", "--strict",
                        "--website", website, "--tooling", tooling], check=True)
        docs = read(ROOT / "target/docs-verification.json")
        dump(evidence / "docs.json", docs)
        compiler = ROOT / "target/docs-compiler/release" / Path(dist.BIN).name
        require(file_hash(compiler) == docs["compilerBinarySha256"], "compiler changed")
        bundles = prepare_editors(tooling, website, refs, out / "editors", compiler)
        dump(evidence / "editors.json", bundles)
        dump(evidence / "build.json", {"host": dist.host(), "node": captured("node", "--version"),
                                      "npm": captured("npm", "--version"), "python": sys.version.split()[0]})
        preserve_editions(website)
        require(inventory(website / "dist") == inventory(shutil.copytree(website / "dist", out / "site")),
                "site changed while staging")
        require(not (out / "site" / MANIFEST).exists(), "website already contains a manifest")
        data = shipping_data(out, refs, args.local)
        dump(out / "site" / MANIFEST, data)
        check(out, refs, args.local)
        require(sources() == refs and revision(website) == refs["website"]
                and revision(tooling) == refs["tooling"], "checkout changed while packaging")
    print("Candidate manifest:", args.output / "site" / MANIFEST)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("pins", help="print required companion commits")
    inputs = commands.add_parser("inputs", help="check companion pins, archives and optional compiler contracts")
    inputs.add_argument("--website", type=Path, default=ROOT.parent / "website")
    inputs.add_argument("--tooling", type=Path)
    inputs.add_argument("--panda", type=Path)
    host = commands.add_parser("host", help="run the release corpus and install this platform's kit")
    host.add_argument("--panda", required=True, type=Path)
    host.add_argument("--reference", required=True, type=Path)
    host.add_argument("--output", type=Path, required=True)
    build = commands.add_parser("assemble", help="verify and stage kits, editors and the exact site")
    build.add_argument("--website", type=Path, default=ROOT.parent / "website")
    build.add_argument("--tooling", type=Path, default=ROOT.parent / "tooling")
    build.add_argument("--host", type=Path, action="append", required=True)
    build.add_argument("--output", type=Path, required=True)
    verify = commands.add_parser("check", help="verify a staged candidate against this checkout")
    verify.add_argument("candidate", type=Path)
    for command in (build, verify):
        command.add_argument("--local", action="store_true", help="single-host rehearsal only")
    args = parser.parse_args()
    if args.command == "inputs":
        check_inputs(args.website, args.tooling, args.panda)
    elif args.command == "host":
        build_host(args)
    elif args.command == "assemble":
        assemble(args)
    elif args.command == "check":
        check(args.candidate, sources(), args.local)
    else:
        print(json.dumps(pins(), sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, TypeError, KeyError, AttributeError, OSError, BadZipFile,
            subprocess.CalledProcessError) as error:
        sys.exit(f"Ecosystem verification failed: {error}")
