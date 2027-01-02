"""Regression tests for public development status and source attribution."""
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from progress import cargo_tests, contract, snapshot


LOG = """    Running tests/entry.rs (target/debug/deps/entry-abc123)
running 2 tests
test entry_contract ... ok
test another ... FAILED
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
"""


class ProgressTest(unittest.TestCase):
    def test_failed_and_truncated_results(self):
        self.assertFalse(cargo_tests(LOG.split("test result")[0]))
        self.assertFalse(cargo_tests(LOG.replace("1 failed", "0 failed")))
        tests = cargo_tests(LOG)
        self.assertEqual([t["result"] for t in tests], ["ok", "FAILED"])
        row = ("Programs", "Entry", "entry.md", [("entry_contract", "tests/entry.rs")])
        self.assertEqual(contract(row, tests)["state"], "passed")
        self.assertEqual(contract(row, [])["state"], "unknown")
        self.assertEqual(contract(row, tests + [dict(tests[0], result="FAILED")])["state"], "failed")
        self.assertEqual(contract(row, [dict(tests[0], suite="tests/cli.rs")])["state"], "unknown")

    def test_no_credit_for_unavailable_checks(self):
        with TemporaryDirectory() as folder:
            logs = Path(folder)
            (logs / "cargo.log").write_text(LOG)
            (logs / "cargo.exit").write_text("1")
            (logs / "tooling.log").write_text("# pass 24\n")
            (logs / "tooling.exit").write_text("1")
            result = snapshot(123, logs)
            self.assertEqual(result["status"], "incomplete")
            self.assertEqual(result["checks"]["cargo"], {"state": "failed", "passed": 1})
            self.assertIsNone(result["checks"]["tooling"]["passed"])
            self.assertEqual(result["checks"]["standard"]["state"], "unknown")
            current = result["history"][-1]
            self.assertEqual(current["extra"] + current["core"], len(result["contracts"]))


if __name__ == "__main__":
    unittest.main()
