"""Check interactive UTF-8 output, large streams and Wasm memory reuse."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "examples/0.17/find_lines"
NODE = ROOT / "tools/run-wasm.mjs"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def run(command, data=b"", profile=False):
    result = subprocess.run(command, input=data, capture_output=True, timeout=180)
    check(result.returncode == 0 and (profile or not result.stderr),
          f"{command!r} exited {result.returncode}: {result.stderr[:500]!r}")
    return result


def interactive(command):
    # Keep stdin open while awaiting a reply larger than a pipe buffer.
    # Closing stdin first can hide deferred output and unbounded buffering.
    with subprocess.Popen([*command, "--", "猫", "--line-number"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        def exchange():
            for index, line in enumerate(["熊猫", "猫" + "a" * 524288, "🐼 猫"], start=1):
                child.stdin.write((line + "\r\n").encode())
                child.stdin.flush()
                answer = child.stdout.readline()
                check(answer == f"{index}:{line}\n".encode(), f"bad reply on line {index}")
            child.stdin.write("ignored\nlast 猫".encode())
            child.stdin.close()
            check(child.stdout.read() == "5:last 猫\n".encode(), "final line lost")
            check(child.wait() == 0 and not child.stderr.read(), "interactive run failed")

        with ThreadPoolExecutor(max_workers=1) as pool:
            try:
                pool.submit(exchange).result(timeout=30)
            except BaseException:
                child.kill()
                child.wait()
                raise


def corpus():
    lines = []
    for i in range(2048):
        prefix = ("ERROR 熊猫", "ok", "🙂 warning", "no errors", "Error", "")[i % 6]
        text = prefix + ("." * (i % 1536) if prefix else "")
        lines.append(text.encode() + (b"\r\n" if i % 2 else b"\n"))
    return b"".join(lines)


def counts(commands, data):
    selected = sum(b"error" not in line.lower() for line in data.split(b"\n"))
    options = ["--", "Error", "--ignore-case", "--invert", "--count"]
    memory = None
    for name, command in commands.items():
        result = run([*command, *options], data, profile=name == "embedded")
        check(result.stdout == f"{selected}\n".encode(), f"{name}: incorrect count {result.stdout!r}")
        if name == "embedded":
            report = json.loads(result.stderr)
            memory = report["memory"]
            check(memory["liveBlocks"] == 0 and memory["liveBytes"] == 0,
                  f"leaked storage: {memory}")
            lines = next(site for site in report["sites"] if site["operation"] == "std.io.read_line")
            # One allocation attempt per line, including the unterminated tail.
            # Reading None at EOF allocates nothing.
            check(lines["executions"] == data.count(b"\n") + 1, "wrong number of line values")
    check(memory is not None, "embedded profile required")
    return {"inputBytes": len(data), "matches": selected, "heapBytes": memory["heapBytes"],
            "peakLiveBytes": memory["peakLiveBytes"], "poolHits": memory["poolHits"]}


def tail_window(cli, data):
    window = 128
    command = [cli, "run", ROOT / "examples/0.17/tail", "--locked", "--profile", "memory",
               "--", str(window)]
    result = run(command, data, profile=True)
    expected = b"".join(line.removesuffix(b"\r") + b"\n" for line in data.split(b"\n")[-window:])
    check(result.stdout == expected, "ring did not preserve the latest lines")
    memory = json.loads(result.stderr)["memory"]
    check(memory["liveBlocks"] == 0 and memory["liveBytes"] == 0 and memory["copiedBytes"] == 0,
          f"generic ring retained or copied storage: {memory}")
    check(memory["inPlaceWrites"] == data.count(b"\n") + 1, "expected one in-place write per line")
    return memory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", required=True, type=Path)
    args = parser.parse_args()
    cli = args.panda.resolve()
    with tempfile.TemporaryDirectory() as work:
        wasm = Path(work) / "find.wasm"
        native = Path(work) / ("find.exe" if os.name == "nt" else "find")
        for target, file in (("wasm", wasm), ("native", native)):
            run([cli, "build", APP, "--locked", "--target", target, "-o", file])
        commands = {"embedded": [cli, "run", APP, "--locked"],
                    "node": ["node", NODE, wasm], "native": [native]}
        for name, command in commands.items():
            try:
                interactive(command)
            except Exception as e:
                raise RuntimeError(f"{name} did not return a complete line before EOF") from e
        commands["embedded"].extend(["--profile", "memory"])
        block = corpus()
        tail = b"last record"
        small = counts({"embedded": commands["embedded"]}, block + tail)
        large = counts(commands, block * 20 + tail)
        check(large["inputBytes"] > 16 * 1024 * 1024, "stream must exceed read_stdin limit")
        for key in ("heapBytes", "peakLiveBytes"):
            check(small[key] == large[key] < 1024 * 1024,
                  f"{key} grew with input volume: {small} vs {large}")
        ring = tail_window(cli, block * 20 + tail)
        print(json.dumps({"hosts": list(commands), "single": small, "repeated": large, "ring": ring}))


if __name__ == "__main__":
    main()
