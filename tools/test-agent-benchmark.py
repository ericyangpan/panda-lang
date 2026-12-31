"""Exercise the submission scorer with known repairs, regressions and over-grants."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile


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
    print("Agent submission scoring OK")


if __name__ == "__main__":
    main()
