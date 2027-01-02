"""Regression tests for public development status and source attribution."""
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from progress import cargo_tests, contract, snapshot
from progress_changes import changed_coverage, changed_ranges, lcov_lines
from progress_history import archive, recent, timeline
from progress_metrics import catalog, rust_coverage, sdk_coverage


LOG = """    Running tests/entry.rs (target/debug/deps/entry-abc123)
running 2 tests
test entry_contract ... ok
test another ... FAILED
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
"""


class ProgressTest(unittest.TestCase):
    def test_catalog_counts_names_once_and_keeps_alternate_signatures(self):
        entry = dict(name="Array.view", kind="function", receiver="Array[T]", signature="view()",
                     additionalForms=[dict(signature="view(start..end)", fails=["Bounds"])])
        data = dict(version=1, ok=True, compiler="1", filter=None, symbols=[entry])
        symbols = catalog(data, "1")
        self.assertEqual(len(symbols), 1)
        self.assertEqual(symbols[0]["signatures"], ["view()", "view(start..end)"])
        self.assertEqual(symbols[0]["fails"], ["Bounds"])
        with self.assertRaises(ValueError):
            catalog(data, "2")
        with self.assertRaises(ValueError):
            catalog(dict(data, filter="Array"), "1")

    def test_rust_coverage_keeps_only_relative_source_paths(self):
        root = Path.cwd()
        counts = dict(covered=3, count=4)
        files = [dict(filename=str(root / name), summary=dict(lines=counts, functions=counts))
                 for name in ("src/main.rs", "tests/console.rs", "target/src/out.rs")]
        result = rust_coverage(dict(data=[dict(files=files)]), root)
        self.assertEqual(list(result["rows"]), ["src/main.rs"])
        self.assertEqual(result["totals"]["functions"], dict(hit=3, total=4))

    def test_sdk_coverage_aggregates_hits_and_omits_fixture_details(self):
        def stats(n):
            return dict(lines=dict(hit=1, total=n), branches=dict(hit=0, total=0))
        report = dict(version=1, runtime="node-wasm", runs={}, seed=1, casesPerGenerator=8,
                      files={"one": dict(stats(1), sites=["private"]), "two": stats(9)},
                      totals=dict(stats(10), lines=dict(hit=2, total=10)),
                      packages={"hex": dict(totals=stats(4))})
        result = sdk_coverage(report)
        self.assertEqual(result["std"]["totals"]["lines"], dict(hit=2, total=10))
        self.assertNotIn("sites", result["std"]["rows"]["one"])
        self.assertEqual(result["packages"]["totals"], stats(4))
        with self.assertRaises(ValueError):
            sdk_coverage(dict(report, totals=stats(1)))

    def test_timeline_retains_only_measured_versions(self):
        symbols = [dict(name=name, kind=kind, receiver=receiver) for name, kind, receiver in [
            ("std.json.decode", "function", None), ("std.json.Error", "type", None),
            ("std.json.Error.path", "function", "Error"), ("print", "function", None),
            ("Array.view", "function", "Array"), ("Array", "type", None)]]
        coverage = {k: dict(totals={"lines": {"hit": 1, "total": 2}}, rows={"large": {}})
                    for k in ("rust", "std", "packages")}
        old = dict(version="0.25.2", status="passed", sha="a", run=1, coverage=coverage, catalog=symbols)
        pending = dict(status="pending", version="0.25.3")
        pending["timeline"] = timeline(old, pending)
        self.assertEqual(timeline(pending, dict(old, status="incomplete")), pending["timeline"])
        self.assertEqual(timeline(pending, dict(old, coverage={})), pending["timeline"])
        current = dict(old, version="0.25.3", sha="b", run=2)
        current["timeline"] = timeline(pending, current)
        rows = timeline(current, dict(current, sha="c", run=3))
        self.assertEqual([r["sha"] for r in rows], ["a", "c"])
        self.assertEqual(rows[1]["run"], 3)
        self.assertEqual(rows[1]["api"], dict(modules=1, functions=1, methods=2, globals=1,
                         types=2, stdMethods=1, stdTypes=1, costs=0, effects=0))
        self.assertEqual(rows[1]["coverage"]["rust"], coverage["rust"]["totals"])

    def test_patch_counts_only_changed_instrumented_lines(self):
        root = Path.cwd()
        lines = lcov_lines([f"SF:{root}/src/run.rs", "DA:2,4", "DA:5,0", "DA:5,1", "DA:6,0",
                            f"SF:{root}/tests/cli.rs", "DA:1,1"], root)
        ranges = changed_ranges("+++ b/src/run.rs\n@@ -1 +1,2 @@\n@@ -4 +6 @@\n@@ -9 +8,0 @@")
        result = changed_coverage(lines, ranges)
        self.assertEqual((result["hit"], result["total"]), (1, 2))
        self.assertEqual(result["rows"][0]["firstMiss"], 6)
        self.assertEqual(changed_coverage(lines, {})["total"], 0)

    def test_archive_preserves_history_and_only_replaces_verified_versions(self):
        item = dict(name="print", kind="function", forms=[dict(signature="print(x)")])
        old = dict(status="passed", version="0.25.1", sha="a", catalog=[item],
                   run=1, updated="2027-01-01", tests=[], checks={})
        new = dict(old, version="0.25.2", sha="b", run=2)
        new["apiArchive"] = archive(old, new)
        self.assertEqual(len(new["apiArchive"]["symbols"]), 1)
        fail = dict(new, sha="c", status="incomplete", run=3, tests=[
            dict(suite="tests/a.rs", name="regression", result="FAILED")])
        self.assertEqual(archive(new, fail), new["apiArchive"])
        self.assertEqual(recent(new, fail)[1]["failed"], 1)
        self.assertEqual(len(recent(new, dict(status="pending"))), 1)
        changed = dict(new, catalog=[dict(item, forms=[dict(signature="print(y)")])])
        result = archive(new, changed)
        self.assertEqual([r["ids"] for r in result["versions"]], [[0], [1]])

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
            self.assertIsNone(result["catalog"])
            self.assertEqual(result["coverage"], {})
            self.assertEqual(result["checks"]["cargo"], {"state": "failed", "passed": 1})
            self.assertIsNone(result["checks"]["tooling"]["passed"])
            self.assertEqual(result["checks"]["standard"]["state"], "unknown")
            current = result["history"][-1]
            self.assertEqual(current["extra"] + current["core"], len(result["contracts"]))


if __name__ == "__main__":
    unittest.main()
