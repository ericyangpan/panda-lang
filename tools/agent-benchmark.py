#!/usr/bin/env python3
"""Evaluate independent Panda attempts without selecting or calling an agent."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1] / "benchmarks/agent"
TASKS = json.loads((ROOT / "tasks.json").read_bytes())


def invoke(panda, app, *args, data=""):
    return subprocess.run(
        [panda, *args], cwd=app, input=data.encode(), capture_output=True, timeout=15
    )


def inspect(panda, app, name, *args):
    result = invoke(panda, app, "inspect", name, "--json", "--locked", *args)
    if result.returncode not in (0, 1):
        raise RuntimeError(result.stderr.decode(errors="replace"))
    return json.loads(result.stdout)


def contract_ok(panda, app, task):
    if task["id"] != "refactor":
        return True
    report = inspect(panda, app, "rename", "--refs")
    if not report.get("checked"):
        return False
    calls = [r for r in report["references"]
             if r["kind"] == "call" and r["from"] == "trial.main"]
    contract = report["symbol"]["contract"]
    return (len(calls) == 2 and contract["returns"] == "String"
            and contract["effects"] == [] and contract["fails"] == ["std.text.TextError"]
            and contract["parameters"] == [
                {"name": label, "access": "value", "type": "String"}
                for label in ["from", "to"]
            ])


def evaluate(panda, app, task, source):
    (app / "src/main.panda").write_bytes(source)
    response = invoke(panda, app, "check", "--locked", "--json")
    if response.returncode not in (0, 1):
        raise RuntimeError(response.stderr.decode(errors="replace"))
    check = json.loads(response.stdout)
    item = dict(sha256=hashlib.sha256(source).hexdigest(), checked=check["ok"],
                diagnostics=[d["code"] for d in check["diagnostics"]],
                cases=[], permissions=None, functional=False, passed=False)
    if not check["ok"]:
        return item
    metadata = inspect(panda, app, "main")
    item["effects"] = metadata["symbol"]["contract"]["effects"]
    item["hostEffects"] = metadata["hostRequirements"]["effects"]
    item["permissions"] = item["effects"] == task["uses"] == item["hostEffects"]
    item["contract"] = contract_ok(panda, app, task)
    for case in task["cases"]:
        try:
            result = invoke(panda, app, "run", ".", "--locked", "--profile", "memory",
                            "--", *case.get("args", []), data=case.get("input", ""))
        except subprocess.TimeoutExpired:
            item["cases"].append("timeout")
            continue
        if result.returncode != 0:
            status = "execution_error"
        elif result.stdout != case["output"].encode():
            status = "wrong_output"
        else:
            profile = json.loads(result.stderr)
            executed = {s["operation"] for s in profile["sites"] if s["executions"]}
            status = "passed"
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


def attempts(task, directory):
    if directory is None:
        if "starter" in task:
            yield task["starter"].encode(), None
        yield (ROOT / "reference" / (task["id"] + ".panda")).read_bytes(), None
        return
    for i, path in enumerate(sorted((directory / task["id"]).glob("*.panda")), 1):
        if path.name != f"{i:02}.panda" or i > 99:
            raise ValueError(f"expected contiguous attempts starting at 01.panda in {path.parent}")
        tokens = None
        sidecar = path.with_suffix(".json")
        if sidecar.exists():
            tokens = json.loads(sidecar.read_bytes())["tokens"]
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
    regressions = sum(
        1 for a, b in zip(trials, trials[1:])
        for i, status in enumerate(a["cases"])
        if status == "passed" and (not b["checked"] or b["cases"][i] != "passed")
    )
    first = trials[0] if trials else {}
    last = trials[-1] if trials else {}
    return dict(id=task["id"], attempts=trials, passed=bool(last.get("passed")),
                firstCheck=bool(first.get("checked")), firstFunctional=bool(first.get("functional")),
                firstPermissions=first.get("permissions"), regressions=regressions,
                firstPassAfter=next((i for i, t in enumerate(trials) if t["passed"]), None))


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, default=Path("target/release/panda"))
    parser.add_argument("--attempts", type=Path, help="Root containing <task>/01.panda, 02.panda, ...")
    parser.add_argument("--task", choices=[t["id"] for t in TASKS])
    parser.add_argument("--prompts", action="store_true")
    args = parser.parse_args()
    tasks = [t for t in TASKS if not args.task or t["id"] == args.task]
    if args.prompts:
        print(json.dumps([{k: v for k, v in t.items() if k not in ("cases", "expectedDiagnostics")}
                          for t in tasks], indent=2))
        return
    panda = args.panda.resolve()
    with tempfile.TemporaryDirectory() as temp:
        app = Path(temp)
        (app / "Panda.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf8")
        (app / "src").mkdir()
        (app / "src/main.panda").write_bytes(b"fn main()\n  discard 0\n")
        invoke(panda, app, "pkg", "lock").check_returncode()
        compiler = invoke(panda, app, "--version").stdout.decode().strip()
        items = [score(panda, app, task, args.attempts) for task in tasks]
    report = dict(version=1, mode="submission" if args.attempts else "reference",
                  compiler=compiler, summary=summarize(items), results=items)
    print(json.dumps(report, indent=2))
    if report["summary"]["passed"] != len(items):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
