"""Prepare the host LLVM and LLD libraries used to build a Panda kit."""
import argparse
from hashlib import sha256
import os
from pathlib import Path, PurePosixPath
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
VERSION = "21.1.8"
ARCHIVE = f"llvm-project-{VERSION}.src.tar.xz"
URL = f"https://github.com/llvm/llvm-project/releases/download/llvmorg-{VERSION}/{ARCHIVE}"
DIGEST = "4633a23617fa31a3ea51242586ea7fb1da7140e426bd62fc164261fe036aa142"
DEFAULT = ROOT / "target/llvm" / VERSION
TARGETS = {"arm64": "AArch64", "aarch64": "AArch64", "amd64": "X86", "x86_64": "X86"}
DRIVERS = {"darwin": "MachO", "linux": "ELF", "win32": "COFF"}


def verify(path):
    digest = sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    if digest.hexdigest() != DIGEST:
        raise ValueError(f"Expected SHA-256 {DIGEST} for {ARCHIVE}")


def download(directory):
    archive = directory / ARCHIVE
    if archive.exists():
        return archive
    # A partial download must never become a trusted source archive.
    with tempfile.TemporaryDirectory(dir=directory) as temporary:
        part = Path(temporary) / ARCHIVE
        with urlopen(Request(URL), timeout=120) as response, part.open("wb") as output:
            shutil.copyfileobj(response, output, 1 << 20)
        verify(part)
        part.replace(archive)
    return archive


def sources(directory, archive):
    source = directory / "src"
    marker = source / ".panda-source"
    if marker.is_file() and marker.read_text().strip() == DIGEST:
        return source
    if source.exists():
        raise ValueError(f"Use a new LLVM build directory, unrecognized source tree at {source}")
    archive = archive or download(directory)
    verify(archive)
    with tempfile.TemporaryDirectory(dir=directory) as tmp:
        stage = Path(tmp) / "src"
        with tarfile.open(archive, "r|xz") as package:
            for member in package:
                if not member.isfile():
                    continue
                parts = PurePosixPath(member.name).parts
                if len(parts) < 3 or parts[0] != f"llvm-project-{VERSION}.src":
                    continue
                if parts[1] not in {"llvm", "lld", "cmake", "libunwind", "third-party"}:
                    continue
                if parts[2] in {"test", "unittests", "benchmarks"}:
                    continue
                if ".." in parts or "\\" in member.name or ":" in member.name:
                    raise ValueError(f"Unexpected path {member.name}")
                dest = stage.joinpath(*parts[1:])
                dest.parent.mkdir(parents=True, exist_ok=True)
                with package.extractfile(member) as stream, dest.open("xb") as output:
                    shutil.copyfileobj(stream, output)
                if member.mode & 0o111:
                    dest.chmod(0o755)
        (stage / ".panda-source").write_text(DIGEST + "\n")
        stage.rename(source)
    return source


def build(out, archive, jobs):
    target = TARGETS.get(platform.machine().lower())
    driver = DRIVERS.get(sys.platform)
    if not target or not driver:
        raise ValueError("LLVM kits support x86-64 and arm64 on macOS, Linux and Windows")
    out.mkdir(parents=True, exist_ok=True)
    source = sources(out, archive)
    flags = f'-Oz -DNDEBUG "-ffile-prefix-map={out.as_posix()}=/llvm" -ffunction-sections -fdata-sections'
    options = [
        "-G", "Ninja" if shutil.which("ninja") or os.name == "nt" else "Unix Makefiles",
        "-DCMAKE_BUILD_TYPE=MinSizeRel",
        "-DCMAKE_C_COMPILER=clang", "-DCMAKE_CXX_COMPILER=clang++",
        f"-DCMAKE_C_FLAGS_MINSIZEREL={flags}", f"-DCMAKE_CXX_FLAGS_MINSIZEREL={flags}",
        "-DLLVM_ENABLE_PROJECTS=lld", f"-DLLVM_TARGETS_TO_BUILD={target}",
        "-DBUILD_SHARED_LIBS=OFF", "-DLLVM_LINK_LLVM_DYLIB=OFF", "-DLLVM_BUILD_LLVM_DYLIB=OFF",
        "-DLLVM_BUILD_TOOLS=OFF", "-DLLVM_APPEND_VC_REV=OFF",
    ]
    if sys.platform == "darwin":
        options += ["-DCMAKE_OSX_DEPLOYMENT_TARGET=13.0", "-DLLVM_ENABLE_LTO=Full"]
    for part in ("TESTS", "EXAMPLES", "BENCHMARKS", "DOCS"):
        options.append(f"-DLLVM_INCLUDE_{part}=OFF")
    for part in ("EH", "RTTI", "ASSERTIONS", "BINDINGS", "ZLIB", "ZSTD", "LIBXML2",
                 "LIBEDIT", "LIBPFM", "UNWIND_TABLES", "PLUGINS", "Z3_SOLVER", "FFI",
                 "DOXYGEN", "SPHINX"):
        options.append(f"-DLLVM_ENABLE_{part}=OFF")
    targets = ["llvm-config", "lldCommon", f"lld{driver}", "LLVMAsmParser", "LLVMBitWriter", "LLVMLTO"]
    targets.extend(f"LLVM{target}{part}" for part in ("CodeGen", "AsmParser", "Disassembler"))
    subprocess.run(["cmake", "-S", source / "llvm", "-B", out, *options], check=True)
    subprocess.run(["cmake", "--build", out, "--parallel", str(jobs), "--target", *targets], check=True)
    print(f"PANDA_LLVM_DIR={out}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT, help="dedicated LLVM build directory")
    parser.add_argument("--archive", type=Path, help=f"use a local {ARCHIVE} instead of downloading")
    parser.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 2))
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("expected at least one build job")
    try:
        build(args.out.resolve(), args.archive, args.jobs)
    except (ValueError, OSError, subprocess.CalledProcessError, tarfile.TarError) as exc:
        parser.exit(1, f"LLVM preparation failed: {exc}\n")


if __name__ == "__main__":
    main()
