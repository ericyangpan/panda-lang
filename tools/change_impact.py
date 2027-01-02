"""Send Git paths to Panda and expose the resulting plan to developers and GitHub Actions."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

import distribute
from git_checkout import git_environment

ROOT = Path(__file__).resolve().parents[1]
SOURCE = Path(__file__).with_suffix(".panda").resolve()
MAX_INPUT = 16 * 1024 * 1024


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


def plan(paths):
    command = [os.environ.get("PANDA", "panda"), "run", SOURCE]
    # Git paths can contain line breaks and, on Unix, non-UTF-8 bytes. Never
    # drop a path from the comparison. An empty input selects all checks.
    try:
        payload = json.dumps(sorted(paths), ensure_ascii=False, separators=(",", ":")).encode()
    except UnicodeEncodeError:
        payload = None
    if payload is None or len(payload) > MAX_INPUT:
        print("Git paths exceed the supported input. Requesting all checks.", file=sys.stderr)
        payload = b"[]"
        paths = set()
    try:
        raw = subprocess.check_output(command, input=payload, timeout=30)
    except FileNotFoundError as error:
        raise ValueError("Install Panda on PATH or set PANDA to its executable") from error
    report = json.loads(raw)
    if (not isinstance(report, dict) or set(report) != {"files", "areas", "development", "grammar"}
            or type(report["files"]) is not int or report["files"] != len(paths)
            or not isinstance(report["areas"], list)
            or not all(isinstance(name, str) for name in report["areas"])
            or report["areas"] != sorted(set(report["areas"]))
            or type(report["development"]) is not bool or type(report["grammar"]) is not bool
            or (report["grammar"] and not report["development"])
            or (not paths and not report["grammar"])):
        raise ValueError("Invalid Panda change plan")
    return report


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
    if args.ci and not os.environ.get("GITHUB_OUTPUT"):
        parser.error("--ci requires GITHUB_OUTPUT")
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
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f"Change impact failed: {error}")
