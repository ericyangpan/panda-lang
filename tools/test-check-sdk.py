"""Exercise test-only SDK instrumentation and source mutations on small real Wasm modules."""
import importlib.util
from pathlib import Path
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("audit", Path(__file__).with_name("check-sdk.py"))
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


class SdkAudit(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.work = Path(temp.name).resolve()
        cls.compiler = audit.binaries(False, cls.work)["panda_lang"]
        source = cls.work / "main.panda"
        source.write_text('''use std.math
use std.text

fn main()
  fails Overflow
  uses Console

  do print(math.min(1, 2))
  do print(text.ascii_digits?("/"))
  do print(try math.abs(-3))
  do print(try math.abs(Int.min))
''', encoding="utf-8")
        cls.case = audit.Case("example", source, b"", b"1\nfalse\n3\n", "main failed: Overflow")
        cls.files = audit.measure(cls.compiler, [cls.case], cls.work)

    def test_reachability(self):
        def reached(file, function):
            return {s["kind"] for s in self.files[file] if s["function"] == function and s["hits"]}

        self.assertEqual(reached("math.panda", "min"), {"line", "if.then"})
        self.assertEqual(reached("math.panda", "max"), set())
        self.assertTrue({"try.success", "try.propagate"} <= reached("math.panda", "abs"))
        # A short-circuit skips the right operand. A break skips natural loop completion.
        self.assertEqual(reached("text.panda", "ascii_digits?"),
                         {"line", "for.body", "if.then", "or.short"})
        summary = audit.summarize(self.files["math.panda"])
        self.assertGreater(summary["lines"]["hit"], 0)
        for row in summary.values():
            self.assertGreater(len(row["missed"]), 0)
            self.assertEqual(row["total"], row["hit"] + len(row["missed"]))

    def test_mutants(self):
        for old, new, status, reached in [
            ("if left < right", "if left < 0", "killed", True),
            ("if left < right", "if left <= right", "survived", True),
            ("if min > max", "if min >= max", "survived", False),
            ("if left < right", "if left < false", "invalid", True),
            ("if missing", "if true", "invalid", None),
        ]:
            with self.subTest(new=new):
                result = audit.mutate(self.compiler, [self.case], self.work, self.files,
                                      ("example", "math", old, new))
                self.assertEqual(result["status"], status)
                self.assertEqual(result.get("reached"), reached)
                if status == "killed":
                    self.assertEqual(result["case"], "example")
                    self.assertEqual(result["difference"]["offset"], 0)

    def test_package_uses_only_implementation_expressions(self):
        root = self.work / "demo"
        src = root / "src"
        src.mkdir(parents=True)
        (root / "Panda.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n')
        (root / "Panda.lock").write_text(
            'format = 1\nroot = "demo"\n\n[[package]]\nname = "demo"\n'
            'version = "0.1.0"\ndependencies = []\n')
        (src / "demo.panda").write_text(
            "fn choose(_ flag: Bool) -> Int\n  if flag\n    1\n  else\n    2\n\n"
            "fn unused() -> Int\n  3\n\nfn test_true()\n  assert(choose(true) == 1)\n")
        (src / "demo_test.panda").write_text(
            "fn test_choices(flag: Bool)\n  assert(choose(flag) > 0)\n")
        (src / "other.panda").write_text("fn test_other()\n  assert(true)\n")
        name, data = audit.package_report(self.compiler, root, 1729)
        self.assertEqual(name, "demo")
        self.assertEqual(data["runtime"], "embedded-wasm")
        self.assertEqual(set(data["files"]), {"src/demo.panda", "src/other.panda"})
        self.assertEqual(data["files"]["src/other.panda"]["sites"], [])
        self.assertEqual(data["totals"]["lines"], {"hit": 3, "total": 4})
        self.assertEqual(data["totals"]["branches"], {"hit": 2, "total": 2})
        self.assertEqual(len(data["tests"]), 3)
        missed = data["files"]["src/demo.panda"]["lines"]["missed"]
        self.assertEqual(missed, [8])

    def test_infrastructure_and_baseline_errors_stop_the_audit(self):
        with self.assertRaisesRegex(RuntimeError, "baseline"):
            audit.run(self.case._replace(stdout=b"wrong"), self.work / "0.wasm", True)
        invalid = self.work / "invalid.wasm"
        invalid.write_bytes(b"")
        with self.assertRaisesRegex(RuntimeError, "runner failed"):
            audit.run(self.case, invalid, False)


if __name__ == "__main__":
    unittest.main()
