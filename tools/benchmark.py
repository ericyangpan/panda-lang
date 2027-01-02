"""Compare process-level workloads. Timings are observations, never pass thresholds."""
import argparse
from hashlib import sha256
import json
import math
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "benchmarks/runtime"
EXE = ".exe" if os.name == "nt" else ""
JSON_MODES = {
    "jsonDecode": "decode",
    "jsonDecodeShuffled": "decode",
    "jsonEncode": "encode",
    "jsonIntegers": "integers",
    "jsonLongTextDecode": "decode",
    "jsonLongTextEncode": "encode-events",
    "jsonEscapesDecode": "decode",
    "jsonEscapesEncode": "encode-events",
}


def decode_result(rows, iterations):
    checksum = sum(len(row["city"].encode()) + row["count"] + int(row["live"]) for row in rows)
    return f"{checksum * iterations}\n".encode()


def encode_result(encoded, iterations):
    prefix = f"{len(encoded) * (iterations - 1)}\n".encode() if iterations > 1 else b""
    return prefix + encoded + b"\n"


def cases(scale, iterations):
    # Integer products fit exactly even in a JavaScript Number. The reference
    # uses Python integers and derives the map checksum without building a map.
    yield "startup", 1, b"", b"0\n"
    steps = scale * 500_000
    state = 7 * pow(48271, steps, 2147483647) % 2147483647
    yield "cpu", steps, str(-steps).encode(), f"{state}\n".encode()
    size = scale * 4096
    total = 91 + sum((i % 257 + 1) * (i * 37 % 1009) for i in range(size))
    yield "collections", size, str(size).encode(), f"{total}\n".encode()
    rng = random.Random(237)
    numbers = [rng.randrange(-25000, 25001) for _ in range(scale * 2048)]
    score = sum(i * n for i, n in enumerate(sorted(numbers), 1))
    yield "sort", len(numbers), json.dumps(numbers).encode(), f"{score}\n".encode()
    words = "words " + "小熊猫   café\t🚀 東京 Alpha\n" * (scale * 1024)
    score = sum(i * len(word.encode()) for i, word in enumerate(words.split(), 1))
    yield "text", len(words.encode()), words.encode(), f"{score}\n".encode()
    cities = ["Zürich", "北京", 'A "quoted" city', "São Paulo", "Bogotá", "Lima\nNorte"]
    items = [{"city": cities[i % len(cities)], "count": i - 1, "live": i % 3 == 0}
             for i in range(scale * 512)]
    encoded = json.dumps(items, ensure_ascii=False, separators=(",", ":")).encode()
    wire = json.dumps(items, ensure_ascii=False).encode()
    yield "json", len(items), wire, encoded + b"\n"
    score = decode_result(items, iterations)
    yield "jsonDecode", len(items), wire, score
    # Applications receive other producers' field orders and escaping choices.
    # Keep the logical records and checksum identical in this second input.
    order = random.Random(1031)
    shuffled = [dict(order.sample(list(row.items()), len(row))) for row in items]
    mixed = json.dumps(shuffled, ensure_ascii=True, separators=(",", ":")).encode()
    yield "jsonDecodeShuffled", len(items), mixed, score
    yield "jsonEncode", len(items), str(len(items)).encode(), encode_result(encoded, iterations)
    # Lexicographic, non-index keys preserve the same order in all four
    # implementations, including encoders that sort map keys.
    grouped = {f"region/{i // 4:04d}-熊猫": items[i:i + 4] for i in range(0, len(items), 4)}
    wire = json.dumps(grouped, ensure_ascii=True, separators=(",", ":"))
    expected = json.dumps(grouped, ensure_ascii=False, separators=(",", ":")) + "\n"
    yield "jsonGroups", len(items), wire.encode(), expected.encode()
    # Use the same typed codec with fewer, much longer strings. Separate
    # ordinary UTF-8 from dense escapes so a speedup cannot hide a regression.
    for scenario, text in (
        ("jsonLongText", "Zürich / 北京 / 東京 🐼 / São Paulo " * 192),
        ("jsonEscapes", 'A"\\\n\t\x01\x1f' * 256),
    ):
        rows = [{"city": text + item["city"], "count": item["count"], "live": item["live"]}
                for item in items[::16]]
        wire = json.dumps(rows, ensure_ascii=False).encode()
        encoded = json.dumps(rows, ensure_ascii=False, separators=(",", ":")).encode()
        yield scenario, len(rows), wire, encoded + b"\n"
        yield scenario + "Decode", len(rows), wire, decode_result(rows, iterations)
        yield scenario + "Encode", len(rows), wire, encode_result(encoded, iterations)
    # Use exactly representable JSON integers in all hosts, including Node.
    limit = (1 << 53) - 1
    stream = random.Random(414)
    values = [0, -1, 1, -limit, limit]
    for i in range(len(values), scale * 1024):
        bound = 10 ** (i % 15 + 1) - 1
        values.append(stream.randint(-bound, bound))
    wire = json.dumps(values, separators=(",", ":")).encode()
    yield "jsonIntegers", len(values), wire, encode_result(wire, iterations)


