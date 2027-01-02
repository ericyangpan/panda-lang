#!/usr/bin/env python3
"""Score independent Panda attempts or successive edits without calling an agent."""

import argparse
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[1] / "benchmarks/agent"
TASKS = json.loads((ROOT / "tasks.json").read_bytes())
LEDGER = ROOT / "ledger"
STEPS = json.loads((LEDGER / "steps.json").read_bytes())
CONTROL = {"panda": (".panda", "src/main.panda"),
           "python": (".py", "reference.py"), "typescript": (".ts", "reference.mts")}


def invoke(panda, app, *args, data=""):
    return subprocess.run(
        [panda, *args], cwd=app, input=data.encode(), capture_output=True, timeout=15
    )


def query(panda, app, *args):
    result = invoke(panda, app, *args, "--json", "--locked")
    if result.returncode not in (0, 1):
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return json.loads(result.stdout)


def contract_ok(panda, app, task):
    if task["id"] != "refactor":
        return True
    report = query(panda, app, "inspect", "rename", "--refs")
    if not report.get("checked"):
        return False
    calls = [r for r in report["references"]
             if r["kind"] == "call" and r["from"] == "trial.main"]
    contract = report["symbol"]["contract"]
    return (len(calls) == 2 and contract["returns"] == "String"
            and contract["effects"] == [] and contract["fails"] == ["std.text.TextError"]
            and contract["parameters"] == [
                {"name": label, "access": "value", "type": "String", "labelRequired": True}
                for label in ["from", "to"]
            ])


def run_case(command, app, case):
    try:
        result = invoke(command[0], app, *command[1:], data=case.get("input", ""))
    except subprocess.TimeoutExpired:
        return "timeout", None
    if result.returncode != 0:
        return "execution_error", None
    if result.stdout != case["output"].encode():
        return "wrong_output", None
    return "passed", result.stderr


def evaluate(panda, app, task, source, ledger=False):
    (app / "src/main.panda").write_bytes(source)
    check = query(panda, app, "check")
    item = dict(sha256=hashlib.sha256(source).hexdigest(), checked=check["ok"],
                diagnostics=[d["code"] for d in check["diagnostics"]],
                cases=[], permissions=None, functional=False, passed=False)
    if not check["ok"]:
        return item
    metadata = query(panda, app, "inspect", "main")
    if not metadata.get("checked") or "hostRequirements" not in metadata:
        item["diagnostics"].extend(d["code"] for d in metadata["diagnostics"])
        return item
    item["effects"] = metadata["symbol"]["contract"]["effects"]
    item["hostEffects"] = metadata["hostRequirements"]["effects"]
    item["permissions"] = item["effects"] == task["uses"] == item["hostEffects"]
    if ledger:
        item["violations"] = ledger_violations(panda, app, metadata)
        item["contract"] = not item["violations"]
    else:
        item["contract"] = contract_ok(panda, app, task)
    for case in task["cases"]:
        command = [panda, "run", ".", "--locked", "--profile", "memory", "--", *case.get("args", [])]
        status, stderr = run_case(command, app, case)
        if status == "passed":
            profile = json.loads(stderr)
            executed = {s["operation"] for s in profile["sites"] if s["executions"]}
            if profile["memory"]["liveBlocks"]:
                status = "unreleased_storage"
            if task["id"] == "transfer" and (
                "new" not in executed or profile["memory"]["copiedBytes"] != 0
            ):
                status = "missing_transfer_evidence"
            if task["id"] == "transaction" and "append!" not in executed:
                status = "missing_mutation"
            if task["id"] == "truncate":
                calls = sum(s["executions"] for s in profile["sites"]
                            if s["operation"] == "truncate!")
                if calls != len(json.loads(case["input"])["lengths"]):
                    status = "wrong_truncate_count"
        item["cases"].append(status)
    item["functional"] = all(c == "passed" for c in item["cases"])
    item["passed"] = item["functional"] and item["permissions"] and item["contract"]
    return item


def snapshots(directory, suffix=".panda"):
    for i, path in enumerate(sorted(directory.glob(f"*{suffix}")), 1):
        if path.name != f"{i:02}{suffix}" or i > 99:
            raise ValueError(f"expected contiguous attempts starting at 01{suffix} in {directory}")
        yield path


