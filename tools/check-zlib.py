"""Exercise the trusted C ABI and exchange zlib streams with Python."""

import argparse
from pathlib import Path
from shutil import copytree
import struct
import subprocess
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]


def stored(data):
    """Create a single final DEFLATE stored block with an Adler-32 trailer."""
    a, b = 1, 0
    for byte in data:
        a = (a + byte) % 65521
        b = (a + b) % 65521
    n = len(data)
    return b"\x78\x01\x01" + struct.pack("<HH", n, 65535 - n) + data + struct.pack(">HH", b, a)


def source(streams):
    yield "use zlib\n"
    yield "fn main()\n  fails Bounds, zlib.CompressionError\n  uses Console\n"
    for i, (stream, expected) in enumerate(streams):
        yield f"  mut raw{i} = Buffer[Byte]({len(stream)}, 0)"
        for j, byte in enumerate(stream):
            yield f"  try raw{i}.set!({j}, {byte})"
        if expected is None:
            yield f"  match zlib.decompress(raw{i}.view(), capacity: 1024)"
            yield '    Ok(_) -> do print("unexpected")'
            yield '    Err(_) -> do print("rejected")'
            continue
        yield f"  let data{i} = try zlib.decompress(raw{i}.view(), capacity: {len(expected)})"
        yield f"  let out{i} = try zlib.compress(data{i}.view(), level: {i % 11 - 1})"
        for name in (f"data{i}", f"out{i}"):
            yield f"  do print({name}.length())"
            yield f"  for item in {name}\n    do print(item)"


def check_cli(panda, work):
    samples = [b"", b"\0", b"a\0b", "熊猫🐼".encode(), bytes(range(256)), b"panda" * 128]
    streams = [(encode(x), x) for x in samples for encode in (stored, zlib.compress)]
    stream = stored(b"hello")
    streams.extend((s, None) for s in [stream[:-1], stream + b"!", stream * 2, stream[:-1] + b"\0"])
    copytree(ROOT / "sdk/zlib", work / "adapter")
    subprocess.run([panda, "init", "exchange"], cwd=work, check=True)
    app = work / "exchange"
    (app / "src/main.panda").write_text("\n".join(source(streams)) + "\n", encoding="utf-8")
    subprocess.run([panda, "pkg", "add", "zlib", "--path", "../adapter"], cwd=app, check=True)
    subprocess.run([panda, "build", "--locked", "--target", "native", "-o", "app"], cwd=app, check=True)
    output = subprocess.check_output([app / "app"], cwd=app, text=True)
    lines = iter(output.splitlines())

    def block():
        return bytes(int(next(lines)) for _ in range(int(next(lines))))

    for i, (_, expected) in enumerate(streams):
        if expected is None:
            if next(lines) != "rejected":
                raise ValueError(f"invalid stream {i} accepted")
        else:
            if block() != expected:
                raise ValueError(f"Panda decoded stream {i} incorrectly")
            decoder = zlib.decompressobj()
            if decoder.decompress(block()) != expected or not decoder.eof or decoder.unused_data:
                raise ValueError(f"Python decoded stream {i} incorrectly")
    if next(lines, None) is not None:
        raise ValueError("unexpected trailing program output")
    print(f"{len(samples) * 2} two-way streams and 4 malformed streams passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    parser.add_argument("--bridge", action="store_true",
                        help="also compile the SDK reference bridge tests with cc and rustc")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        if args.bridge:
            obj = work / "zlib.o"
            subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", "-fPIC",
                            "-c", ROOT / "sdk/bridge/zlib.c", "-o", obj], check=True)
            test = work / "bridge"
            subprocess.run(["rustc", "--edition=2024", "--test", ROOT / "sdk/bridge/zlib.rs",
                            "-C", f"link-arg={obj}", "-C", "link-arg=-lz", "-o", test], check=True)
            subprocess.run([test], check=True)
        check_cli(args.panda.resolve(), work)


if __name__ == "__main__":
    main()
