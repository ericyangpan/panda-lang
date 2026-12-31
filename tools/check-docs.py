"""Build this checkout and verify the matching website and editor tooling."""
import argparse
from hashlib import sha256
from itertools import combinations
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
from distribute import HEX, build, unique_keys


def checkout(path, name, strict):
    if not (path / ".git").exists():
        if strict:
            raise SystemExit(f"{name} must be a Git checkout root")
        return None
    # Git hooks can export a different repository or index to their children.
    env = os.environ.copy()
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE"):
        env.pop(key, None)
    if strict:
        root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], cwd=path, env=env)
        if not path.samefile(os.fsdecode(root).rstrip("\r\n")):
            raise SystemExit(f"{name} must be a Git checkout root")

    head = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        cwd=path,
        env=env,
        stdout=subprocess.PIPE,
        text=True,
    )
    # A new repository can be verified locally before its first commit.
    if head.returncode not in (0, 1):
        head.check_returncode()
    revision = head.stdout.strip() or None
    if strict and not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", revision or ""):
        raise SystemExit(f"{name} must have a committed HEAD")
    status = subprocess.check_output(
        ["git", "status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=none"],
        cwd=path,
        env=env,
    )
    if strict and status:
        raise SystemExit(f"{name} must be clean, including untracked files")
    return {"revision": revision, "dirty": bool(status)}


def snapshot(repos, strict):
    if strict and any(a.samefile(b) for a, b in combinations(repos.values(), 2)):
        raise SystemExit("Strict verification requires three distinct Git checkout roots")
    return {name: checkout(path, name, strict) for name, path in repos.items()}


def package(path, name):
    manifest = path / "package.json"
    data = json.loads(manifest.read_bytes()) if manifest.is_file() else None
    if not isinstance(data, dict) or data.get("name") != name:
        raise SystemExit(f"Expected a trusted checkout of {name} at {path}")
    return path.resolve()


def verification(website, compiler, strict):
    raw = (website / "verification.json").read_bytes()
    if not strict:
        return json.loads(raw)
    record = json.loads(raw, object_pairs_hook=unique_keys)
    if not isinstance(record, dict) or set(record) != {"compiler", "symbols", "examples", "sha256"}:
        raise SystemExit("Invalid website verification record")
    if record["compiler"] != compiler["version"]:
        raise SystemExit("Website verification record does not match the compiler version")
    symbols, examples = record["symbols"], record["examples"]
    if type(symbols) is not int or type(examples) is not int or not 0 < examples <= symbols:
        raise SystemExit("Invalid website verification counts")
    hashes = record["sha256"]
    if (not isinstance(hashes, dict)
            or set(hashes) != {"catalog", "grammar", "programs", "browser", "verifier"}
            or not all(isinstance(value, str) and HEX.fullmatch(value) for value in hashes.values())):
        raise SystemExit("Invalid website verification digests")
    return record


def verify(args, target):
    website = package(args.website, "panda-lang-website")
    tooling = package(args.tooling, "panda-lang-tooling")
    repos = {"compiler": ROOT, "website": website, "tooling": tooling}
    if args.strict:
        before = snapshot(repos, True)

    # Verification can run alongside packaging. Never overwrite its compiler.
    compiler = build(target / "docs-compiler", install=None)
    panda = Path(compiler["compiler"])
    roots = [ROOT / directory for directory in ("examples", "sdk", "benchmarks")]
    command = [panda, "verify-docs", website]
    if args.sync:
        command.append("--sync")
    env = dict(os.environ, PANDA_TOOLING=str(tooling), PANDA_SOURCES=os.pathsep.join(map(str, roots)))
    subprocess.check_call(command, cwd=ROOT, env=env)

    if sha256(panda.read_bytes()).hexdigest() != compiler["sha256"]:
        raise SystemExit("The compiler changed during verification. Run the check again.")
    record = verification(website, compiler, args.strict)
    after = snapshot(repos, args.strict)
    if args.strict:
        for name in repos:
            if before[name] != after[name]:
                raise SystemExit(f"{name} HEAD changed during verification. Run the check again.")
    return {
        "strict": args.strict,
        **after,
        "compilerBinarySha256": compiler["sha256"],
        "verification": record,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--sync", action="store_true", help="refresh generated tooling and website files")
    modes.add_argument("--strict", action="store_true",
                       help="require three clean Git checkouts at unchanged commits")
    parser.add_argument("--website", type=Path, default=ROOT.parent / "panda-lang-website")
    parser.add_argument("--tooling", type=Path, default=ROOT.parent / "panda-lang-tooling")
    target = ROOT / "target"
    receipt = target / "docs-verification.json"
    try:
        args = parser.parse_args()
    except SystemExit as error:
        if error.code:  # Invalid requests invalidate a previous success. --help is read-only.
            receipt.unlink(missing_ok=True)
        raise
    receipt.unlink(missing_ok=True)
    report = verify(args, target)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        pending = Path(tmp) / receipt.name
        pending.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        pending.replace(receipt)
    print(f"Verified Panda documentation and tooling. Local report in {receipt}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