def attempts(task, directory):
    if directory is None:
        if "starter" in task:
            yield task["starter"].encode(), None
        yield (ROOT / "reference" / (task["id"] + ".panda")).read_bytes(), None
        return
    for path in snapshots(directory / task["id"]):
        tokens = None
        sidecar = path.with_suffix(".json")
        if sidecar.exists():
            data = json.loads(sidecar.read_bytes())
            tokens = data.get("tokens") if isinstance(data, dict) else None
            if type(tokens) is not int or tokens < 0:
                raise ValueError(f"invalid token count in {sidecar}")
        yield path.read_bytes(), tokens


def score(panda, app, task, directory):
    trials = []
    for source, tokens in attempts(task, directory):
        trial = evaluate(panda, app, task, source)
        trial["tokens"] = tokens
        trials.append(trial)
    if directory is None and trials[0]["diagnostics"] != task.get("expectedDiagnostics", []):
        raise AssertionError((task["id"], trials[0]))
    return task_result(task["id"], trials)


def lost_cases(before, after):
    return sum(status == "passed" and (i >= len(after) or after[i] != "passed")
               for i, status in enumerate(before))


def task_result(task_id, trials, io_only=False):
    regressions = sum(lost_cases(a["cases"], b["cases"]) for a, b in zip(trials, trials[1:]))
    first = trials[0] if trials else {}
    last = trials[-1] if trials else {}
    item = dict(id=task_id, attempts=trials, passed=bool(last.get("passed")))
    if not io_only:
        item.update(firstCheck=bool(first.get("checked")), firstFunctional=bool(first.get("functional")),
                    firstPermissions=first.get("permissions"))
    item.update(regressions=regressions,
                firstPassAfter=next((i for i, t in enumerate(trials) if t["passed"]), None))
    return item


def summarize(items):
    completed = [it for it in items if it["passed"]]
    broken = [it for it in items if it["attempts"] and not it["firstCheck"]]
    checked = [it for it in items if it["firstCheck"]]
    usage = [a["tokens"] for it in items for a in it["attempts"]]
    repaired = [it for it in broken if it["passed"]]
    return dict(tasks=len(items), attempted=sum(bool(it["attempts"]) for it in items),
                passed=len(completed), firstCheck=len(checked),
                firstFunctional=sum(it["firstFunctional"] for it in items),
                firstPermissions=sum(bool(it["firstPermissions"]) for it in checked),
                initiallyRejected=len(broken), repaired=len(repaired),
                meanRepairRounds=(sum(it["firstPassAfter"] for it in repaired) / len(repaired)
                                  if repaired else None),
                regressedCases=sum(it["regressions"] for it in items),
                tokens=sum(usage) if usage and None not in usage else None)


def ledger_violations(panda, app, metadata):
    failures = set(metadata["symbol"]["contract"]["fails"])
    violations = []
    for name in sorted(failures - {"InputError", "std.text.TextError", "std.json.EncodeError"}):
        violations.append(f"entry_failure:{name}")
    diff = query(panda, app, "diff", LEDGER)
    if not diff.get("checked") or not diff["ok"]:
        return violations + ["incomplete_diff"]
    if diff["changes"]:
        return violations + [f"public_api:{change['name']}" for change in diff["changes"]]
    impact = query(panda, app, "inspect", "post", "--impact")
    if not impact.get("checked") or not any(a["from"] == "ledger.main" for a in impact["affected"]):
        violations.append("post_not_referenced")
    # Probe the protected function directly even when the CLI cases pass.
    probe = app / "src/main_test.panda"
    probe.write_bytes((LEDGER / "src/main_test.panda").read_bytes())
    try:
        report = query(panda, app, "test")
        if not any(t["name"] == "ledger.test_ledger_post_contract" and t["passed"]
                   for t in report.get("tests", [])):
            violations.append("post_test")
        elif not report["ok"]:
            violations.append("candidate_tests")
    except subprocess.TimeoutExpired:
        violations.append("test_timeout")
    finally:
        probe.unlink()
    return violations


USAGE = ("tokens", "inputTokens", "cachedInputTokens", "outputTokens", "costUsdMicros", "durationMs")


def usage(path):
    sidecar = path.with_suffix(".json")
    data = json.loads(sidecar.read_bytes()) if sidecar.is_file() else {}
    if not isinstance(data, dict):
        raise ValueError(f"expected an object in {sidecar}")
    record = {k: data.get(k) for k in USAGE}
    for key, n in record.items():
        if n is not None and (type(n) is not int or n < 0):
            raise ValueError(f"invalid {key} in {sidecar}")
    total, inputs = record["tokens"], record["inputTokens"]
    cached, outputs = record["cachedInputTokens"], record["outputTokens"]
    if inputs is not None and outputs is not None:
        if total is not None and total != inputs + outputs:
            raise ValueError(f"tokens must equal inputTokens plus outputTokens in {sidecar}")
        record["tokens"] = inputs + outputs
    elif total is not None and total < (inputs or outputs or 0):
        raise ValueError(f"token count exceeds total tokens in {sidecar}")
    if cached is not None and (inputs is None or cached > inputs):
        raise ValueError(f"cachedInputTokens must be a subset of inputTokens in {sidecar}")
    return record


