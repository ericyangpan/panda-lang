"""Check interactive UTF-8 output, large streams and Wasm memory reuse."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import select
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


def exchange(command, pairs, final, expected, cwd=None):
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, cwd=cwd) as child:
        def talk():
            for request, reply in pairs:
                child.stdin.write(request)
                child.stdin.flush()
                check(child.stdout.read(len(reply)) == reply, f"bad reply to {request[:50]!r}")
            child.stdin.write(final)
            child.stdin.close()
            check(child.stdout.read() == expected, "final line lost")
            check(child.wait() == 0 and not child.stderr.read(), "interactive run failed")

        with ThreadPoolExecutor(max_workers=1) as pool:
            try:
                pool.submit(talk).result(timeout=30)
            except BaseException:
                child.kill()
                child.wait()
                raise


def interactive(command):
    # Keep stdin open for a reply larger than a pipe and for the prefix of
    # the next record. Either case can deadlock if a refill skips the flush.
    pairs = [((line + "\r\n").encode(), f"{i}:{line}\n".encode())
             for i, line in enumerate(["熊猫", "猫" + "a" * 524288, "🐼 猫"], start=1)]
    pairs.append(("猫\npart".encode(), "4:猫\n".encode()))
    exchange([*command, "--", "猫", "--line-number"], pairs,
             "ial\nlast 猫".encode(), "6:last 猫\n".encode())


def terminal(command, directory):
    import tty

    # The program cannot read stdin until we have seen both prints. Flushing
    # only at an input refill would deadlock here, even on a real terminal.
    gate = directory / "ready"
    gate.unlink(missing_ok=True)
    master, slave = os.openpty()

    def expect(expected):
        while expected:
            check(select.select([master], [], [], 10)[0], "terminal response was buffered")
            data = os.read(master, len(expected))
            check(data and expected.startswith(data), f"bad terminal output: {data!r}")
            expected = expected[len(data):]

    try:
        tty.setraw(slave)
        with subprocess.Popen(command, cwd=directory, stdin=slave, stdout=slave,
                              stderr=subprocess.PIPE) as child:
            try:
                expect("42\n提示 🐼\n".encode())
                gate.touch()
                os.write(master, b"done\n")
                check(child.wait(timeout=10) == 0 and not child.stderr.read(), "terminal run failed")
                expect(b"done\n")
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        os.close(master)
        os.close(slave)


def builds(cli, source, directory):
    wasm = directory / "app.wasm"
    native = directory / ("app.exe" if os.name == "nt" else "app")
    locked = ["--locked"] if source.is_dir() else []
    for target, file in (("wasm", wasm), ("native", native)):
        run([cli, "build", source, *locked, "--target", target, "-o", file])
    return {"embedded": [cli, "run", source, *locked],
            "node": ["node", NODE, wasm], "native": [native]}


def prompts(cli, directory):
    source = directory / "prompt.panda"
    source.write_text("""use std.fs
use std.io

fn main()
  fails InputError
  uses Console, FileSystem.Read

  do print(42)
  do print("提示 🐼")
  loop
    match do fs.read("ready")
      Ok(_) -> break
      Err(_) -> ()
  match try do io.read_line()
    Some(line) ->
      do print(line)
      if line == "whole"
        do print(try do read_stdin())
    None -> ()
""", encoding="utf-8")
    for name, cmd in builds(cli, source, directory).items():
        command = [*cmd, "--allow-read", "ready"]
        if os.name == "posix":
            terminal(command, directory)
        (directory / "ready").touch()
        exchange(command, [(b"whole\npart", "42\n提示 🐼\nwhole\n".encode())],
                 b"ial", b"partial\n", cwd=directory)
        result = subprocess.run(command, cwd=directory, input=b"\xff\n", stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, timeout=30)
        check(result.returncode == 1 and result.stdout.startswith("42\n提示 🐼\n".encode())
              and b"main failed: InputError" in result.stdout,
              f"{name}: stdout must precede the failure: {result.stdout[:250]!r}")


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
        prompts(cli, Path(work))
        commands = builds(cli, APP, Path(work))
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
