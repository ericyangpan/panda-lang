"""Test offline kit verification with a real Panda development compiler."""
import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(TOOLS))
import distribute as dist

VERIFY = TOOLS / "verify-kit.py"
SQUARE = "examples/0.1/square.panda"


class KitTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.version = dist.binary_version(cls.panda)
        cls.files = {
            dist.BIN: cls.panda.read_bytes(),
            "README.md": b"[Install](docs/tooling/installation.md#install)\n",
            "docs/LICENSE": (TOOLS.parent / "LICENSE").read_bytes(),
            "docs/tooling/installation.md": b"# Install\n[License](../LICENSE)\n",
            SQUARE: (TOOLS.parent / SQUARE).read_bytes(),
            # Only the checkout's installer is trusted, including for status.
            "tools/distribute.py": b"raise SystemExit('unexpected bundled installer')\n",
        }
        cls.archive = dist.bundle(cls.version, cls.files)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="panda kit ")
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name).resolve()
        self.kit = self.work / "开发 kit.zip"
        self.scratch = self.work / "temp"
        self.scratch.mkdir()

    def invoke(self, archive, error=None, checksum=None):
        self.kit.write_bytes(archive)
        scratch = str(self.scratch)
        env = dict(os.environ, TMPDIR=scratch, TEMP=scratch, TMP=scratch)
        args = [sys.executable, VERIFY, "--kit", self.kit.name, "--panda", self.panda,
                "--sha256", checksum or dist.digest(archive)]
        result = subprocess.run(args, cwd=self.work, env=env, capture_output=True, timeout=180)
        self.assertEqual(list(self.scratch.iterdir()), [])
        self.assertEqual(set(self.work.iterdir()), {self.kit, self.scratch})
        self.assertEqual(self.kit.read_bytes(), archive)
        if error:
            self.assertEqual(result.returncode, 1, result)
            self.assertEqual(result.stdout, b"")
            self.assertIn(error, result.stderr)
            self.assertNotIn(b"Traceback", result.stderr)
        else:
            self.assertEqual(result.returncode, 0, result)
            self.assertEqual(result.stderr, b"")
            self.assertEqual(json.loads(result.stdout), {
                "host": dist.host(), "compiler": self.version,
                "compilerSha256": dist.digest(self.files[dist.BIN]),
                "kitSha256": dist.digest(archive),
                "licenseSha256": dist.digest(self.files["docs/LICENSE"]),
            })

    def test_fresh_install(self):
        self.invoke(self.archive)

    def test_archive_identity(self):
        self.invoke(self.archive, b"lowercase SHA-256", "A" * 64)
        self.invoke(self.archive, b"archive SHA-256 mismatch", "0" * 64)
        self.invoke(b"truncated", b"zip file")
        with patch.object(dist, "host", return_value="other-host"):
            other = dist.bundle(self.version, self.files)
        self.invoke(other, b"expected a " + dist.host().encode())
        self.invoke(dist.bundle("99.0.0", self.files), b"kit and checkout versions differ")

    def test_consistent_but_wrong_content(self):
        # Each changed kit has valid inventory digests and a matching external hash.
        for path, content, error in [
            (dist.BIN, b"wrong binary", b"trusted executable"),
            ("docs/LICENSE", None, b"missing kit resource docs/LICENSE"),
            ("docs/LICENSE", self.files["docs/LICENSE"] + b"\n", b"differs from the checkout"),
            ("docs/tooling/installation.md", b"[source](../../Cargo.toml)\n", b"unresolved link"),
            ("README.md", b"", b"empty guide"),
            ("README.md", b"[missing](docs/missing.md)\n", b"unresolved link"),
            (SQUARE, b"fn main()\n  uses Console\n\n  do print(145)\n", b"unexpected square.panda"),
        ]:
            with self.subTest(path=path, error=error):
                files = dict(self.files)
                if content is None:
                    del files[path]
                else:
                    files[path] = content
                self.invoke(dist.bundle(self.version, files), error)

    def test_runtime_failures(self):
        verify = runpy.run_path(str(VERIFY))["verify"]
        self.kit.write_bytes(self.archive)
        args = self.kit, dist.digest(self.archive), self.panda
        real_run = subprocess.run

        def run(command, **options):
            result = real_run(command, **options)
            if fault == "skip" and command[1] == "verify":
                report = json.loads(result.stdout)
                report["stages"]["test"]["status"] = "skipped"
                result.stdout = json.dumps(report).encode()
            elif command[-1] == "midpoint.panda":
                if fault == "tamper":
                    (command[0].parents[1] / "versions" / self.version / SQUARE).write_bytes(b"")
                elif fault == "midpoint":
                    result.stdout = b"-1\n-1\n"
            return result

        for fault, reason in [
            ("skip", "did not pass all stages"),
            ("midpoint", "unexpected midpoint output"),
            ("tamper", "modified installed file"),
        ]:
            with self.subTest(fault=fault), patch.object(subprocess, "run", side_effect=run):
                with self.assertRaisesRegex(ValueError, reason):
                    verify(*args)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    compiler = parser.add_mutually_exclusive_group(required=True)
    compiler.add_argument("compiler", type=Path, nargs="?")
    compiler.add_argument("--panda", type=Path)
    options = parser.parse_args()
    KitTests.panda = (options.panda or options.compiler).resolve()
    unittest.main(argv=[sys.argv[0]])
