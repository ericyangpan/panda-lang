"""Compact source measurements for the public development dashboard."""
import json
import sys
from pathlib import Path

from progress_changes import comparisons, lcov_lines, panda_lines


def catalog(data, version):
    if (data["version"] != 1 or not data["ok"] or data["compiler"] != version
            or data["filter"] is not None or not data["symbols"]):
        raise ValueError("Expected the full catalog for this compiler")
    symbols = []
    names = set()
    for entry in data["symbols"]:
        name, kind = entry["name"], entry["kind"]
        if name in names or kind not in ("function", "type", "effect", "cost"):
            raise ValueError("Unexpected catalog entry")
        names.add(name)
        forms = [entry, *entry.get("additionalForms", [])]
        symbols.append(dict(name=name, kind=kind, receiver=entry.get("receiver"),
                            forms=[{k: f[k] for k in ("receiver", "signature", "uses", "fails",
                                   "forbids", "constraints") if f.get(k)} for f in forms],
                            signatures=[f["signature"] for f in forms],
                            uses=sorted({u for f in forms for u in f.get("uses", [])}),
                            fails=sorted({e for f in forms for e in f.get("fails", [])})))
    return symbols


def counts(hit, total):
    if type(hit) is not int or type(total) is not int or not 0 <= hit <= total:
        raise ValueError("Invalid coverage counts")
    return dict(hit=hit, total=total)


def summarize(rows):
    if not rows:
        raise ValueError("No measured sources")
    totals = {key: counts(sum(row[key]["hit"] for row in rows.values()),
                          sum(row[key]["total"] for row in rows.values()))
              for key in next(iter(rows.values()))}
    if not totals["lines"]["total"]:
        raise ValueError("No executable lines")
    return dict(totals=totals, rows=rows)


def rust_coverage(report, root):
    rows = {}
    for item in report["data"][0]["files"]:
        path = Path(item["filename"]).resolve()
        if not path.is_relative_to(root / "src") or path.suffix != ".rs":
            continue
        summary = item["summary"]
        rows[path.relative_to(root).as_posix()] = {
            key: counts(summary[key]["covered"], summary[key]["count"])
            for key in ("lines", "functions")}
    return summarize(rows)


def sdk_coverage(report):
    if report["version"] != 1 or report["runtime"] != "node-wasm":
        raise ValueError("Expected a Panda SDK coverage report")

    def measures(item):
        return {k: counts(item[k]["hit"], item[k]["total"]) for k in ("lines", "branches")}

    std = summarize({name: measures(item) for name, item in report["files"].items()})
    if std["totals"] != report["totals"]:
        raise ValueError("Inconsistent SDK coverage totals")
    std.update(runs=report["runs"], cases=report["casesPerGenerator"], seed=report["seed"])
    packages = summarize({name: measures(item["totals"])
                          for name, item in report["packages"].items()})
    if report.get("mutations"):
        std["mutations"] = [{k: m[k] for k in ("id", "file", "line", "status") if k in m}
                            for m in report["mutations"]]
    if all("sites" in f for f in report["files"].values()):
        std["changes"] = comparisons(panda_lines(report["files"], "sdk/std/"))
        lines = {}
        for name, package in report["packages"].items():
            lines.update(panda_lines(package["files"], "sdk/" + name + "/"))
        packages["changes"] = comparisons(lines)
    return dict(std=std, packages=packages)


def read_metric(path, parse, *args):
    try:
        return parse(json.loads(path.read_text()), *args)
    except (OSError, KeyError, IndexError, TypeError, ValueError) as error:
        print(f"{path.name} unavailable: {error}", file=sys.stderr)
        return None


if __name__ == "__main__":
    report = rust_coverage(json.loads(Path(sys.argv[1]).read_text()), Path.cwd())
    if len(sys.argv) > 2:
        with open(sys.argv[2]) as stream:
            report["changes"] = comparisons(lcov_lines(stream, Path.cwd()))
    print(json.dumps(report, separators=(",", ":")))
