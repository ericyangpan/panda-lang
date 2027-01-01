"""Measure Panda SDK source lines and decisions on Wasm, with optional targeted mutations."""

import argparse
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
from typing import NamedTuple, Optional

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools"
STD = ROOT / "sdk/std"

# Deliberately small, reviewable faults. Each pair targets one source location.
MUTATIONS = [
    ("equal-prefix", "array", "if prefix.length() > items.length()", "if prefix.length() >= items.length()"),
    ("repeat-key", "collections", "if at(repeated.values.view(), index) == false",
     "if at(repeated.values.view(), index) == true"),
    ("array-path", "json", "decode_index(problem, result.length())", "decode_index(problem, 0)"),
    ("first-key", "map", "Some(index) -> index >= 0", "Some(index) -> index > 0"),
    ("equal-bounds", "math", "if min > max", "if min >= max"),
    ("present-option", "option", "Some(value) -> value", "Some(value) -> fallback"),
    ("zero-digit", "text", "if byte < 48 or byte > 57", "if byte <= 48 or byte > 57"),
    ("weekday", "time", "unix_days(millis) + 3", "unix_days(millis) + 4"),
]


class Case(NamedTuple):
    name: str
    source: Path
    stdin: bytes
    stdout: bytes
    error: Optional[str] = None


def binaries(console, work):
    commands = ["cargo", "test", "--locked", "--no-run", "-j", "2", "--lib",
                "--message-format=json-render-diagnostics"]
    if console:
        commands.extend(["--test", "console"])
    output = subprocess.check_output(commands, cwd=ROOT)
    # Other Cargo builds may replace these executables while the corpus runs.
    bins = {}
    for item in map(json.loads, output.splitlines()):
        if item.get("executable") and item["profile"]["test"]:
            bins[item["target"]["name"]] = shutil.copy2(item["executable"], work)
    return bins


def console_cases(binary, work):
    fixtures = work / "fixtures"
    fixtures.mkdir()
    subprocess.run([binary, "_sdk::", "--test-threads=2", "--quiet"], check=True, cwd=ROOT,
                   stdout=sys.stderr, env={**os.environ, "PANDA_SDK_FIXTURES": str(fixtures)})
    cases = []
    for file in fixtures.glob("*/case.json"):
        meta = json.loads(file.read_bytes())
        d = file.parent
        data = (d / "stdin").read_bytes()
        expected = (d / "stdout").read_bytes()
        digest = sha256()
        for path in sorted(p for p in d.rglob("*") if p.is_file()):
            digest.update(path.relative_to(d).as_posix().encode() + b"\0")
            digest.update(sha256(path.read_bytes()).digest())
        tag = digest.hexdigest()[:12]
        cases.append(Case(f"console/{meta['test']}/{tag}", d / meta["source"],
                          data, expected, meta["error"]))
    if not cases:
        raise RuntimeError("no console fixtures recorded")
    return sorted(cases, key=lambda case: case.name)


def corpus(args, bins, work):
    cases = []
    generators = runpy.run_path(str(TOOLS / "fuzz-programs.py"))["PROGRAMS"]
    for name, generate in generators.items():
        path = ROOT / f"benchmarks/fuzz/{name}.panda"
        for start in range(0, args.cases, 128):
            batch = [generate(args.seed, i) for i in range(start, min(start + 128, args.cases))]
            data = "".join(row + ("\n" if i % 2 else "\r\n")
                           for i, (row, _, _) in enumerate(batch, start))
            expected = "".join(out + "\n" for _, out, _ in batch)
            cases.append(Case(f"fuzz/{name}/{start}", path, data.encode(), expected.encode()))
    if not args.skip_console:
        cases.extend(console_cases(bins["console"], work))
    if args.large:
        for name, rows in runpy.run_path(str(TOOLS / "check-collection-limits.py"))["CASES"].items():
            source = ROOT / f"benchmarks/large_collections/{name}.panda"
            cases.append(Case(f"large/{name}", source, b"", "".join(f"{x}\n" for x in rows).encode()))
    return cases


def driver(binary, work, request):
    (work / "request.json").write_text(json.dumps(request), encoding="utf-8")
    result = subprocess.run([binary, "--exact", "sdk_audit::emit"], cwd=ROOT, capture_output=True,
                            env={**os.environ, "PANDA_SDK_WORK": str(work)}, timeout=300)
    if result.returncode:
        raise RuntimeError((result.stdout + result.stderr).decode(errors="replace"))


