"""Regression tests for selective development checks and archive identity."""
import copy
import json
import os
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

import change_impact as impact
import ecosystem


class ImpactTests(unittest.TestCase):
    def test_only_known_guides_skip_development_checks(self):
        plan = impact.plan({"README.md", "docs/language/core.md"})
        self.assertFalse(plan["development"])
        self.assertFalse(plan["grammar"])
        self.assertTrue(impact.plan(set())["development"])
        for path in ["docs/roadmap.md", "docs/release-1.0.md", "docs/ecosystem-roadmap.md",
                     "docs/data.json", "tools/update.py", "src/lib.rs",
                     "tests/check.rs", "sdk/README.md", "README.md/new", "unrecognized"]:
            self.assertTrue(impact.plan({"docs/guide.md", path})["development"], path)

    def test_parser_inputs_include_all_source_programs_and_any_pin_update(self):
        for path in ("src/parser.rs", "src/lexer.rs", "src/ast.rs", "sdk/std/math.panda",
                     "src/standard.rs", "src/project/capabilities.rs", "examples/src/main.panda",
                     "benchmarks/fuzz/new.panda", ".github/ecosystem.json", "unknown"):
            self.assertTrue(impact.plan({path})["grammar"], path)
        self.assertFalse(impact.plan({"src/native/json_decode.rs", "tests/cli.rs"})["grammar"])

    def test_all_areas_and_arbitrary_git_names_use_one_json_request(self):
        paths = {"docs/编程 字符\n串.md", "docs/README.md", "docs/roadmap.md", "src/parser.rs",
                 "src/lib.rs", "src/project/build.rs", "src/wasm.rs", "sdk/std/text.panda",
                 "examples/main.panda", "tests/cli.rs", ".github/workflows/ci.yml", 'x"y'}
        self.assertEqual(impact.plan(paths), dict(
            files=len(paths), development=True, grammar=True,
            areas=["compiler", "dashboard", "delivery", "guides", "library", "other",
                   "programs", "syntax", "targets", "tests", "tools"]))
        self.assertFalse(impact.plan({"docs/编程 字符\n串.md"})["development"])

    def test_unrepresentable_diffs_require_both_checks(self):
        full = dict(files=0, areas=[], development=True, grammar=True)
        self.assertEqual(impact.plan(set()), full)
        with redirect_stderr(StringIO()):
            self.assertEqual(impact.plan({"docs/guide.md", "docs/\udcff.md"}), full)
            with patch.object(impact, "MAX_INPUT", 8):
                self.assertEqual(impact.plan({"docs/guide.md"}), full)

    def test_invalid_planner_responses_cannot_suppress_checks(self):
        valid = dict(files=0, areas=[], development=True, grammar=True)
        for overrides in [dict(files=False), dict(files=1), dict(areas="guides"),
                          dict(grammar="true"), dict(development=False), dict(grammar=False)]:
            with patch.object(impact.subprocess, "check_output", return_value=json.dumps(valid | overrides)):
                with self.assertRaisesRegex(ValueError, "Invalid Panda change plan"):
                    impact.plan(set())

    def test_ci_writes_only_boolean_job_outputs(self):
        with tempfile.TemporaryDirectory() as tmp, redirect_stdout(StringIO()):
            output = Path(tmp) / "outputs"
            with patch.dict(os.environ, GITHUB_OUTPUT=str(output)), \
                    patch("sys.argv", ["change_impact.py", "--ci"]), \
                    patch.object(impact.distribute, "resources", return_value={}), \
                    patch.object(impact, "changed", return_value={"docs/new\ngrammar=true.md"}):
                impact.main()
            self.assertEqual(output.read_text(), "development=false\ngrammar=false\n")

    def test_missing_comparison_runs_all_but_missing_compiler_stops_ci(self):
        with tempfile.TemporaryDirectory() as tmp, redirect_stdout(StringIO()):
            output = Path(tmp) / "outputs"
            with patch.dict(os.environ, GITHUB_OUTPUT=str(output)), \
                    patch("sys.argv", ["change_impact.py", "--ci"]), \
                    patch.object(impact.distribute, "resources", return_value={}), \
                    patch.object(impact, "changed", side_effect=subprocess.CalledProcessError(1, "git")):
                impact.main()
                self.assertEqual(output.read_text(), "development=true\ngrammar=true\n")
                output.unlink()
                with patch.dict(os.environ, PANDA=str(Path(tmp) / "missing")):
                    with self.assertRaisesRegex(ValueError, "Install Panda"):
                        impact.main()
                self.assertFalse(output.exists())

    def test_git_scope_handles_renames_untracked_files_and_interrupted_pushes(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(impact, "ROOT", Path(tmp)):
            root = Path(tmp)

            def commit(title):
                impact.git("add", "-A")
                impact.git("-c", "user.name=Panda", "-c", "user.email=test@example.invalid",
                           "commit", "-qm", title)
                return impact.git("rev-parse", "HEAD").decode().strip()

            impact.git("init", "-q")
            (root / "src").mkdir()
            (root / "docs").mkdir()
            (root / "src/lib.rs").write_text("example")
            base = commit("test: establish a successful checkpoint")
            (root / "src/lib.rs").rename(root / "docs/new name.md")
            changed = commit("test: move a source file into documentation")
            (root / "README.md").write_text("guide")
            commit("docs: clarify wording")
            self.assertEqual(impact.changed(changed, "HEAD"), {"README.md"})
            self.assertFalse(impact.plan(impact.changed(changed))["development"])
            self.assertIn("src/lib.rs", impact.changed(base, "HEAD"))
            self.assertTrue(impact.plan(impact.changed(base, "HEAD"))["development"])
            (root / "new.panda").write_text("fn main() => ()")
            self.assertIn("new.panda", impact.changed(changed))
            self.assertNotIn("new.panda", impact.changed(base, "HEAD"))
            self.assertIsNone(impact.baseline())

            def snapshot(sha, status):
                (root / "progress.json").write_text(json.dumps(dict(format=1, sha=sha, status=status)))
                # Keep the report ref independent of the main commit graph.
                impact.git("add", "progress.json")
                tree = impact.git("write-tree").decode().strip()
                revision = impact.git("-c", "user.name=Panda", "-c", "user.email=test@example.invalid",
                                      "commit-tree", tree, "-m", "test: record dashboard").decode().strip()
                impact.git("update-ref", "refs/remotes/origin/progress-data", revision)

            snapshot(base, "passed")
            self.assertEqual(impact.baseline(), base)
            self.assertTrue(impact.plan(impact.changed(impact.baseline(), "HEAD"))["development"])
            for sha, state in [(changed, "pending"), (changed, "incomplete"),
                               ("HEAD", "passed"), ("a" * 40, "passed")]:
                snapshot(sha, state)
                self.assertIsNone(impact.baseline())


class EditionTests(unittest.TestCase):
    def test_published_digest_must_match_the_pinned_source_and_upgrade(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(ecosystem, "version", return_value="2.0.0"):
            site = Path(tmp)
            release = site / "release"
            release.mkdir()
            source, published = "1" * 64, "2" * 64
            baseline = dict(compilerVersion="2.0.0", website=dict(editions={"1.0.0": source, "2.0.0": "tip"}))
            (release / "ecosystem.json").write_text(json.dumps(baseline))
            upgrades = release / "edition-upgrades.json"
            upgrades.write_text(json.dumps({"1.0.0": dict(sourceSha256=source, publishedSha256=published)}))
            pin = dict(website="a" * 40, sha256=published)
            selected = dict(archives={"1.0.0": pin})
            (release / "archives.json").write_text(json.dumps(selected["archives"]))
            ecosystem.check_editions(site, selected)
            pin["sha256"] = source
            with self.assertRaisesRegex(ValueError, "archive pins"):
                ecosystem.check_editions(site, selected)
            pin["sha256"] = published
            upgrades.write_text(json.dumps({"1.0.0": dict(sourceSha256="3" * 64, publishedSha256=published)}))
            with self.assertRaisesRegex(ValueError, "edition upgrade"):
                ecosystem.check_editions(site, selected)
            baseline["website"]["editions"]["1.0.0"] = published
            (release / "ecosystem.json").write_text(json.dumps(baseline))
            ecosystem.check_editions(site, selected)

    def test_source_pins_must_keep_the_final_archived_edition(self):
        with tempfile.TemporaryDirectory() as tmp:
            site = Path(tmp)
            release = site / "release"
            release.mkdir()
            baseline = dict(compilerVersion="2.0.0", website=dict(editions={"1.0.0": "old", "2.0.0": "early"}))
            (release / "ecosystem.json").write_text(json.dumps(baseline))
            (release / "preview.json").write_text(json.dumps(dict(compilerVersion="3.0.0")))
            archives = {"1.0.0": dict(website="a" * 40, sha256="old")}

            def check(selected):
                (release / "archives.json").write_text(json.dumps(archives))
                ecosystem.check_editions(site, dict(archives=selected))

            with patch.object(ecosystem, "version", return_value="2.0.0"):
                check(archives)
            with patch.object(ecosystem, "version", return_value="3.0.0"):
                with self.assertRaisesRegex(ValueError, "last published"):
                    check(archives)
                archives["2.0.0"] = dict(website="b" * 40, sha256="final")
                archives["2.1.0"] = dict(website="c" * 40, sha256="preview")
                check(archives)
                for version, key in (("1.0.0", "website"), ("2.0.0", "sha256"), ("2.1.0", "website")):
                    wrong = copy.deepcopy(archives)
                    wrong[version][key] = "early"
                    with self.assertRaisesRegex(ValueError, "archive pins"):
                        check(wrong)
                archives["3.1.0"] = archives.pop("2.1.0")
                with self.assertRaisesRegex(ValueError, "unexpected archive"):
                    check(archives)
                del archives["3.1.0"]
                archives["1.0.0"]["sha256"] = "changed"
                with self.assertRaisesRegex(ValueError, "changed release archive"):
                    check(archives)


if __name__ == "__main__":
    unittest.main()
