"""Compare a streaming JSON Lines report with a Python model on all three hosts."""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import random
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "examples/log_summary"
SKIP = ("--", "--skip-invalid")


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def line(event):
    return json.dumps(event, ensure_ascii=False, separators=(",", ":")).encode()


def expected(events, rejected=0):
    levels = Counter(event["level"] for event in events)
    times = [e["duration_ms"] for e in events if e.get("duration_ms") is not None]
    return line(dict(accepted=len(events), rejected=rejected, timed=len(times), total_ms=sum(times),
                     by_level=levels)) + b"\n"


def verify(commands, data, output=b"", args=(), failure=None, profile=False):
    memory = None
    for host, command in commands.items():
        measure = profile and host == "embedded"
        opts = ["--profile", "memory"] if measure else []
        result = subprocess.run([*command, *opts, *args], input=data, capture_output=True, timeout=180)
        check(result.returncode == int(bool(failure)) and result.stdout == output,
              f"{host} {args} expected {failure or output!r}, got {result.returncode}, "
              f"{result.stdout[:500]!r}, {result.stderr[:500]!r}")
        if measure:
            memory = json.loads(result.stderr)["memory"]
            check(memory["liveBytes"] == memory["liveBlocks"] == 0, f"live storage: {memory}")
        elif failure:
            check(result.stderr.endswith(f"main failed: {failure}\n".encode()) and
                  result.stderr.count(b"\n") == 1, f"{host}: {result.stderr[:500]!r}")
        else:
            check(not result.stderr, f"{host}: {result.stderr[:500]!r}")
    return memory


def records(commands):
    rng = random.Random(1729)
    labels = ["WARN", "warn", "警告", "é", "e\u0301", "🐼" * 16, "a\0b", "__proto__", "10", "2"]
    events = [{"level": label} for label in labels]
    for _ in range(512):
        event = {"level": rng.choice(labels), "service": "网关", "message": "a\n\"b\""}
        if rng.randrange(3):
            event["duration_ms"] = rng.choice([None, 0, rng.randrange(1000000)])
        events.append(event)
    invalid = [b"", b"{", b"{}", b'{"level":"x","level":"y"}', line({"level": "🐼" * 16 + "z"}),
               line({"level": "　"}), line({"level": "INFO", "message": 7}),
               line({"level": "INFO", "duration_ms": -1}), line({"level": "INFO", "extra": 4})]
    stream = [line(e) for e in events]
    for row in invalid:
        stream.insert(rng.randrange(len(stream)), row)
    verify(commands, b"\r\n".join(stream), expected(events, len(invalid)), SKIP)


def limits(commands):
    levels = [{"level": str(i)} for i in range(256)] + [{"level": "7"}]
    full = b"".join(line(e) + b"\n" for e in levels)
    verify(commands, full, expected(levels))
    verify(commands, full + b'{"level":"new"}', args=SKIP, failure="log_summary.LogError.TooManyLevels")
    verify(commands, b"\n" * 1000, expected([], 1000), SKIP)
    verify(commands, b"\n" * 1001, args=SKIP, failure="log_summary.LogError.TooManyErrors")
    maximum = {"level": "INFO", "duration_ms": 2**63 - 1}
    verify(commands, line(maximum), expected([maximum]))
    verify(commands, line(maximum) + b'\n{"level":"ERROR","duration_ms":1}', args=SKIP,
           failure="Overflow")
    for bad in [b"\xff", b"x" * (16 * 1024 * 1024 + 1)]:
        verify(commands, b'{"level":"OK"}\n' + bad + b"\n", args=SKIP, failure="InputError")


def streaming(commands):
    labels = ["INFO", "WARN", "警告", "🐼"]
    events = [{"level": labels[i % 4], "duration_ms": i, "message": "." * 8192} for i in range(64)]
    block = b"".join(line(e) + b"\r\n" for e in events)
    small = verify({"embedded": commands["embedded"]}, block, expected(events), profile=True)
    large = verify(commands, block * 32, expected(events * 32), profile=True)
    check(len(block) * 32 > 16 * 1024 * 1024, "stream must exceed the whole-input limit")
    for metric in ("heapBytes", "peakLiveBytes"):
        # The larger report needs a few more digits for its counters.
        check(large[metric] <= small[metric] + 1024 < 1024 * 1024,
              f"{metric} grew with line count: {small} vs {large}")
    return {"inputBytes": len(block) * 32, "small": small, "large": large}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, required=True)
    cli = parser.parse_args().panda.resolve()
    with tempfile.TemporaryDirectory() as work:
        wasm = Path(work) / "summary.wasm"
        native = Path(work) / ("summary.exe" if os.name == "nt" else "summary")
        for target, path in (("wasm", wasm), ("native", native)):
            subprocess.run([cli, "build", APP, "--locked", "--target", target, "-o", path],
                           check=True, timeout=180)
        commands = {"embedded": [cli, "run", APP, "--locked"],
                    "node": ["node", ROOT / "tools/run-wasm.mjs", wasm], "native": [native]}
        records(commands)
        limits(commands)
        print(json.dumps({"hosts": list(commands), "stream": streaming(commands)}))


if __name__ == "__main__":
    main()