def emit(binary, cases, work, mutation=None):
    programs = list(dict.fromkeys(c.source for c in cases))
    driver(binary, work, {"programs": list(map(str, programs)), "mutation": mutation})
    error = work / "error.json"
    if error.is_file():
        problem = json.loads(error.read_bytes())
        case = next(c for c in cases if c.source == programs[problem["index"]])
        return {}, {"case": case.name, "message": problem["message"]}
    paths = {source: work / f"{i}.wasm" for i, source in enumerate(programs)}
    if not all(path.is_file() for path in paths.values()):
        raise RuntimeError("test compiler did not produce all requested modules")
    return paths, None


def mismatch(case, result):
    expected_code = int(case.error is not None)
    if (result.returncode != expected_code or
            (case.error is None and result.stderr) or
            (case.error and case.error.encode() not in result.stderr)):
        return {"exit": result.returncode, "expectedExit": expected_code,
                "stderr": result.stderr[:300].decode(errors="replace")}
    if result.stdout != case.stdout:
        i = next((i for i, (a, b) in enumerate(zip(result.stdout, case.stdout)) if a != b),
                 min(len(result.stdout), len(case.stdout)))
        return {"offset": i, "expected": case.stdout[i:i+90].decode(errors="replace"),
                "actual": result.stdout[i:i+90].decode(errors="replace")}
    return None


def run(case, wasm, instrumented):
    hits = wasm.with_suffix(".hits")
    hits.unlink(missing_ok=True)
    result = subprocess.run(["node", TOOLS / "sdk-hits.mjs", wasm], input=case.stdin, capture_output=True,
                            timeout=240, cwd=ROOT, env={**os.environ, "PANDA_SDK_HITS": str(hits)})
    if not hits.is_file():
        detail = result.stderr[:500].decode(errors="replace")
        raise RuntimeError(f"{case.name}: runner failed before producing a result: {detail}")
    issue = mismatch(case, result)
    if issue and instrumented:
        raise RuntimeError(f"baseline {case.name}: {issue}")
    ids = json.loads(hits.read_bytes())
    if not instrumented and ids:
        raise RuntimeError("mutant unexpectedly included SDK probes")
    return ids if instrumented else issue


def measure(binary, cases, work):
    paths, error = emit(binary, cases, work)
    if error:
        raise RuntimeError(f"baseline compilation failed: {error}")
    runs = ((case.name, run(case, paths[case.source], True)) for case in cases)
    return evidence(work, runs)


def evidence(work, runs, require_hit=True):
    names, sites = json.loads((work / "sites.json").read_bytes())
    hits = [set() for _ in sites]
    for name, ids in runs:
        for index in ids:
            if type(index) is not int or not 0 <= index < len(sites):
                raise RuntimeError(f"unexpected probe {index} in {name}")
            hits[index].add(name)
    if require_hit and not any(hits):
        raise RuntimeError("no SDK probes executed")
    files = {name: [] for name in names}
    for site, covered in zip(sites, hits):
        files[site["file"]].append(dict(site, hits=sorted(covered)))
    return files


def summarize(sites):
    result = {}
    for key, is_line in [("lines", True), ("branches", False)]:
        rows = [s for s in sites if (s["kind"] == "line") == is_line]
        rows.sort(key=lambda s: (s["line"], s["byte"], s["kind"]))
        missing = [s["line"] if is_line else f'{s["line"]}:{s["byte"]}:{s["kind"]}'
                   for s in rows if not s["hits"]]
        result[key] = {"hit": len(rows) - len(missing), "total": len(rows), "missed": missing}
    return result


def mutate(binary, cases, work, files, change):
    name, stem, old, new = change
    file = STD / f"{stem}.panda"
    record = {"id": name, "file": file.name, "from": old, "to": new}
    if not file.is_file():
        return dict(record, status="invalid", reason="source file missing")
    source = file.read_text(encoding="utf-8")
    if old == new or source.count(old) != 1:
        return dict(record, status="invalid", reason="expected exactly one unique edit")
    line = source[:source.index(old)].count("\n") + 1
    hit = next((s["hits"] for s in files[file.name] if s["kind"] == "line" and s["line"] == line), [])
    record.update(line=line, reached=bool(hit))
    # Replay hit cases first, then every remaining case before declaring survival.
    ordered = sorted(cases, key=lambda c: (c.name not in hit, c.name))
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        paths, error = emit(binary, ordered, Path(tmp), {"file": str(file), "from": old, "to": new})
        if error:
            return dict(record, status="invalid", reason="compilation failed", **error)
        for i, case in enumerate(ordered, 1):
            issue = run(case, paths[case.source], False)
            if issue:
                return dict(record, status="killed", case=case.name, checked=i, difference=issue)
    return dict(record, status="survived", checked=len(ordered))


