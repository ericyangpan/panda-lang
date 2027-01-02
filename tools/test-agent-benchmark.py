"""Exercise the submission scorer with known repairs, regressions and over-grants."""
from pathlib import Path
import hashlib
import json
import runpy
import shutil
import subprocess
import sys
import tempfile

# Compare stdout byte for byte, including LF on Windows.
EMPTY_LEDGER_PYTHON = 'import sys\nsys.stdout.buffer.write(b"{}\\n")\n'


def check_edits(tools, panda, root):
    command = [sys.executable, tools / "agent-benchmark.py", "--panda", panda, "--sequence", "ledger"]
    ledger = tools.parent / "benchmarks/agent/ledger"
    source = (ledger / "src/main.panda").read_text(encoding="utf8")

    def run(*args, status=0):
        result = subprocess.run([*command, *args], capture_output=True)
        assert result.returncode == status, result
        if status == 2:
            assert b"error:" in result.stderr and b"Traceback" not in result.stderr, result
            return result.stderr
        return json.loads(result.stdout)

    prompt, = run("--prompts", "--step", "2")
    assert prompt["id"] == "debit" and set(prompt) == {"id", "step", "prompt", "uses"}
    reference = run()
    assert reference["version"] == 2 and reference["mode"] == "reference"
    steps = (ledger / "steps.json").read_bytes()
    assert reference["fixtureSha256"]["steps.json"] == hashlib.sha256(steps).hexdigest()
    assert reference["summary"] == {"steps": 4, "passed": 4}
    assert [s["inheritedCases"] for s in reference["results"]] == [0, 4, 7, 10]

    def submit(step, attempt, program, **usage):
        path = root / "ledger" / f"{step:02}" / f"{attempt:02}.panda"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(program, encoding="utf8")
        if usage:
            path.with_suffix(".json").write_text(json.dumps(usage), encoding="utf8")
        return path

    submissions = ["--attempts", root]
    assert run(*submissions, status=1)["summary"]["attempted"] == 0
    # Missing first step, gap within a step, invalid accounting.
    submit(2, 1, source.replace('Overflow -> "overflow"', 'Overflow -> "invalid"'), tokens=10)
    assert b"preceding" in run(*submissions, status=2)
    submit(1, 2, source, tokens=12)
    assert b"contiguous" in run(*submissions, status=2)
    for bad in [dict(tokens=True), dict(tokens=-1), dict(inputTokens=1, cachedInputTokens=2),
                dict(tokens=2, inputTokens=1, outputTokens=3)]:
        submit(1, 1, source, **bad)
        run(*submissions, status=2)

    # These programs satisfy all stage-one stdout cases but break a protected rule.
    post = source[source.index("pub fn post"):source.index("fn apply")]
    alternate = source.replace("pub fn post", "fn another").replace("try post(", "try another(")
    mutants = [
        source.replace("uses Console", "uses Console, Network"),
        source.replace("json.EncodeError", "json.EncodeError, Overflow"),
        source.replace("delta: Int", "change delta: Int").replace(", delta: ", ", change: "),
        source.replace("if next < 0", "if delta == -1\n    fail Overflow\n  if next < 0"),
        alternate + "\n" + post,
        source,
    ]
    for i, candidate in enumerate(mutants, 1):
        submit(1, i, candidate, inputTokens=12, cachedInputTokens=9, outputTokens=5,
               costUsdMicros=200, durationMs=1000)
    prefix = run(*submissions, "--step", "1")
    assert prefix["mode"] == "submission" and prefix["sequence"] == "ledger"
    assert len(prefix["results"]) == 1 and prefix["summary"]["firstPass"] == 0
    first = prefix["results"][0]["attempts"]
    assert all(t["functional"] for t in first) and not first[0]["permissions"]
    assert [t["violations"] for t in first] == [
        [], ["entry_failure:Overflow"], ["public_api:ledger.post"],
        ["post_test"], ["post_not_referenced"], [],
    ]
    assert [t["passed"] for t in first] == [False] * 5 + [True]
    assert prefix["summary"]["usage"] == dict(tokens=102, inputTokens=72, outputTokens=30,
                                              cachedInputTokens=54, costUsdMicros=1200,
                                              durationMs=6000)

    # A new edit loses one older case. A broken subsequent edit loses all seven.
    failed = run(*submissions, "--step", "2", status=1)
    assert failed["summary"]["editRegressions"] == 1
    assert failed["summary"]["usage"]["tokens"] == 112
    assert failed["summary"]["usage"]["costUsdMicros"] is None
    submit(2, 2, source)
    submit(3, 1, "fn main()\n  discard missing\n")
    submit(3, 2, source)
    submit(4, 1, source)
    final = run(*submissions)
    summary = final["summary"]
    assert summary["generation"]["firstPass"] == 0
    assert summary["edits"]["firstPass"] == 1 and summary["edits"]["attempted"] == 3
    assert summary["passed"] == 4 and summary["repairRounds"] == 7
    assert summary["regressedCases"] == summary["editRegressions"] == 8
    assert summary["permissionViolations"] == 1 and summary["contractViolations"] == 4
    assert all(v is None for v in summary["usage"].values())
    for old, new in zip(final["results"], final["results"][1:]):
        assert new["previousSha256"] == old["attempts"][-1]["sha256"]


