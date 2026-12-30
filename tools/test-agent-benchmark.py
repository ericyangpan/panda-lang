"""Exercise the submission scorer with known repairs, regressions and over-grants."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile


def main():
    tools = Path(__file__).resolve().parent
    fixture = tools.parent / "benchmarks/agent/reference/square.pnd"
    source = fixture.read_text(encoding="utf8")
    panda = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory() as work:
        task = Path(work) / "square"
        task.mkdir()

        def check(status):
            cmd = [sys.executable, tools / "agent-benchmark.py", "--panda", panda,
                   "--task", "square", "--attempts", work]
            result = subprocess.run(cmd, capture_output=True)
            assert result.returncode == status, result
            report = json.loads(result.stdout)
            assert report["mode"] == "submission"
            return report["summary"]

        assert check(1)["attempted"] == 0
        cases = [
            source.replace("uses Console", "uses Console, Network"),
            source.replace('print("overflow")', 'print("unknown")'),
            source,
        ]
        for i, text in enumerate(cases, 1):
            (task / f"{i:02}.pnd").write_text(text, encoding="utf8")
            (task / f"{i:02}.json").write_text('{"tokens":10}', encoding="utf8")
            if i == 1:
                first = check(1)
                assert first["firstFunctional"] == 1 and first["firstPermissions"] == 0
        final = check(0)
        assert final["tokens"] == 30 and final["regressedCases"] == 1
        (task / "03.pnd").write_text("fn main()\n  discard missing\n", encoding="utf8")
        assert check(1)["regressedCases"] == 4
    print("Agent submission scoring OK")


if __name__ == "__main__":
    main()
