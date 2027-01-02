"""Carry one measured snapshot per compiler version on the progress-data branch."""
import json
import sys
from pathlib import Path


def inventory(symbols):
    modules = set()
    counts = dict(functions=0, methods=0, globals=0, types=0, effects=0, costs=0,
                  stdMethods=0, stdTypes=0)
    for item in symbols:
        name, kind = item["name"], item["kind"]
        std = name.startswith("std.")
        if std:
            modules.add(name.split(".")[1])
        if kind == "function":
            if item.get("receiver"):
                counts["methods"] += 1
                counts["stdMethods"] += int(std)
            else:
                counts["functions" if std else "globals"] += 1
        else:
            counts[kind + "s"] += 1
            if kind == "type" and std:
                counts["stdTypes"] += 1
    return dict(modules=len(modules), **counts)


def point(report):
    if report.get("status") != "passed" or not report.get("catalog"):
        return None
    coverage = report.get("coverage", {})
    if not all(k in coverage for k in ("rust", "std", "packages")):
        return None
    return dict(version=report["version"], sha=report["sha"], run=report["run"],
                api=inventory(report["catalog"]),
                coverage={k: coverage[k]["totals"] for k in ("rust", "std", "packages")})


def timeline(previous, report):
    # Preserve the last good measurement even across several pending/cancelled runs.
    rows = {row["version"]: row for row in previous.get("timeline", [])}
    for source in (previous, report):
        row = point(source)
        if row:
            rows[row["version"]] = row
    return list(rows.values())


if __name__ == "__main__":
    path = Path(sys.argv[1])
    report = json.loads(path.read_text())
    report["timeline"] = timeline(json.load(sys.stdin), report)
    path.write_text(json.dumps(report, ensure_ascii=False, separators=(",", ":")))