def invoke(args, data=b"", expected=b"", *, profile=False, env=None):
    start = time.perf_counter_ns()
    result = subprocess.run(args, input=data, capture_output=True, timeout=180, env=env)
    ns = time.perf_counter_ns() - start
    if result.returncode or (not profile and result.stderr):
        raise RuntimeError(f"{args}: exit {result.returncode} {result.stderr[:1000]!r}")
    if result.stdout != expected:
        raise RuntimeError(f"{args}: expected {len(expected)} bytes {expected[:80]!r}, "
                           f"got {len(result.stdout)} bytes {result.stdout[:80]!r}")
    if profile:
        metrics = json.loads(result.stderr)["memory"]
        if metrics["liveBytes"] != 0 or metrics["liveBlocks"] != 0:
            raise RuntimeError(f"unreleased Panda storage: {metrics}")
        return metrics
    return ns


def summary(ns):
    ms = sorted(t / 1e6 for t in ns)
    return {
        "medianMs": round(statistics.median(ms), 4),
        "p95Ms": round(ms[math.ceil(len(ms) * .95) - 1], 4),
        "samplesNs": ns,
    }


def check_version(args):
    return subprocess.check_output(args, timeout=20, text=True).strip()


def references(cache, scratch, tools):
    tools["rust"] = check_version(["rustc", "--version"])
    go = scratch / ("go-workload" + EXE)
    ts = SOURCE / "workload.mts"
    rust = cache / "rust/release" / ("panda-runtime-reference" + EXE)
    subprocess.run(["cargo", "build", "--release", "--locked", "--quiet",
                    "--manifest-path", SOURCE / "rust/Cargo.toml", "--target-dir", cache / "rust"],
                   check=True, timeout=300)
    env = dict(os.environ, GOCACHE=str(cache / "go"), GOPROXY="off", GOTOOLCHAIN="local")
    subprocess.run(["go", "build", "-trimpath", "-o", go, SOURCE / "workload.go"],
                   check=True, env=env, timeout=180)
    tools["go"] = check_version(["go", "version"])
    return {"rust": [rust], "go": [go],
            "typescript": ["node", "--no-warnings", "--experimental-strip-types", ts]}