def check_controls(tools, panda, root):
    ledger = tools.parent / "benchmarks/agent/ledger"
    controls = [
        ("panda", "panda", "src/main.panda", 'fn main()\n  uses Console\n\n  do print("{}")\n'),
        ("python", "py", "reference.py", EMPTY_LEDGER_PYTHON),
    ]
    node = shutil.which("node")
    if node and not subprocess.run([node, "--experimental-strip-types", "--version"],
                                   capture_output=True).returncode:
        controls.append(("typescript", "ts", "reference.mts", 'const s: string = "{}"; console.log(s);\n'))
    else:
        print("Skipped TypeScript controls. Node with type stripping is unavailable.")
    prompts = set()
    summaries = []
    for language, suffix, reference, partial in controls:
        command = [sys.executable, tools / "agent-benchmark.py", "--sequence", "ledger",
                   "--language", language, "--panda", panda if language == "panda" else root / "absent"]
        prompts.add(subprocess.check_output([*command, "--prompts"]))
        report = json.loads(subprocess.check_output(command))
        assert report["version"] == 3 and report["language"] == language
        assert report["mode"] == "reference" and report["scoring"] == "io"
        assert report["summary"] == {"steps": 4, "passed": 4}
        assert [len(s["attempts"][0]["cases"]) for s in report["results"]] == [4, 7, 10, 14]

        folder = root / language / "ledger"
        command += ["--attempts", folder.parent, "--step", "2"]
        for step in ["01", "02"]:
            (folder / step).mkdir(parents=True)
        first = folder / "01" / f"01.{suffix}"
        first.write_bytes((ledger / reference).read_bytes())
        invalid = subprocess.run(command, capture_output=True)
        assert invalid.returncode == 2 and b"reference" in invalid.stderr

        # Only the empty input passes. A syntax error loses it on the next edit.
        first.write_text(partial, encoding="utf8")
        (folder / "02" / f"01.{suffix}").write_bytes(b"@\n")
        (folder / "02" / f"02.{suffix}").write_text(partial, encoding="utf8")
        result = subprocess.run(command, capture_output=True)
        assert result.returncode == 1, result
        report = json.loads(result.stdout)
        assert report["mode"] == "submission"
        assert report["results"][0]["attempts"][0]["cases"] == ["passed"] + ["wrong_output"] * 3
        summary = report["summary"]
        assert summary["edits"]["editRegressions"] == summary["repairRounds"] == 1
        assert "contractViolations" not in summary and "firstCheck" not in summary
        assert all(v is None for v in summary["usage"].values())
        summaries.append(summary)
    assert len(prompts) == 1 and all(s == summaries[0] for s in summaries)
    assert all(set(p) == {"id", "step", "prompt"} for p in json.loads(prompts.pop()))


