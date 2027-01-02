"""First-parent activity and executed lines in the new side of source diffs."""
import datetime
import os
from pathlib import Path
import re
import subprocess


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def previous_version(current):
    for change in git("log", "--first-parent", "--format=%H", "--", "Cargo.toml").splitlines():
        parent = git("rev-parse", change + "^")
        version = re.search(r'^version = "([^"]+)"', git("show", parent + ":Cargo.toml"), re.M)[1]
        if version != current:
            return parent, version


def activity(current):
    base, _ = previous_version(current)
    now = datetime.datetime.now(datetime.timezone.utc)
    cutoff = int(now.timestamp()) - 30 * 86400
    log = git("log", "--first-parent", "--format=%H%x09%ct%x09%s")
    result = []
    in_version = True
    for line in log.splitlines():
        sha, stamp, subject = line.split("\t", 2)
        if sha == base:
            in_version = False
        if not in_version and int(stamp) < cutoff:
            continue
        match = re.fullmatch(r"([a-z]+)(?:\(([^)]+)\))?(!)?: (.+)", subject)
        kind, scope, breaking, title = match.groups() if match else ("other", None, None, subject)
        date = datetime.datetime.fromtimestamp(int(stamp), datetime.timezone.utc)
        result.append(dict(sha=sha, date=date.date().isoformat(), time=int(stamp), kind=kind,
                           scope=scope or "", title=title, breaking=bool(breaking), current=in_version))
    return result


def changed_ranges(diff):
    files = {}
    name = None
    for line in diff.splitlines():
        if line.startswith("+++ b/"):
            name = line[6:]
        elif name and line.startswith("@@ "):
            match = re.match(r"@@ -[0-9,]+ \+(\d+)(?:,(\d+))? @@", line)
            start, length = int(match[1]), int(match[2] or 1)
            if length:
                files.setdefault(name, []).append(range(start, start + length))
    return files


def lcov_lines(lines, root):
    files = {}
    hits = None
    for line in lines:
        if line.startswith("SF:"):
            path = Path(line[3:].strip()).resolve()
            hits = None
            if path.is_relative_to(root / "src") and path.suffix == ".rs":
                hits = files.setdefault(path.relative_to(root).as_posix(), {})
        elif hits is not None and line.startswith("DA:"):
            number, count, *_ = line[3:].split(",")
            hits[int(number)] = hits.get(int(number), False) or int(count) > 0
    if not files:
        raise ValueError("No Rust lines in LCOV")
    return files


def panda_lines(files, prefix):
    return {prefix + name: {s["line"]: bool(s["hits"]) for s in f["sites"] if s["kind"] == "line"}
            for name, f in files.items()}


def changed_coverage(files, ranges):
    rows = []
    for name, lines in files.items():
        if name not in ranges:
            continue
        changed = {n for span in ranges[name] for n in span if n in lines}
        if changed:
            missed = sorted(n for n in changed if not lines[n])
            rows.append(dict(path=name, hit=len(changed)-len(missed), total=len(changed),
                             firstMiss=missed[0] if missed else None))
    rows.sort(key=lambda r: (r["hit"] - r["total"], r["path"]))
    return dict(hit=sum(r["hit"] for r in rows), total=sum(r["total"] for r in rows),
                files=len(rows), rows=rows[:15])


def comparisons(files):
    current = re.search(r'^version = "([^"]+)"', git("show", "HEAD:Cargo.toml"), re.M)[1]
    base, version = previous_version(current)
    before = os.environ.get("PROGRESS_BEFORE") or git("rev-parse", "HEAD^")
    targets = {"version": base}
    if re.fullmatch("[a-f0-9]{40}", before) and subprocess.run(
            ["git", "merge-base", "--is-ancestor", before, "HEAD"], stderr=subprocess.DEVNULL).returncode == 0:
        targets["push"] = before
    result = {}
    for key, sha in targets.items():
        diff = git("diff", "--no-ext-diff", "--no-color", "--unified=0", sha, "HEAD", "--", "src", "sdk")
        result[key] = dict(sha=sha, version=version if key == "version" else None,
                           **changed_coverage(files, changed_ranges(diff)))
    return result
