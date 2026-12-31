"""Inspect the Git checkout actually used by the compiler and ecosystem checks."""
import os
import re
import subprocess


def git_environment():
    # Git hooks can export a different repository or index to their children.
    env = os.environ.copy()
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE"):
        env.pop(key, None)
    return env


def checkout(path, name, strict):
    if not (path / ".git").exists():
        if strict:
            raise ValueError(f"{name} must be a Git checkout root")
        return None
    env = git_environment()
    if strict:
        root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], cwd=path, env=env)
        if not path.samefile(os.fsdecode(root).rstrip("\r\n")):
            raise ValueError(f"{name} must be a Git checkout root")

    head = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        cwd=path,
        env=env,
        stdout=subprocess.PIPE,
        text=True,
    )
    # A new repository can be verified locally before its first commit.
    if head.returncode not in (0, 1):
        head.check_returncode()
    revision = head.stdout.strip() or None
    if strict and not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", revision or ""):
        raise ValueError(f"{name} must have a committed HEAD")
    status = subprocess.check_output(
        ["git", "status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=none"],
        cwd=path,
        env=env,
    )
    if strict:
        # git status skips these files even if the worktree no longer matches HEAD.
        entries = subprocess.check_output(["git", "ls-files", "-v", "-z"], cwd=path, env=env)
        if any(row[:1] == b"S" or row[:1].islower() for row in entries.split(b"\0")):
            raise ValueError(f"{name} cannot use assume-unchanged or skip-worktree")
    if strict and status:
        raise ValueError(f"{name} must be clean, including untracked files")
    return {"revision": revision, "dirty": bool(status)}