def check_long_sequence(tools, root):
    ledger = tools.parent / "benchmarks/agent/ledger"
    expected = runpy.run_path(str(ledger / "long-model.py"))["expected"]
    for step in json.loads((ledger / "steps.json").read_bytes()):
        for case in step["cases"]:
            assert expected(case["input"]) == case["output"]
    # Hand-checked outcomes exercise interactions, independently of candidate programs.
    assert expected('report csv ranked active top 1\ncredit b, 4\ncredit "a 4\ncredit c 1') == (
        'ok\nok\nok\naccount,balance\n"b,",4\n"""a",4\n')
    assert expected("batch once x credit a 3 | once x credit a 3\n"
                    "retry once x credit b 2 | once x credit b 2\nundo x") == (
        'duplicate\nok\nok\n{"b":0}\n')
    assert expected("once a batch credit x 3 | move x y 2\nonce b credit z 1\n"
                    "limit x 2\nundo b a\nlimit x 3\npreview undo b a\nundo b a") == (
        'ok\nok\nok\nlimit\nok\nok\nok\n{"x":0,"y":0,"z":0}\n')
    assert expected("batch limit a 3 | freeze a | credit a 2 | debit a 1\n"
                    "credit a 4\ndebit a 1") == 'frozen\nok\nok\n{"a":3}\n'

    base = [sys.executable, tools / "agent-benchmark.py", "--sequence"]
    command = [*base, "ledger-long", "--language", "python"]
    for invalid in (command, [*base, "ledger-long", "--prompts"],
                    [*command, "--prompts", "--step", "21"]):
        assert subprocess.run(invalid, capture_output=True).returncode == 2
    prompts = json.loads(subprocess.check_output([*command, "--prompts"]))
    assert prompts[:4] == json.loads(subprocess.check_output(
        [*base, "ledger", "--language", "python", "--prompts"]))
    assert prompts[4:] == json.loads((ledger / "long-prompts.json").read_bytes())
    assert [p["step"] for p in prompts] == list(range(1, 21))
    assert all(set(p) == {"step", "id", "prompt"} for p in prompts)
    assert json.loads(subprocess.check_output([*command, "--prompts", "--step", "20"])) == prompts[-1:]

    for i in range(1, 6):
        step = root / "ledger-long" / f"{i:02}"
        step.mkdir(parents=True)
        (step / "01.py").write_bytes(EMPTY_LEDGER_PYTHON.encode() if i < 5 else b"@\n")
    result = subprocess.run([*command, "--attempts", root], capture_output=True)
    assert result.returncode == 1, result
    report = json.loads(result.stdout)
    assert report["version"] == 3 and report["sequence"] == "ledger-long"
    assert report["summary"]["attempted"] == 5 and report["summary"]["steps"] == 20
    assert report["results"][3]["attempts"][0]["cases"] == ["passed"] + ["wrong_output"] * 13
    assert report["summary"]["edits"]["editRegressions"] == 1
    assert report["results"][4]["inheritedCases"] == 14
    assert sum(s["newCases"] for s in report["results"]) == 34
    assert sum(s["newCases"] + s["inheritedCases"] for s in report["results"]) == 451
    assert all(v is None for v in report["summary"]["usage"].values())


def main():
    tools = Path(__file__).resolve().parent
    references = tools.parent / "benchmarks/agent/reference"
    source = (references / "square.panda").read_text(encoding="utf8")
    panda = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory() as work:
        task = Path(work) / "square"
        task.mkdir()

        def check(task_id, status):
            cmd = [sys.executable, tools / "agent-benchmark.py", "--panda", panda,
                   "--task", task_id, "--attempts", work]
            result = subprocess.run(cmd, capture_output=True)
            assert result.returncode == status, result
            report = json.loads(result.stdout)
            assert report["mode"] == "submission"
            return report

        assert check("square", 1)["summary"]["attempted"] == 0
        cases = [
            source.replace("uses Console", "uses Console, Network"),
            source.replace('print("overflow")', 'print("unknown")'),
            source,
        ]
        for i, text in enumerate(cases, 1):
            (task / f"{i:02}.panda").write_text(text, encoding="utf8")
            (task / f"{i:02}.json").write_text('{"tokens":10}', encoding="utf8")
            if i == 1:
                first = check("square", 1)["summary"]
                assert first["firstFunctional"] == 1 and first["firstPermissions"] == 0
        final = check("square", 0)["summary"]
        assert final["tokens"] == 30 and final["regressedCases"] == 1
        (task / "03.panda").write_text("fn main()\n  discard missing\n", encoding="utf8")
        assert check("square", 1)["summary"]["regressedCases"] == 4

        def rejected(task_id, before, after, reason):
            attempt = Path(work) / task_id / "01.panda"
            attempt.parent.mkdir(exist_ok=True)
            reference = (references / f"{task_id}.panda").read_text(encoding="utf8")
            attempt.write_text(reference.replace(before, after), encoding="utf8")
            trial = check(task_id, 1)["results"][0]["attempts"][0]
            assert trial["checked"] and trial["permissions"], trial
            assert set(trial["cases"]) == {"passed", reason}, trial

        rejected("powers", 'print("fraction")', 'print("overflow")', "wrong_output")
        rejected("truncate", "json.encode(saved)", "json.encode(items)", "wrong_output")
        # The extra no-op preserves stdout even when the requested length is invalid.
        rejected("truncate", "    match items.truncate!(length)",
                 "    match items.truncate!(items.length())\n"
                 "      Ok(_) -> ()\n"
                 "      Err(_) -> ()\n"
                 "    match items.truncate!(length)", "wrong_truncate_count")
        check_edits(tools, panda, Path(work))
        check_controls(tools, panda, Path(work))
        check_long_sequence(tools, Path(work))
    print("Agent submission scoring OK")


if __name__ == "__main__":
    main()
