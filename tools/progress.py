"""Public development dashboard for a full Panda checkout and its CI run."""
import argparse
import datetime
import json
import re
import subprocess
from pathlib import Path

from progress_metrics import catalog, read_metric, sdk_coverage


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def version(ref):
    manifest = git("show", ref + ":Cargo.toml")
    return re.search(r'^version = "([^"]+)"', manifest, re.M)[1]


def profile(ref):
    text = git("show", ref + ":docs/release-1.0.md")
    index = text.split("## Conformance index\n")[1].split("\n## Compatibility")[0]
    rows = []
    for line in index.splitlines():
        if line.startswith("### "):
            group = line[4:].split(" through ")[0]
        if line.startswith("| ["):
            area, link, filters = re.fullmatch(
                r"\| \[(.+?)\]\((.+?)\) \| .* \| (.*) \|", line
            ).groups()
            selectors = re.findall(r"\[`([^`]+)`\]\(\.\./([^)]+\.rs)\)", filters)
            if not selectors or len(selectors) != filters.count("]("):
                raise ValueError("Unrecognized test links for " + area)
            rows.append((group, area, link, selectors))
    if not rows:
        raise ValueError("Empty conformance index")
    return rows


def history():
    # Last first-parent revision of each minor line, including the current HEAD.
    result = []
    ref = "HEAD"
    for change in git("log", "--first-parent", "--format=%H", "--", "Cargo.toml").splitlines():
        minor = version(ref).rsplit(".", 1)[0]
        if tuple(map(int, minor.split("."))) < (0, 18) or len(result) == 8:
            break
        if not result or result[-1]["version"] != minor:
            rows = profile(ref)
            extra = sum(group == "Development coverage" for group, *_ in rows)
            result.append(dict(version=minor, sha=git("rev-parse", ref),
                               core=len(rows)-extra, extra=extra))
        ref = change + "^"
    return result[::-1]


def commits(current):
    for change in git("log", "--first-parent", "--format=%H", "--", "Cargo.toml").splitlines():
        if version(change + "^") != current:
            break
    lines = git("log", "--first-parent", "--format=%H%x09%cs%x09%s", change + "^..HEAD")
    result = []
    for line in lines.splitlines():
        sha, date, subject = line.split("\t", 2)
        match = re.match(r"([a-z]+)(?:\(([^)]+)\))?!?: (.+)", subject)
        kind, scope, title = match.groups() if match else ("other", None, subject)
        result.append(dict(sha=sha, date=date, kind=kind, scope=scope or "", title=title))
    return result


def cargo_tests(log):
    tests = []
    suite = None
    for line in log.splitlines():
        target = re.match(r"\s*Running (?:unittests )?(\S+\.rs) ", line)
        if target:
            suite = target[1]
        if line.strip().startswith("Doc-tests "):
            suite = "doc"
        test = re.fullmatch(r"test (\S+) \.\.\. (ok|FAILED|ignored)(?:, .*)?", line)
        if test and suite:
            tests.append(dict(suite=suite, name=test[1], result=test[2]))
    totals = re.findall(r"^test result: .*? (\d+) passed; (\d+) failed; (\d+) ignored", log, re.M)
    observed = [sum(t["result"] == state for t in tests) for state in ["ok", "FAILED", "ignored"]]
    if (not totals or observed != [sum(map(int, col)) for col in zip(*totals)]
            or len(totals) != len(re.findall(r"^running \d+ tests?", log, re.M))):
        return []
    return tests


def contract(row, tests):
    group, name, doc, filters = row
    state = "passed"
    for selector, path in filters:
        target = "src/lib.rs" if path.startswith("src/") else "tests/" + path.split("/")[1].split(".")[0] + ".rs"
        matched = [t["result"] for t in tests if t["suite"] == target and selector in t["name"]]
        if "FAILED" in matched:
            state = "failed"
            break
        if not matched or "ignored" in matched or selector not in Path(path).read_text():
            state = "unknown"
    return dict(group=group, name=name, doc=doc, filters=[s for s, _ in filters], state=state)


def table(path, pattern):
    for line in Path("docs", path).read_text().splitlines():
        if re.match(pattern, line):
            yield [re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", item.strip())
                   for item in line.strip("|").split("|")]


def snapshot(run, logs):
    current = version("HEAD")
    pins = json.loads(Path(".github/ecosystem.json").read_text())
    checks = {}
    tests = []
    for key, pattern in [
        ("cargo", None),
        ("cookbook", r"^Verified check, lint and output for (\d+) Cookbook tasks with Panda " + re.escape(current) + "$"),
        ("standard", r"^Verified resolved calls, hover contracts and runtime results for (\d+) examples with Panda " + re.escape(current) + "$"),
        ("tooling", r"^.*\bpass (\d+)$"),
    ]:
        status = "pending" if logs is None else "unknown"
        count = None
        if logs and (logs / (key + ".exit")).exists():
            log = (logs / (key + ".log")).read_text(errors="replace")
            success = (logs / (key + ".exit")).read_text().strip() == "0"
            if key == "cargo":
                tests = cargo_tests(log)
                if tests:
                    count = sum(t["result"] == "ok" for t in tests)
                    success = success and not any(t["result"] == "FAILED" for t in tests)
            else:
                match = re.search(pattern, log, re.M)
                if match and success:
                    count = int(match[1])
            status = "failed" if not success else "passed" if count else "unknown"
        checks[key] = dict(state=status, passed=count)
    contracts = [contract(row, tests) for row in profile("HEAD")]
    complete = all(c["state"] == "passed" for c in checks.values())
    complete = complete and all(c["state"] == "passed" for c in contracts)
    symbols = read_metric(logs / "catalog.json", catalog, current) if logs else None
    coverage = read_metric(logs / "sdk.json", sdk_coverage) if logs else None
    complete = complete and symbols and coverage
    return dict(
        catalog=symbols, coverage=coverage or {},
        format=1, sha=git("rev-parse", "HEAD"), version=current, run=run,
        updated=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        status="pending" if logs is None else "passed" if complete else "incomplete",
        checks=checks, tests=tests, contracts=contracts, history=history(), commits=commits(current),
        pins={key: pins[key] for key in ("website", "tooling")},
        roadmap=list(table("roadmap.md", r"^\| (?:[0-9]|Future)")),
        priorities=list(table("ecosystem-roadmap.md", r"^\| (?:P\d|Deferred) \|")),
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=int)
    parser.add_argument("--logs", type=Path)
    args = parser.parse_args()
    print(json.dumps(snapshot(args.run, args.logs), ensure_ascii=False, separators=(",", ":")))
