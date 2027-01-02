"""Offline checks for the signed GUI application. Live WebKit loading is opt-in."""
import argparse
import hashlib
from pathlib import Path
import plistlib
import re
import struct
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from build import SDK, build_options, package, run

EXAMPLE = SDK.parents[1] / "examples/desktop/deepseek"
ID = "dev.dotpanda.examples.deepseek"


def check_icon(path):
    source = (EXAMPLE / "AppIcon.png").read_bytes()
    if hashlib.sha256(source).hexdigest() != "56f27f54150b95d5dff0b95bf601a095524834f10be6ef36f1e63ca4e70ecafb":
        raise AssertionError("The example icon must match chat.deepseek.com manifest icon-512.png")
    # Check the decoded pixel sizes independently of the ICNS storage format.
    expected = {
        "icon_16x16.png": 16, "icon_16x16@2x.png": 32,
        "icon_32x32.png": 32, "icon_32x32@2x.png": 64,
        "icon_128x128.png": 128, "icon_128x128@2x.png": 256,
        "icon_256x256.png": 256, "icon_256x256@2x.png": 512,
        "icon_512x512.png": 512,
    }
    with tempfile.TemporaryDirectory() as tmp:
        images = Path(tmp) / "AppIcon.iconset"
        run("iconutil", "-c", "iconset", path, "-o", images)
        sizes = {p.name: struct.unpack_from(">II", p.read_bytes(), 16) for p in images.glob("*.png")}
        if sizes != {name: (size, size) for name, size in expected.items()}:
            raise AssertionError(f"Unexpected DeepSeek icon sizes: {sizes}")


def check_default_optimization(panda, root, exe):
    explicit = root / "balanced"
    run(panda, "build", EXAMPLE, "--locked", "--target", "native", "--host", "gui",
        "--optimize", "balanced", "-o", explicit)

    # Compare instructions independently of Mach-O UUIDs and signatures.
    def instructions(binary):
        return run("otool", "-X", "-s", "__TEXT", "__text", binary, capture_output=True).stdout

    default = instructions(exe)
    if not default or default != instructions(explicit):
        raise AssertionError("The default build must match --optimize balanced")


def check_projection(root):
    """Compile the macOS driver unit test separately from the Panda application."""
    probe = root / "projection"
    run("xcrun", "--sdk", "macosx", "clang", "-fobjc-arc", "-fblocks", "-Wall", "-Wextra",
        "-Werror", "-mmacosx-version-min=13.0", "-framework", "Foundation", "-framework", "AppKit",
        "-framework", "WebKit", SDK / "tests/projection.m", "-o", probe)
    run(probe, cwd=root)


def verify(panda, root, live, optimize):
    run(panda, "verify", SDK.parent / "gui")
    app = package(EXAMPLE, panda, root / "build", ID, "DeepSeek", optimize=optimize)
    moved = root / "Moved app" / app.name
    moved.parent.mkdir()
    app.rename(moved)
    run("codesign", "--verify", "--strict", "--deep", moved)
    contents = moved / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info["CFBundleName"] != "DeepSeek" or info["CFBundleIdentifier"] != ID:
        raise AssertionError(info)
    check_icon(contents / "Resources" / (info["CFBundleIconFile"] + ".icns"))
    exe = contents / "MacOS" / info["CFBundleExecutable"]
    binaries = [p for p in contents.rglob("*") if p.is_file() and p.stat().st_mode & 0o111]
    if binaries != [exe] or (contents / "Helpers").exists():
        raise AssertionError("Expected only the Panda executable")
    libs = run("otool", "-L", exe, capture_output=True, text=True).stdout
    symbols = run("nm", "-u", exe, capture_output=True, text=True).stdout
    if "AppKit.framework" not in libs or "WebKit.framework" not in libs or "libswift" in libs.lower():
        raise AssertionError(libs)
    if re.search(r"_(?:posix_spawnp?|exec\w*|fork|vfork|popen|system)$", symbols, re.M):
        raise AssertionError("Unexpected process launch dependency")
    if b"chat.deepseek.com" not in exe.read_bytes() or b"--panda-call" in exe.read_bytes():
        raise AssertionError("Expected the compiled site and static window driver")
    if optimize is None:
        check_default_optimization(panda, root, exe)
    if optimize == "size":
        exports = run("nm", "-gU", exe, capture_output=True, text=True).stdout
        if re.search(r"\b_main$", exports, re.M):
            raise AssertionError("The size build exported its internal entry point")
    print(f"{optimize or 'default'} executable: {exe.stat().st_size} bytes")
    print("Relocated application, signature, icon and native entry passed")
    if live:
        result = run(exe, "--check-webview", cwd=root, timeout=60, stdout=subprocess.PIPE, text=True)
        if "PASS hidden WebKit" not in result.stdout or result.stdout.count("Panda navigation: allow") < 2:
            raise AssertionError(result.stdout)
        print(result.stdout.rstrip())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    build_options(parser)
    parser.add_argument("--projection", action="store_true",
                        help="also compile and run the Objective-C driver unit test with Clang")
    parser.add_argument("--live", action="store_true", help="load the public site in a hidden, nonpersistent WebView")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Panda GUI ") as tmp:
        root = Path(tmp)
        verify(args.panda, root, args.live, args.optimize)
        if args.projection:
            check_projection(root)
