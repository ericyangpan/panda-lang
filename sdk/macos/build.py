"""Package a trusted Panda WebView project as a locally signed macOS app."""
import argparse
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile

SDK = Path(__file__).resolve().parent
MINIMUM = "13.0"
LAUNCH = {"event": "launch", "scheme": "", "host": "", "port": 0,
          "credentials": False, "user_initiated": False, "new_window": False}


def run(*args, **opts):
    return subprocess.run(args, check=True, **opts)


def swift(sources, output, cache):
    run("xcrun", "--sdk", "macosx", "swiftc", "-swift-version", "6", "-O",
        "-warnings-as-errors", "-target", f"{platform.machine()}-apple-macosx{MINIMUM}",
        "-module-cache-path", cache, "-file-prefix-map", f"{SDK}=sdk/macos",
        *sources, "-o", output)


def sign(path):
    run("/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none", path)


def package(project, panda, output, identifier):
    if not re.fullmatch(r"[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)+", identifier):
        raise ValueError("expected a reverse-DNS bundle identifier")
    run(panda, "verify", project)
    output.mkdir(parents=True, exist_ok=True)
    cache = output / "swift-cache"
    with tempfile.TemporaryDirectory(dir=output) as temp:
        stage = Path(temp)
        bundle = stage / "WebView.app"
        contents = bundle / "Contents"
        helper = contents / "Helpers/PandaApp"
        host = contents / "MacOS/WebView"
        resources = contents / "Resources"
        for directory in (helper.parent, host.parent, resources):
            directory.mkdir(parents=True)
        run(panda, "build", project, "--locked", "--target", "native", "-o", helper)
        # Read the actual compiled entry. No site configuration in Swift or Info.plist.
        result = run(helper, input=json.dumps(LAUNCH).encode(), stdout=subprocess.PIPE, timeout=10)
        settings = json.loads(result.stdout)
        title = settings["title"]
        if not isinstance(title, str) or not re.fullmatch(r"[\w][\w .-]{0,62}", title):
            raise ValueError("the window title must also be a safe app name")
        destination = output / (title + ".app")
        if destination.is_symlink():
            raise ValueError("refusing to replace a symbolic link")
        if destination.exists():
            with (destination / "Contents/Info.plist").open("rb") as src:
                prior = plistlib.load(src)
            if prior.get("CFBundleIdentifier") != identifier or prior.get("PandaWebView") != 1:
                raise ValueError("refusing to replace an unrelated app")

        swift(sorted((SDK / "host").glob("*.swift")), host, cache)
        iconset = stage / "AppIcon.iconset"
        iconset.mkdir()
        run("xcrun", "swift", "-module-cache-path", cache, SDK / "Icon.swift", iconset)
        run("/usr/bin/iconutil", "-c", "icns", iconset, "-o", resources / "AppIcon.icns")
        shutil.copytree(SDK / "zh-Hans.lproj", resources / "zh-Hans.lproj")
        info = {
            "CFBundleName": title, "CFBundleDisplayName": title,
            "CFBundleExecutable": host.name, "CFBundleIdentifier": identifier,
            "CFBundleShortVersionString": "0.1.0", "CFBundleVersion": "1",
            "CFBundlePackageType": "APPL", "CFBundleIconFile": "AppIcon",
            "CFBundleDevelopmentRegion": "en", "CFBundleLocalizations": ["en", "zh-Hans"],
            "NSHighResolutionCapable": True, "NSPrincipalClass": "NSApplication",
            "LSMinimumSystemVersion": MINIMUM, "PandaWebView": 1,
            "NSHumanReadableCopyright": "Independent Panda WebView example",
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        for binary in (host, helper):
            for path in (project, SDK, stage, Path.home()):
                if os.fsencode(path) in binary.read_bytes():
                    raise ValueError(f"local path embedded in {binary.name}")
        sign(helper)
        sign(bundle)
        run("/usr/bin/codesign", "--verify", "--strict", "--deep", bundle)
        old = stage / "previous"
        if destination.exists():
            destination.rename(old)
        try:
            bundle.rename(destination)
        except OSError:
            if old.exists():
                old.rename(destination)
            raise
        return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--panda", default="panda", help="compiler executable")
    parser.add_argument("--id", required=True, help="unique reverse-DNS bundle identifier")
    parser.add_argument("--out", type=Path, help="default: PROJECT/target/macos")
    args = parser.parse_args()
    if platform.system() != "Darwin":
        parser.error("AppKit and WebKit require a macOS build host")
    project = args.project.resolve()
    output = args.out.resolve() if args.out else project / "target/macos"
    print(package(project, args.panda, output, args.id))


if __name__ == "__main__":
    main()
