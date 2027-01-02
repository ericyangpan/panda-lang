"""Package a native Panda GUI entry point for local use on macOS."""
import argparse
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile

SDK = Path(__file__).resolve().parent
OPTIMIZATIONS = ("size", "balanced", "speed")


def build_options(parser):
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--optimize", choices=OPTIMIZATIONS,
                        help="native optimization mode (compiler default: balanced)")


def run(*args, **options):
    return subprocess.run(args, check=True, **options)


def icon(source, destination, stage):
    """Include macOS icon sizes up to the source PNG's native resolution."""
    info = run("sips", "-g", "pixelWidth", "-g", "pixelHeight", "-g", "format",
               source, capture_output=True, text=True).stdout
    dimensions = re.findall(r"pixel(?:Width|Height): (\d+)", info)
    if len(dimensions) != 2 or dimensions[0] != dimensions[1] or "format: png" not in info:
        raise ValueError("AppIcon.png must be a square PNG")
    width = int(dimensions[0])
    if width < 16:
        raise ValueError("AppIcon.png must be at least 16 × 16 pixels")
    images = stage / "AppIcon.iconset"
    images.mkdir()
    for points in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            pixels = points * scale
            if pixels > width:
                continue
            suffix = "@2x" if scale == 2 else ""
            path = images / f"icon_{points}x{points}{suffix}.png"
            if pixels == width:
                shutil.copyfile(source, path)
            else:
                run("sips", "-z", str(pixels), str(pixels), source, "--out", path,
                    stdout=subprocess.DEVNULL)
    run("iconutil", "-c", "icns", images, "-o", destination)


def package(project, panda, output, identifier, name=None, *, optimize=None):
    name = name or project.name
    if not re.fullmatch(r"[\w][\w .-]{0,62}", name) or name.endswith((" ", ".")):
        raise ValueError("expected a portable application name")
    if not re.fullmatch(r"[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)+", identifier):
        raise ValueError("expected a reverse-DNS bundle identifier")
    run(panda, "verify", project)
    output.mkdir(parents=True, exist_ok=True)
    destination = output / (name + ".app")
    if destination.is_symlink():
        raise ValueError("refusing to replace a symbolic link")
    if destination.exists():
        with (destination / "Contents/Info.plist").open("rb") as src:
            prior = plistlib.load(src)
        if prior.get("CFBundleIdentifier") != identifier or prior.get("PandaGUI") != 1:
            raise ValueError("refusing to replace an unrelated app")
    with tempfile.TemporaryDirectory(dir=output) as temp:
        stage = Path(temp)
        bundle = stage / destination.name
        contents = bundle / "Contents"
        executable = contents / "MacOS" / name
        resources = contents / "Resources"
        executable.parent.mkdir(parents=True)
        resources.mkdir()
        options = ["--optimize", optimize] if optimize is not None else []
        run(panda, "build", project, "--locked", "--target", "native", "--host", "gui",
            *options, "-o", executable)
        data = executable.read_bytes()
        if any(os.fsencode(path) in data for path in (project, SDK, stage, Path.home())):
            raise ValueError("local path embedded in native application")
        info = {
            "CFBundleName": name, "CFBundleDisplayName": name, "CFBundleExecutable": name,
            "CFBundleIdentifier": identifier, "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": "0.1.0", "CFBundleVersion": "1",
            "CFBundleDevelopmentRegion": "en", "CFBundleLocalizations": ["en", "zh-Hans"],
            "LSMinimumSystemVersion": "13.0", "NSHighResolutionCapable": True, "PandaGUI": 1,
        }
        source = project / "AppIcon.png"
        if source.is_file():
            icon(source, resources / "AppIcon.icns", stage)
            info["CFBundleIconFile"] = "AppIcon"
        shutil.copytree(SDK / "zh-Hans.lproj", resources / "zh-Hans.lproj")
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        run("codesign", "--force", "--sign", "-", "--timestamp=none", bundle)
        run("codesign", "--verify", "--strict", "--deep", bundle)
        previous = stage / "previous"
        if destination.exists():
            destination.rename(previous)
        try:
            bundle.rename(destination)
        except OSError:
            if previous.exists():
                previous.rename(destination)
            raise
        return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    build_options(parser)
    parser.add_argument("--name", help="display and executable name, default: project directory")
    parser.add_argument("--id", required=True, help="unique reverse-DNS bundle identifier")
    parser.add_argument("--out", type=Path, help="default: PROJECT/target/macos")
    args = parser.parse_args()
    if platform.system() != "Darwin":
        parser.error("AppKit and WebKit require a macOS build host")
    project = args.project.resolve()
    output = args.out.resolve() if args.out else project / "target/macos"
    print(package(project, args.panda, output, args.id, args.name, optimize=args.optimize))


if __name__ == "__main__":
    main()