def summarize_files(root, measured):
    files = {}
    counts = Counter()
    for name, sites in sorted(measured.items()):
        summary = summarize(sites)
        text = (root / name).read_bytes()
        lines = text.decode().splitlines()
        guards = [n for n in summary["lines"]["missed"] if "invariant_failed(" in lines[n - 1]]
        files[name] = dict(summary, sha256=sha256(text).hexdigest(), missedGuards=guards, sites=sites)
        for category in ("lines", "branches"):
            for key in ("hit", "total"):
                counts[(category, key)] += summary[category][key]
    totals = {category: {k: counts[(category, k)] for k in ("hit", "total")}
              for category in ("lines", "branches")}
    return files, totals


def package_report(binary, root, seed):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp).resolve()
        driver(binary, work, {"programs": [], "package": str(root), "seed": seed})
        data = json.loads((work / "package.json").read_bytes())
        if data["hits"].keys() != {test["name"] for test in data["tests"]}:
            raise RuntimeError(f"{root}: missing package test executions")
        measured = evidence(work, data["hits"].items(), require_hit=False)
        files, totals = summarize_files(root, measured)
        return data["name"], {"runtime": "embedded-wasm", "tests": data["tests"],
                              "totals": totals, "files": files}


def report(args):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp).resolve()
        bins = binaries(not args.skip_console, work)
        cases = corpus(args, bins, work)
        compiler = bins["panda_lang"]
        measured = measure(compiler, cases, work)
        files, totals = summarize_files(STD, measured)
        packages = {}
        for path in args.package:
            name, result = package_report(compiler, path.resolve(), args.seed)
            if name in packages:
                raise ValueError(f"duplicate package name: {name}")
            packages[name] = result
        mutations = []
        if args.mutate:
            for data in files.values():
                data.update(survivors=[], invalidMutations=[])
            for change in MUTATIONS:
                row = mutate(compiler, cases, work, measured, change)
                mutations.append(row)
                if row["status"] == "survived":
                    files[row["file"]]["survivors"].append(row["id"])
                if row["status"] == "invalid" and row["file"] in files:
                    files[row["file"]]["invalidMutations"].append(row["id"])
        return {"version": 1, "runtime": "node-wasm", "seed": args.seed,
                "casesPerGenerator": args.cases, "runs": Counter(c.name.split("/")[0] for c in cases),
                "totals": totals, "files": files, "mutations": mutations, "packages": packages}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cases", type=int, default=512, help="inputs per differential program")
    parser.add_argument("--seed", type=int, default=1729)
    parser.add_argument("--large", action="store_true", help="include the large collection fixtures")
    parser.add_argument("--skip-console", action="store_true", help="omit three-host console fixtures")
    parser.add_argument("--mutate", action="store_true", help="check representative faults in memory")
    parser.add_argument("--package", action="append", default=[], type=Path, metavar="DIR",
                        help="measure a locked package's own embedded Wasm tests (repeatable)")
    parser.add_argument("--out", type=Path, help="write the full report here instead of stdout")
    args = parser.parse_args()
    if args.cases < 1:
        parser.error("--cases must be positive")
    if args.package and not 0 <= args.seed < 2**64:
        parser.error("package seeds must be unsigned 64-bit integers")
    result = report(args)
    out = json.dumps(result, ensure_ascii=False, indent=2)
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(out + "\n", encoding="utf-8")
    else:
        print(out)
    for key, values in result["totals"].items():
        print(f"{key}: {values['hit']}/{values['total']}", file=sys.stderr)
    for name, package in result["packages"].items():
        for key, values in package["totals"].items():
            print(f"{name} {key}: {values['hit']}/{values['total']}", file=sys.stderr)
    for row in result["mutations"]:
        print(f"{row['id']}: {row['status']}", file=sys.stderr)
    if any(row["status"] != "killed" for row in result["mutations"]):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