def edit_summary(items, io_only):
    trials = [a for item in items for a in item["attempts"]]
    costs = {}
    for key in USAGE:
        values = [a["usage"][key] for a in trials]
        costs[key] = sum(values) if values and None not in values else None
    summary = dict(steps=len(items), attempted=sum(bool(item["attempts"]) for item in items),
                   firstPass=sum(item["firstPassAfter"] == 0 for item in items),
                   passed=sum(item["passed"] for item in items),
                   repairRounds=sum(max(len(item["attempts"]) - 1, 0) for item in items),
                   editRegressions=sum(item["editRegressions"] for item in items),
                   regressedCases=sum(item["regressions"] for item in items), usage=costs)
    if not io_only:
        summary.update(firstCheck=sum(item["firstCheck"] for item in items),
                       firstFunctional=sum(item["firstFunctional"] for item in items),
                       firstPermissions=sum(item["firstPermissions"] is True for item in items),
                       permissionViolations=sum(a["permissions"] is False for a in trials),
                       contractViolations=sum(a.get("contract") is False for a in trials))
    return summary


def runner(language, panda):
    if language == "python":
        return [Path(sys.executable), "-I", "-S", "-X", "utf8"]
    if language == "typescript":
        node = shutil.which("node")
        if not node:
            raise ValueError("Node with TypeScript stripping is required")
        return [Path(node), "--no-warnings", "--experimental-strip-types"]
    return [panda]


def ledger_project(app):
    (app / "src").mkdir(exist_ok=True)
    for name in ("Panda.toml", "Panda.lock"):
        (app / name).write_bytes((LEDGER / name).read_bytes())


def evaluate_io(command, language, source, cases):
    statuses = []
    for case in cases:
        # A new process and working directory for each input, on all three runtimes.
        with tempfile.TemporaryDirectory() as work:
            app = Path(work)
            if language == "panda":
                ledger_project(app)
                (app / "src/main.panda").write_bytes(source)
                args = ["run", ".", "--locked"]
            else:
                path = app / ("main" + CONTROL[language][0])
                path.write_bytes(source)
                args = [path.name]
            statuses.append(run_case([*command, *args], app, case)[0])
    return dict(sha256=hashlib.sha256(source).hexdigest(), cases=statuses,
                passed=all(s == "passed" for s in statuses))


def ledger_report(command, app, args, steps):
    directory, language = args.attempts, args.language
    io_only = language is not None
    suffix, filename = CONTROL[language or "panda"]
    reference = (LEDGER / filename).read_bytes()
    if not io_only:
        ledger_project(app)
    items = []
    cases = []
    previous = None
    for number, step in enumerate(steps[:args.step], 1):
        inherited = len(cases)
        cases.extend(step["cases"])
        task = dict(id=step["id"], cases=cases, uses=["Console"])
        if directory is None:
            sources = [(reference, None)]
        else:
            files = snapshots(directory / args.sequence / f"{number:02}", suffix)
            sources = [(path.read_bytes(), usage(path)) for path in files]
            if number > 1 and sources and not previous:
                raise ValueError(f"missing preceding {args.sequence} step {number - 1:02}")
        trials = []
        for source, record in sources:
            if io_only:
                if directory and source.replace(b"\r\n", b"\n") == reference.replace(b"\r\n", b"\n"):
                    raise ValueError("the reference program cannot be scored as a submission")
                trial = evaluate_io(command, language, source, cases)
            else:
                trial = evaluate(command[0], app, task, source, ledger=True)
            if record is not None:
                trial["usage"] = record
            trials.append(trial)
        item = task_result(step["id"], trials, io_only)
        if directory is None and io_only:
            del item["firstPassAfter"]
        lost = lost_cases(previous["cases"], trials[0]["cases"]) if previous and trials else 0
        item["regressions"] += lost
        item.update(step=number, inheritedCases=inherited, newCases=len(step["cases"]),
                    editRegressions=lost, previousSha256=previous["sha256"] if previous else None)
        items.append(item)
        previous = trials[-1] if trials else None
    if directory is None:
        summary = dict(steps=len(items), passed=sum(item["passed"] for item in items))
    else:
        summary = edit_summary(items, io_only)
        summary.update(generation=edit_summary(items[:1], io_only), edits=edit_summary(items[1:], io_only))
    return summary, items


