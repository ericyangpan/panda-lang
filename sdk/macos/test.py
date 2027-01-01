"""Offline acceptance tests for the native WebView SDK and example."""
import argparse
import itertools
import json
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from build import LAUNCH, SDK, package, run, swift

EXAMPLE = SDK.parents[1] / "examples/macos/deepseek"


def protocol(helper, cwd):
    count = 0

    def check(request, expected):
        nonlocal count
        count += 1
        raw = request if isinstance(request, str) else json.dumps(request)
        reply = subprocess.run([helper], cwd=cwd, env={}, input=raw.encode(),
                               capture_output=True, timeout=5)
        if expected is None:
            if reply.returncode == 0 or reply.stdout or b"DecodeError" not in reply.stderr:
                raise AssertionError((raw, reply))
        elif reply.returncode or reply.stderr or json.loads(reply.stdout) != expected:
            raise AssertionError((raw, expected, reply))

    site = "chat.deepseek.com"
    check(LAUNCH, dict(title="DeepSeek", host=site, width=1140, height=800,
                       min_width=600, min_height=440, external_links=True))
    external = ("docs.example.org", site + ".example", "a." + site, "xn--bcher-kva.de")
    hosts = (site, *external, "", "[::1]", "user@host.org")
    flags = (False, True)
    for scheme, host, port, auth, click, popup in itertools.product(
            ("http", "https"), hosts, (0, 443, 8443), flags, flags, flags):
        choice = "block"
        if scheme == "https" and port in (0, 443) and not auth:
            if host == site:
                choice = "current" if popup else "allow"
            elif click and host in external:
                choice = "external"
        check(dict(event="navigate", new_window=popup, user_initiated=click,
                   credentials=auth, port=port, host=host, scheme=scheme), {"action": choice})

    for key in LAUNCH:
        check({k: v for k, v in LAUNCH.items() if k != key}, None)
        check({**LAUNCH, key: None}, None)
    for bad in ("{", "[]", "{}{}", json.dumps(LAUNCH)[:-1] + ',"event":"launch"}',
                dict(LAUNCH, extra=1), dict(LAUNCH, port="0"), dict(LAUNCH, user_initiated="true")):
        check(bad, None)
    for invalid in (dict(LAUNCH, event="other"), dict(LAUNCH, credentials=True), dict(LAUNCH, host=site)):
        check(invalid, {"action": "block"})
    return count


def verify(panda, root):
    run(panda, "verify", SDK / "webview")
    build_dir = root / "build"
    app = package(EXAMPLE, panda, build_dir, "dev.dotpanda.examples.deepseek")
    moved = root / "Moved app" / app.name
    moved.parent.mkdir()
    app.rename(moved)
    run("codesign", "--verify", "--strict", "--deep", moved)
    contents = moved / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info["CFBundleName"] != "DeepSeek" or info["CFBundleIdentifier"] != "dev.dotpanda.examples.deepseek":
        raise AssertionError(info)
    host = contents / "MacOS" / info["CFBundleExecutable"]
    if b"chat.deepseek.com" in host.read_bytes():
        raise AssertionError("site policy embedded in the native shell")
    helper = contents / "Helpers/PandaApp"
    runs = protocol(helper, root)
    probe = root / "policy"
    swift([SDK / "host/Panda.swift", SDK / "tests/Policy.swift"], probe, build_dir / "swift-cache")
    run(probe, helper, cwd=root)
    print(f"Relocated app, code signatures and {runs} native protocol cases passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Panda WebView ") as tmp:
        verify(args.panda, Path(tmp))
