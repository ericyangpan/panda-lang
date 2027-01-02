"""Exercise documentation receipts with disposable Git repositories and a stub compiler."""
from contextlib import redirect_stderr, redirect_stdout
from hashlib import sha256
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("check_docs", Path(__file__).with_name("check-docs.py"))
docs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(docs)


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-c", "user.name=Panda Test", "-c", "user.email=test@example.invalid", *args],
        cwd=repo, text=True,
    ).strip()


def commit(repo):
    git(repo, "add", "-A")
    git(repo, "commit", "-qm", "test: record fixture", "--allow-empty")


class CheckDocs(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name).resolve()
        self.compiler = base / "panda"
        self.website = base / "website"
        self.tooling = base / "tooling"
        self.repos = dict(compiler=self.compiler, website=self.website, tooling=self.tooling)
        for repo, package in [
            (self.compiler, "panda-lang"),
            (self.website, "panda-lang-website"),
            (self.tooling, "panda-lang-tooling"),
        ]:
            repo.mkdir()
            (repo / "package.json").write_text(json.dumps({"name": package}))
        (self.compiler / ".gitignore").write_text("/target/\n")
        self.record = {
            "compiler": "0.0.1", "symbols": 3, "examples": 2,
            "sha256": dict.fromkeys(("catalog", "grammar", "programs", "browser", "verifier"), "e" * 64),
        }
        (self.website / "verification.json").write_text(json.dumps(self.record))
        self.target = self.compiler / "target"
        self.target.mkdir()
        self.receipt = self.target / "docs-verification.json"
        self.panda = self.target / "docs-compiler" / "panda"
        self.digest = sha256(b"compiler").hexdigest()

        # Keep fixture Git commands independent of the caller's repository and configuration.
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        self.start(patch.dict(os.environ, env, clear=True))
        self.start(patch.object(docs, "ROOT", self.compiler))
        self.build = self.start(patch.object(docs, "build", side_effect=self.fake_build))
        self.verify = self.start(patch.object(subprocess, "check_call", return_value=0))

    def start(self, patcher):
        self.addCleanup(patcher.stop)
        return patcher.start()

    def init(self, *repos):
        for repo in repos or self.repos.values():
            git(repo, "init", "-q")
            commit(repo)

    def fake_build(self, directory, install):
        self.assertEqual(directory, self.panda.parent)
        self.assertIsNone(install)
        self.assertFalse(self.receipt.exists())
        directory.mkdir(exist_ok=True)
        self.panda.write_bytes(b"compiler")
        return {"compiler": str(self.panda), "sha256": self.digest, "version": "0.0.1"}

    def check(self, *args):
        with patch.object(sys, "argv", ["check-docs.py", *map(str, args)]), \
                redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            docs.main()
        return json.loads(self.receipt.read_bytes())

    def rejected(self, message, *args):
        self.receipt.write_text('{"strict": true}')
        with self.assertRaisesRegex(SystemExit, message):
            self.check(*args)
        self.assertFalse(self.receipt.exists())

    def test_clean_detached_checkout(self):
        self.init()
        git(self.tooling, "checkout", "--detach", "-q")
        expected = {
            name: {"revision": git(repo, "rev-parse", "HEAD"), "dirty": False}
            for name, repo in self.repos.items()
        }
        self.receipt.write_text("old")
        self.assertEqual(self.check("--strict"), {
            "strict": True, **expected,
            "compilerBinarySha256": self.digest, "verification": self.record,
        })
        command, = self.verify.call_args.args
        self.assertEqual(command, [self.panda, "verify-docs", self.website])
        self.assertEqual(self.verify.call_args.kwargs["cwd"], self.compiler)
        env = self.verify.call_args.kwargs["env"]
        self.assertEqual(Path(env["PANDA_TOOLING"]), self.tooling)
        self.assertEqual(env["PANDA_SOURCES"].split(os.pathsep),
                         [str(self.compiler / name) for name in ("examples", "sdk", "benchmarks")])

    def test_strict_rejects_hidden_edits(self):
        self.init()
        for name, flag in (("website", "assume-unchanged"), ("tooling", "skip-worktree")):
            repo = self.repos[name]
            git(repo, "update-index", "--" + flag, "package.json")
            manifest = repo / "package.json"
            manifest.write_text(json.dumps({**json.loads(manifest.read_text()), "edited": True}))
            self.assertEqual(git(repo, "status", "--porcelain"), "")
            self.rejected(name + ".*" + flag, "--strict")
            git(repo, "update-index", "--no-" + flag, "package.json")
            git(repo, "restore", "package.json")

    def test_linked_worktree_with_inherited_git_environment(self):
        self.init()
        linked = self.tooling.with_name("linked tools")
        git(self.tooling, "worktree", "add", "-q", "--detach", str(linked))
        with patch.dict(os.environ, GIT_DIR=str(self.compiler / ".git"),
                        GIT_WORK_TREE=str(self.compiler), GIT_INDEX_FILE=str(self.compiler / ".git/index")):
            report = self.check("--strict", "--tooling", linked)
        self.assertEqual(report["tooling"]["revision"], git(linked, "rev-parse", "HEAD"))
        self.assertEqual(self.verify.call_args.kwargs["env"]["PANDA_TOOLING"], str(linked))

    def test_local_sync_with_custom_paths(self):
        self.init(self.compiler)
        (self.compiler / "package.json").write_text("changed")
        git(self.tooling, "init", "-q")
        website = self.website.rename(self.website.with_name("other site"))
        tooling = self.tooling.rename(self.tooling.with_name("other tools"))
        report = self.check("--sync", "--website", website, "--tooling", tooling)
        self.assertIs(report["strict"], False)
        self.assertTrue(report["compiler"]["dirty"])
        self.assertIsNone(report["website"])
        self.assertEqual(report["tooling"], {"revision": None, "dirty": True})
        self.assertEqual(self.verify.call_args.args[0], [self.panda, "verify-docs", website, "--sync"])
        self.assertEqual(self.verify.call_args.kwargs["env"]["PANDA_TOOLING"], str(tooling))

    def test_preflight_errors_clear_previous_success(self):
        self.rejected("2", "--strict", "--sync")
        self.rejected("2", "--strict", "--website")
        self.rejected("trusted checkout", "--strict", "--website", self.tooling)
        self.rejected("compiler.*Git checkout root", "--strict")
        self.init(self.compiler, self.website)
        self.rejected("tooling.*Git checkout root", "--strict")
        git(self.tooling, "init", "-q")
        self.rejected("tooling.*committed HEAD", "--strict")
        self.build.assert_not_called()

    def test_duplicate_root(self):
        (self.compiler / "package.json").write_text((self.website / "package.json").read_text())
        self.init()
        self.rejected("distinct", "--strict", "--website", self.compiler)
        self.build.assert_not_called()

    def test_directory_inside_another_repository(self):
        self.init()
        nested = self.website / "nested"
        (nested / ".git").mkdir(parents=True)
        (nested / "package.json").write_text((self.website / "package.json").read_text())
        self.rejected("website.*Git checkout root", "--strict", "--website", nested)
        self.build.assert_not_called()

    def test_dirty_worktrees_fail_before_build(self):
        self.init()
        git(self.website, "config", "status.showUntrackedFiles", "no")
        (self.website / "extra").write_text("untracked")
        self.rejected("website.*clean", "--strict")
        (self.website / "extra").unlink()
        (self.tooling / "extra").write_text("staged")
        git(self.tooling, "add", "extra")
        self.rejected("tooling.*clean", "--strict")
        self.build.assert_not_called()

    def test_changes_during_build_and_verification(self):
        self.init()

        def changed_build(*args, **kwargs):
            commit(self.compiler)  # A new commit with the same tree still changes the receipt.
            return self.fake_build(*args, **kwargs)

        self.build.side_effect = changed_build
        self.rejected("compiler HEAD changed", "--strict")
        self.build.side_effect = self.fake_build
        self.verify.side_effect = lambda *a, **kw: (self.website / "package.json").write_text("changed")
        self.rejected("website.*clean", "--strict")
        git(self.website, "restore", "package.json")
        self.verify.side_effect = lambda *a, **kw: (self.tooling / "extra").touch()
        self.rejected("tooling.*clean", "--strict")

    def test_invalid_evidence(self):
        for record in (
            dict(self.record, compiler="0.0.2"), dict(self.record, examples=True),
            dict(self.record, symbols=1), dict(self.record, sha256={}),
            dict(self.record, sha256=dict(self.record["sha256"], grammar="invalid")),
            dict(self.record, path=str(self.website)),
        ):
            with self.subTest(record=record):
                (self.website / "verification.json").write_text(json.dumps(record))
                with self.assertRaisesRegex(SystemExit, "verification"):
                    docs.verification(self.website, {"version": "0.0.1"}, True)

    def test_failed_runs_leave_no_receipt(self):
        self.init()
        self.verify.side_effect = lambda *a, **kw: self.panda.write_bytes(b"other")
        self.rejected("compiler changed", "--strict")
        self.verify.side_effect = subprocess.CalledProcessError(1, "verify-docs")
        self.receipt.write_text("old")
        with self.assertRaises(subprocess.CalledProcessError):
            self.check("--strict")
        self.assertFalse(self.receipt.exists())
        self.verify.side_effect = None
        with patch.object(Path, "replace", side_effect=OSError("busy")), self.assertRaises(OSError):
            self.check("--strict")
        self.assertEqual(list(self.target.iterdir()), [self.panda.parent])


if __name__ == "__main__":
    unittest.main()