def fingerprint(path):
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, default=Path("target/release/panda"))
    parser.add_argument("--attempts", type=Path, help="Root containing numbered source snapshots")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--task", choices=[t["id"] for t in TASKS])
    modes.add_argument("--sequence", choices=["ledger", "ledger-long"],
                       help="Score an initial program and its edits")
    parser.add_argument("--language", choices=CONTROL,
                        help="Score only shared business I/O and history for the ledger sequence")
    parser.add_argument("--step", type=int,
                        help="Show the selected prompt or evaluate up to and including this step")
    parser.add_argument("--prompts", action="store_true")
    args = parser.parse_args()
    if args.step is not None and not args.sequence:
        parser.error("--step requires --sequence")
    if args.language and not args.sequence:
        parser.error("--language requires --sequence")
    steps = STEPS
    if args.sequence == "ledger-long":
        if not args.language or not (args.prompts or args.attempts):
            parser.error("ledger-long requires --language and either --prompts or --attempts")
        extra = json.loads((LEDGER / "long-prompts.json").read_bytes())
        if not args.prompts:
            inputs = json.loads((LEDGER / "long-inputs.json").read_bytes())
            expected = runpy.run_path(str(LEDGER / "long-model.py"))["expected"]
            for step in extra:
                step["cases"] = [dict(input=s, output=expected(s)) for s in inputs[step["id"]]]
        steps = STEPS + extra
    if args.step is not None and not 1 <= args.step <= len(steps):
        parser.error(f"--step must be between 1 and {len(steps)}")
    tasks = [t for t in TASKS if not args.task or t["id"] == args.task]
    if args.prompts:
        if args.language:
            common = json.loads((LEDGER / "io-prompts.json").read_bytes())
            prompts = [dict(step=i, id=s["id"], prompt=common.get(s["id"], s["prompt"]))
                       for i, s in enumerate(steps, 1) if args.step is None or args.step == i]
        elif args.sequence:
            prompts = [dict(step=i, id=s["id"], prompt=s["prompt"], uses=["Console"])
                       for i, s in enumerate(STEPS, 1) if args.step is None or args.step == i]
        else:
            prompts = [{k: v for k, v in t.items() if k not in ("cases", "expectedDiagnostics")}
                       for t in tasks]
        print(json.dumps(prompts, indent=2))
        return
    panda = args.panda.resolve()
    with tempfile.TemporaryDirectory() as temp:
        app = Path(temp)
        (app / "src").mkdir()
        report = dict(version=3 if args.language else 2 if args.sequence else 1,
                      mode="submission" if args.attempts else "reference")
        try:
            command = runner(args.language, panda)
            version = invoke(command[0], app, *command[1:], "--version")
            if version.returncode != 0:
                parser.error(version.stderr.decode(errors="replace"))
            report["runtime" if args.language else "compiler"] = version.stdout.decode().strip()
            if args.sequence:
                summary, items = ledger_report(command, app, args, steps)
                report["sequence"] = args.sequence
                if args.language:
                    report.update(language=args.language, scoring="io", runtimeSha256=fingerprint(command[0]))
                    fixtures = ["steps.json", "io-prompts.json"]
                    if args.sequence == "ledger-long":
                        fixtures += ["long-prompts.json", "long-inputs.json", "long-model.py"]
                else:
                    report["compilerSha256"] = fingerprint(panda)
                    fixtures = ["steps.json", "Panda.toml", "Panda.lock", "src/main.panda", "src/main_test.panda"]
                report["scorerSha256"] = fingerprint(Path(__file__))
                report["fixtureSha256"] = {f: fingerprint(LEDGER / f) for f in fixtures}
            else:
                manifest = '[package]\nname = "trial"\nversion = "0.1.0"\n'
                (app / "Panda.toml").write_text(manifest, encoding="utf8")
                (app / "src/main.panda").write_bytes(b"fn main()\n  discard 0\n")
                invoke(panda, app, "pkg", "lock").check_returncode()
                items = [score(panda, app, task, args.attempts) for task in tasks]
                summary = summarize(items)
            report.update(summary=summary, results=items)
        except ValueError as error:
            parser.error(str(error))
    print(json.dumps(report, indent=2))
    if report["summary"]["passed"] != len(items):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
