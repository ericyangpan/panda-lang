"""Build this checkout and verify the matching website and editor tooling."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def checkout(path):
    if not (path / ".git").exists():
        return None

    status = subprocess.check_output(["git", "status", "--porcelain"], cwd=path)
    head = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "HEAD"],
        cwd=path,
        stdout=subprocess.PIPE,
        text=True,
    )
    # A new repository can be verified before its first commit.
    if head.returncode not in (0, 1):
        head.check_returncode()
    return {"revision": head.stdout.strip() or None, "dirty": bool(status)}


def package(path, name):
    manifest = path / "package.json"
    if not manifest.is_file() or json.loads(manifest.read_bytes()).get("name") != name:
        raise SystemExit(f"Expected a trusted checkout of {name} at {path}")
    return path.resolve()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sync", action="store_true", help="refresh generated tooling and website files")
    parser.add_argument("--website", type=Path, default=ROOT.parent / "panda-lang-website")
    parser.add_argument("--tooling", type=Path, default=ROOT.parent / "panda-lang-tooling")
    args = parser.parse_args()
    target = ROOT / "target"
    receipt = target / "docs-verification.json"
    receipt.unlink(missing_ok=True)
    website = package(args.website, "panda-lang-website")
    tooling = package(args.tooling, "panda-lang-tooling")
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--bin", "panda", "--target-dir", target],
        cwd=ROOT,
        check=True,
    )
    panda = target / "release" / ("panda.exe" if os.name == "nt" else "panda")
    roots = [ROOT / directory for directory in ("examples", "sdk", "benchmarks")]
    command = [panda, "verify-docs", website]
    if args.sync:
        command.append("--sync")
    env = dict(os.environ, PANDA_TOOLING=str(tooling), PANDA_SOURCES=os.pathsep.join(map(str, roots)))
    subprocess.run(command, cwd=ROOT, env=env, check=True)

    report = {
        "compiler": checkout(ROOT),
        "website": checkout(website),
        "tooling": checkout(tooling),
        "compilerBinarySha256": sha256(panda.read_bytes()).hexdigest(),
        "verification": json.loads((website / "verification.json").read_bytes()),
    }
    receipt.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Verified Panda documentation and tooling. Local report in {receipt}")


if __name__ == "__main__":
    main()
