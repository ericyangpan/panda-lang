"""Plan checks from Git paths. Only a known, nonempty prose-only diff gets the fast path."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess

import distribute
from git_checkout import git_environment

ROOT = Path(__file__).resolve().parents[1]
REPORTS = {"docs/release-1.0.md", "docs/roadmap.md", "docs/ecosystem-roadmap.md"}


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, env=git_environment(),
                                   stderr=subprocess.PIPE)


def baseline():
    # A superseded run may never have tested the previous push. Use the last
    # passing dashboard commit, or fall back to all development checks.
    try:
        report = json.loads(git("show", "refs/remotes/origin/progress-data:progress.json"))
        sha = report["sha"]
        if (report["format"] != 1 or report["status"] != "passed"
                or not isinstance(sha, str) or not re.fullmatch("[0-9a-f]{40}", sha)):
            return None
        git("merge-base", "--is-ancestor", sha, "HEAD")
        return sha
    except (subprocess.CalledProcessError, ValueError, KeyError, TypeError):
        return None


def changed(base, head=None):
    if not base:
        return set()
    def commit(revision):
        return git("rev-parse", "--verify", "--end-of-options", revision + "^{commit}").decode().strip()

    revisions = [commit(base)]
    if head:
        revisions.append(commit(head))
    # Treat moves as a deletion and an addition, including code moved into docs.
    names = git("diff", "--name-only", "--no-renames", "-z", *revisions, "--")
    if not head:
        names += git("ls-files", "--others", "--exclude-standard", "-z")
    return {os.fsdecode(p) for p in names.split(b"\0") if p}


def area(path):
    if path in REPORTS:
        return "dashboard"
    if path == "README.md" or path.startswith("docs/") and path.endswith(".md"):
        return "guides"
    if path.startswith(("src/parser", "src/lexer", "src/ast", "src/format", "src/unicode")):
        return "syntax"
    if path.startswith(("sdk/std/", "src/standard", "src/project/capabilities")):
        return "library"
    if path.startswith(("src/project/", "src/cli", "src/diagnostic", "schemas/")):
        return "tools"
    if path.startswith(("src/llvm", "src/wasm", "src/native", "sdk/bridge/", "sdk/macos/")):
        return "targets"
    if path.startswith("src/"):
        return "compiler"
    if path.startswith(("sdk/", "examples/", "benchmarks/")):
        return "programs"
    if path.startswith("tests/"):
        return "tests"
    if path.startswith(("tools/", ".github/", "Cargo.", "build.rs")):
        return "delivery"
    return "other"


def plan(paths):
    areas = {area(p) for p in paths}
    # Ordering is deterministic for local agents and Action summaries.
    full = areas != {"guides"}
    grammar = (not paths or bool(areas & {"syntax", "library", "other"})
               or ".github/ecosystem.json" in paths or any(p.endswith(".panda") for p in paths))
    return dict(files=len(paths), areas=sorted(areas), development=full, grammar=grammar)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--base", help="base revision (default HEAD, including local edits)")
    mode.add_argument("--dashboard", action="store_true", help="compare HEAD to the last passing dashboard")
    mode.add_argument("--full", action="store_true", help="force development and grammar checks")
    parser.add_argument("--head", help="compare two commits, excluding local edits")
    parser.add_argument("--ci", action="store_true", help="check kit resources and emit job outputs")
    args = parser.parse_args()
    if args.head and not args.base:
        parser.error("--head requires --base")
    try:
        if args.dashboard:
            paths = changed(baseline(), "HEAD")
        elif args.full:
            paths = set()
        else:
            paths = changed(args.base or "HEAD", args.head)
    except subprocess.CalledProcessError as error:
        if not args.ci:
            parser.error(error.stderr.decode(errors="replace").strip())
        print("Comparison unavailable. Running development and grammar checks.")
        paths = set()
    result = plan(paths)
    print(json.dumps(result, sort_keys=True))
    if args.ci:
        count = len(distribute.resources())
        print(f"Checked {count} kit resources and guide links")
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
            for key in ("development", "grammar"):
                print(f"{key}={str(result[key]).lower()}", file=out)


if __name__ == "__main__":
    main()
