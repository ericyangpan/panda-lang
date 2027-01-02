"""Reject inconsistent source pins, incomplete reports and post-build changes."""
import argparse
import copy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import ecosystem as eco


class CandidateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.refs = eco.sources()
        cls.expected = eco.corpus_inventory()
        cls.host = next((cls.candidate / "evidence").glob("host-*.json"))
        cls.report = eco.read(cls.host)
        cls.kit = cls.candidate / "kits" / f"panda-{eco.version()}-{cls.report['installation']['host']}.zip"

    def test_uncommitted_pins_even_when_hidden_from_status(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pins = root / ".github/ecosystem.json"
            pins.parent.mkdir()
            shutil.copyfile(eco.PINS, pins)

            def git(*args):
                return subprocess.check_output(
                    ["git", "-c", "user.name=Panda Test", "-c", "user.email=test@example.invalid",
                     *args], cwd=root, env=eco.git_checkout.git_environment())

            git("init", "-q")
            git("add", ".github/ecosystem.json")
            git("commit", "-qm", "test: pin companions")
            git("update-index", "--assume-unchanged", ".github/ecosystem.json")
            eco.dump(pins, {**eco.pins(), "website": "0" * 40})
            self.assertEqual(git("status", "--porcelain"), b"")
            with patch.object(eco, "PINS", pins), patch.object(eco, "ROOT", root):
                with self.assertRaisesRegex(ValueError, "pins differ"):
                    eco.pins()
                with self.assertRaisesRegex(ValueError, "assume-unchanged"):
                    eco.revision(root)

    def test_scope_and_sources(self):
        eco.check(self.candidate, self.refs, self.local)
        with self.assertRaisesRegex(ValueError, "expected (one local host|macOS)"):
            eco.check(self.candidate, self.refs, not self.local)
        for key in self.refs:
            with self.subTest(changed=key), self.assertRaisesRegex(ValueError, "strict verification"):
                eco.check(self.candidate, {**self.refs, key: "0" * 40}, self.local)

    def test_missing_corpus_cannot_agree_by_omission(self):
        for field, new in (("wasmSha256", {}), ("packageSha256", {}), ("hostRuns", 0),
                           ("referenceSha256", ""), ("compiler", "0.0.0"), ("platform", "other"),
                           ("zlib", "failed"), ("pathChecks", {})):
            data = copy.deepcopy(self.report)
            data["corpus"][field] = new
            with self.subTest(field=field), self.assertRaises(ValueError):
                eco.validate_host(data, self.kit, self.refs, self.expected)
        for key in ("wasmSha256", "packageSha256"):
            data = copy.deepcopy(self.report)
            values = data["corpus"][key]
            first = next(iter(values))
            for bad in ("short", None):
                if bad:
                    values[first] = bad
                else:
                    del values[first]
                with self.subTest(key=key, bad=bad), self.assertRaises(ValueError):
                    eco.validate_host(data, self.kit, self.refs, self.expected)

    def test_host_and_kit_binding(self):
        for key in ("kitSha256", "compilerSha256", "licenseSha256"):
            data = copy.deepcopy(self.report)
            data["installation"][key] = "0" * 64
            with self.subTest(digest=key), self.assertRaises(ValueError):
                eco.validate_host(data, self.kit, self.refs, self.expected)

    def test_consistent_but_incomplete_archive(self):
        with tempfile.TemporaryDirectory() as temp:
            target = Path(temp) / self.kit.name
            with ZipFile(self.kit) as archive:
                payload = {p: archive.read(p) for p in archive.namelist()
                           if p.startswith("bin/") or p == "docs/LICENSE"}
                original = eco.load(archive.read(eco.dist.MANIFEST))
            # Produce a valid ZIP with a matching digest but no SDK or examples.
            original["files"] = {name: eco.dist.digest(body) for name, body in payload.items()}
            with ZipFile(target, "w") as partial, ZipFile(self.kit) as source:
                for name, body in payload.items():
                    partial.writestr(source.getinfo(name), body)
                partial.writestr(source.getinfo(eco.dist.MANIFEST), json.dumps(original))
            report = copy.deepcopy(self.report)
            report["installation"]["kitSha256"] = eco.file_hash(target)
            with self.assertRaisesRegex(ValueError, "archive inventory mismatch"):
                eco.validate_host(report, target, self.refs, self.expected)

    def test_failed_assembly_never_clobbers_an_existing_output(self):
        with tempfile.TemporaryDirectory() as temp:
            target = Path(temp) / "candidate"
            with self.assertRaisesRegex(ValueError, "interrupted"):
                with eco.new_directory(target) as out:
                    (out / "partial").touch()
                    raise ValueError("interrupted")
            self.assertFalse(target.exists())
            target.mkdir()
            with self.assertRaisesRegex(ValueError, "new output"):
                with eco.new_directory(target):
                    self.fail("existing output was opened")

    def test_payload_changes(self):
        with tempfile.TemporaryDirectory() as temp:
            test = Path(temp) / "copy"
            shutil.copytree(self.candidate, test)
            def reject(rel, value):
                path = test / rel
                original = path.read_bytes()
                path.write_bytes(value)
                try:
                    with self.subTest(file=rel), self.assertRaises(ValueError):
                        eco.check(test, self.refs, self.local)
                finally:
                    path.write_bytes(original)
            chinese, = (page for page in (test / "site").glob("*/index.html")
                        if '<html lang="zh-Hans"' in page.read_text(encoding="utf-8"))
            for name in ("site/llms.txt", chinese.relative_to(test), "editors/panda.vsix",
                         "editors/zed/extension.toml", "editors/neovim/parser/panda.so",
                         "editors/jetbrains/panda.tmLanguage.json"):
                reject(name, b"changed")
            reject("site/ecosystem.json", b"{}")
            reject("site/versions.json", b'{"format":1,"format":1}')
            (test / "site/unverified.html").touch()
            with self.assertRaises(ValueError):
                eco.check(test, self.refs, self.local)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--local", action="store_true")
    args = parser.parse_args()
    CandidateTests.candidate = args.candidate
    CandidateTests.local = args.local
    unittest.main(argv=sys.argv[:1])