def measure(args, scratch):
    compiler = args.panda.resolve()
    source = SOURCE / "workload.panda"
    native = scratch / ("workload" + EXE)
    wasm = scratch / "workload.wasm"
    tools = {name: check_version([path, "--version"]) for name, path in [
        ("panda", compiler), ("node", "node")]}
    runners = {
        "pandaNative": [native],
        "pandaWasmNode": ["node", ROOT / "tools/run-wasm.mjs", wasm],
        "pandaRun": [compiler, "run", source],
    }
    if not args.panda_only:
        runners.update(references(args.cache.resolve(), scratch, tools))
    invoke([compiler, "lint", source])
    build = {}
    for name, command in [
        ("check", ["check", source]),
        ("wasm", ["build", source, "-o", wasm]),
        ("native", ["build", source, "--target", "native", "-o", native]),
    ]:
        build[name] = summary([invoke([compiler, *command]) for _ in range(args.build_samples)])
    sizes = {name: file.stat().st_size for name, file in [("pandaWasm", wasm), ("pandaNative", native)]}
    if not args.panda_only:
        sizes.update({name: runners[name][0].stat().st_size for name in ("go", "rust")})
    builds = {"nativeSha256": sha256(native.read_bytes()).hexdigest(),
              "wasmSha256": sha256(wasm.read_bytes()).hexdigest(),
              "compilerSha256": sha256(compiler.read_bytes()).hexdigest()}
    if args.baseline:
        baseline = args.baseline.resolve()
        before = scratch / ("baseline" + EXE)
        invoke([baseline, "build", source, "--target", "native", "-o", before])
        runners["pandaBaseline"] = [before]
        tools["pandaBaseline"] = check_version([baseline, "--version"])
        builds["baselineCompilerSha256"] = sha256(baseline.read_bytes()).hexdigest()
        sizes["pandaBaseline"] = before.stat().st_size
    scenarios = {}
    order = random.Random(899)
    for name, units, data, expected in cases(args.scale, args.json_iterations):
        mode = JSON_MODES.get(name)
        if args.json_only and name != "startup" and not name.startswith("json"):
            continue
        program_args = ["--", mode, str(args.json_iterations)] if mode else []
        commands = {key: [*cmd, *(program_args if key.startswith("panda") else program_args[1:])]
                    for key, cmd in runners.items()}
        metrics = invoke([compiler, "run", "--profile", "memory", source, *program_args],
                         data, expected, profile=True)
        timings = {key: [] for key in runners}
        names = list(runners)
        for i in range(-args.warmups, args.samples):
            order.shuffle(names)
            for runner in names:
                elapsed = invoke(commands[runner], data, expected)
                if i >= 0:
                    timings[runner].append(elapsed)
        results = {key: summary(values) for key, values in timings.items()}
        scenarios[name] = {
            "iterations": args.json_iterations if mode else 1,
            "units": units, "inputBytes": len(data), "outputBytes": len(expected),
            "stdinSha256": sha256(data).hexdigest(), "stdoutSha256": sha256(expected).hexdigest(),
            "timing": results,
            "pandaWasmStorage": metrics,
        }
        print(name, " ".join(f"{runner}={result['medianMs']}ms" for runner, result in results.items()),
              file=sys.stderr, flush=True)
    return {
        "format": 1, "platform": platform.platform(), "machine": platform.machine(),
        "toolchains": tools, "warmups": args.warmups, "samples": args.samples,
        "scale": args.scale, "build": build, "artifactBytes": sizes,
        "hashes": builds, "scenarios": scenarios,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    parser.add_argument("--scale", type=int, choices=(1, 4, 16), default=4)
    parser.add_argument("--warmups", type=int, default=1)
    parser.add_argument("--samples", type=int, default=7)
    parser.add_argument("--build-samples", type=int, default=3)
    parser.add_argument("--panda-only", action="store_true")
    parser.add_argument("--json-only", action="store_true", help="run startup and the JSON scenarios")
    parser.add_argument("--json-iterations", type=int, default=1,
                        help="repeat decoding or encoding within a process in the split workloads")
    parser.add_argument("--baseline", type=Path, help="also compile the native workload with this Panda")
    parser.add_argument("--cache", type=Path, default=ROOT / "target/performance-cache")
    args = parser.parse_args()
    if args.samples < 1 or args.build_samples < 1 or args.warmups < 0 or args.json_iterations < 1:
        parser.error("expected positive sample and iteration counts and non-negative warmups")
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(measure(args, Path(tmp)), indent=2))


if __name__ == "__main__":
    main()
