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



def archive(previous, report):
    """Share identical declarations between versions and discard replaced snapshots."""
    stored = previous.get("apiArchive", {"versions": [], "symbols": []})
    catalogs = {row["version"]: (row["sha"], [stored["symbols"][i] for i in row["ids"]])
                for row in stored["versions"]}
    for source in (previous, report):
        if source.get("status") == "passed" and source.get("catalog") and all(
                "forms" in entry for entry in source["catalog"]):
            catalogs[source["version"]] = (source["sha"], [
                {k: s[k] for k in ("name", "kind", "forms")} for s in source["catalog"]])
    symbols, versions, index = [], [], {}
    for version, (sha, entries) in catalogs.items():
        ids = []
        for entry in entries:
            key = json.dumps(entry, sort_keys=True)
            if key not in index:
                index[key] = len(symbols)
                symbols.append(entry)
            ids.append(index[key])
        versions.append(dict(version=version, sha=sha, ids=ids))
    return dict(versions=versions, symbols=symbols)


def recent(previous, report):
    """Completed checks, including failed runs. A pending publication is not an attempt."""
    runs = {r["run"]: r for r in previous.get("recent", [])}
    for source in (previous, report):
        if source.get("status") not in ("passed", "incomplete"):
            continue
        failures = [t["suite"] + " / " + t["name"] for t in source["tests"] if t["result"] == "FAILED"]
        row = {k: source[k] for k in ("run", "sha", "version", "updated", "status")}
        row.update(failed=len(failures), examples=failures[:10],
                   checks=source["checks"],
                   coverage={k: v["totals"] for k, v in source.get("coverage", {}).items()})
        runs[row["run"]] = row
    return list(runs.values())[-30:]


if __name__ == "__main__":
    path = Path(sys.argv[1])
    report = json.loads(path.read_text())
    previous = json.load(sys.stdin)
    report["timeline"] = timeline(previous, report)
    report["apiArchive"] = archive(previous, report)
    report["recent"] = recent(previous, report)
    path.write_text(json.dumps(report, ensure_ascii=False, separators=(",", ":")))
