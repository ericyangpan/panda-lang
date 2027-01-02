"""Build the release corpus twice, compare artifacts and check each host.

Only temporary copies are modified. macOS builds see an empty tool path.
Other hosts see just their LLVM and linker tools. The optional reference is an
independently built compiler of the same revision. No package registry or
network is used.
"""
import argparse
from dataclasses import dataclass
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "tools"))
from distribute import check_paths
NODE = ROOT / "tools/run-wasm.mjs"
EXE = ".exe" if os.name == "nt" else ""


@dataclass(frozen=True)
class Case:
    output: str = ""
    stdin: bytes = b""
    failure: str = ""
    grants: tuple = ()


REPORT = "42\n1\n-2\n7\n9223372036854775807\n-1\n-5\n"
STATEMENT = "小熊猫\n0\n120\nCNY\n"
CONFIG = '{"host":"local","port":8080,"enabled":true}\n'
CONSTANTS = b"const answer = base * 2\nconst base = 10 + 22 // 2\n"
PARTS = ("inputs/answer.panda", "inputs/base.panda")
READ_PARTS = ("--allow-read", PARTS[1], "--allow-read", PARTS[0])


SCRIPTS = {
    "0.1/square.panda": [Case("144\n")],
    "0.1/countdown.panda": [Case("3\n2\n1\n")],
    "0.1/fibonacci.panda": [Case("0\n1\n55\n")],
    "0.2/readings.panda": [Case("42\n-1\n-2\n1\n")],
    "design/rectangle.panda": [Case("12\n48\n")],
    "design/first_positive.panda": [Case("4\n7\n7\n")],
    "design/transfer.panda": [Case("0\n1000\n500\n")],
    "0.3/views.panda": [Case("3\n5\n-1\n4\n")],
    "0.3/exclusive.panda": [Case("1\n-1\n0\n42\n0\n")],
    "0.11/exchange.panda": [Case("1\n2\n3\n")],
    "0.11/orders.panda": [Case("1\n🐼\n4\nred\n🐼\n4\nred\n2\n1\n2\n0\n")],
    "0.11/order_index.panda": [Case("Erica\n100\n2\n2\nMary\n550\n0\n1\n49.99\n550\n50.01\n")],
    "0.9/features/generate.panda": [
        Case(failure="std.fs.FileError"),
        Case("fn logging?() => true\n", grants=("--allow-read", "options.json")),
    ],
    "1.0/layout_scan/input.panda": [Case("🐼 # Panda\n1\n")],
}
PROGRAMS = {
    "0.4/report": [Case(REPORT)],
    "0.5/log_check": [
        Case("正常\n"),
        Case("发现错误\n", "🐼 ERROR\n".encode()),
        Case("输入错误\n", b"\xff"),
    ],
    "0.6/statement": [Case(STATEMENT)],
    "0.7/word_count": [
        Case("0\n", b"  \n"),
        Case("4\n熊猫\n2\n🐼\n1\ncafé\n1\ncafe\u0301\n1\n",
             "熊猫　🐼 熊猫 café cafe\u0301".encode()),
        Case(stdin=b"\xff", failure="InputError"),
    ],
    "0.7/calculator": [
        Case("-3\n", b"-5 // 2"),
        Case("-1\n", b"5 % -2"),
        Case("0.12\n", b"1 round2 8"),
        Case("0.38\n", b"3 round2 8"),
        Case("2.5\n", b"5 decimal 2"),
        Case(stdin=b"5 / 2", failure="InexactDivision"),
        Case(stdin=b"1 decimal 3", failure="InexactDivision"),
        Case(stdin=b"-9223372036854775808 / -1", failure="Overflow"),
        Case(stdin=b"5 / 0", failure="DivisionByZero"),
        Case(stdin=b"1 ^ 1", failure="calculator.ExpressionError.UnknownOperator"),
    ],
    "0.8/config": [
        Case(failure="std.fs.FileError"),
        Case(CONFIG, grants=("--allow-read", "config.json")),
    ],
    "0.8/mock_payment": [
        Case(failure="std.net.NetworkError"),
        Case("receipt\n", grants=("--mock-network", "receipt")),
    ],
    "0.9/features": [Case("logging enabled\n")],
    "0.12/orders": [
        Case("{}\n", b"[]"),
        Case('{"Ada":{"count":2,"total":50},"小熊猫":{"count":1,"total":5}}\n',
             grants=("--allow-read", "orders.json", "--", "orders.json", " PAID ")),
        Case(failure="std.fs.FileError", grants=("--", "orders.json")),
        Case(stdin=b'[{"customer":"A","status":"paid","amount":false}]',
             failure="std.json.DecodeError at $[0].amount"),
        Case(failure="orders.UsageError.TooManyArguments", grants=("--", "a", "b", "c")),
    ],
    "0.14/frequencies": [
        Case(failure="NativeError", stdin=b"a\nb"),
        Case(failure="std.text.TextError", grants=("--", "invalid")),
    ],
    "0.14/fetch": [
        Case("online\n", grants=("--mock-network", '{"message":"online"}', "--", "http://example.test/status")),
        Case(failure="std.net.NetworkError", grants=("--", "http://example.test/status")),
        Case(failure="Bounds"),
    ],
    "0.15/word_service": [Case(failure="std.http.HttpError")],
    "0.17/find_lines": [
        Case("2:熊猫\n", "x\r\n熊猫".encode(), grants=("--", "猫", "--line-number")),
        Case("2\n", b"abc\nABC\n\nz", grants=("--", "Bc", "--count", "--invert", "--ignore-case")),
        Case("\nx\n", b"\nx\n", grants=("--", "")),
        Case(failure="find_lines.UsageError.MissingPattern"),
        Case(failure="find_lines.UsageError.InvalidOption", grants=("--", "x", "--bad")),
        Case(failure="find_lines.UsageError.ConflictingModes",
             grants=("--", "x", "--count", "--line-number")),
        Case("x\n", b"x\n\xff", "InputError", grants=("--", "x")),
    ],
    "0.17/tail": [
        Case(""),
        Case("a\n\n", b"a\n\n"),
        Case("猫\nlast\n", "a\r\nb\n猫\r\nlast".encode(), grants=("--", "2")),
        Case("b\n", b"a\nb", grants=("--", "1")),
        Case(failure="Bounds", grants=("--", "0")),
        Case(failure="Bounds", grants=("--", "16777217")),
        Case(failure="std.text.TextError", grants=("--", "NaN")),
        Case(failure="tail.UsageError.TooManyArguments", grants=("--", "1", "2")),
        Case(stdin=b"kept\n\xff", failure="InputError", grants=("--", "1")),
    ],
    "0.18/frontend": [
        Case('{"kind":"word","start":0,"end":4}\n'
             '{"kind":"newline","start":4,"end":4}\n'
             '{"kind":"indent","start":6,"end":8}\n'
             '{"kind":"quoted","start":8,"end":17}\n'
             '{"kind":"newline","start":17,"end":17}\n'
             '{"kind":"dedent","start":24,"end":24}\n'
             '{"kind":"eof","start":24,"end":24}\n',
             '名?\r\n  "熊猫#"  # ok\n'.encode()),
        Case('{"kind":"missing_exponent","start":0,"end":3}\n', b"1E+x",
             failure="frontend.SourceError.InvalidSource"),
        Case(stdin=b"\xff", failure="InputError"),
        Case('{"name":"answer","value":42,"start":6,"end":12}\n'
             '{"name":"base","value":21,"start":30,"end":34}\n',
             CONSTANTS, grants=("--", "constants")),
        Case('{"kind":"cyclic_constant","start":6,"end":7}\n',
             b"const x = y\nconst y = x\n", failure="frontend.SourceError.InvalidSource",
             grants=("--", "constants")),
        Case('{"kind":"inexact_division","start":13,"end":14}\n',
             b"const n = 10 / 3\n", failure="frontend.SourceError.InvalidSource",
             grants=("--", "constants")),
        Case(failure="frontend.SourceError.InvalidMode", grants=("--", "unknown")),
        Case(stdin=CONSTANTS, failure="std.fs.FileError", grants=("--", "wasm", "values.wasm")),
        Case('{"kind":"division_by_zero","start":12,"end":13}\n', b"const x = 1 / 0",
             failure="frontend.SourceError.InvalidSource",
             grants=("--allow-create", "values.wasm", "--", "wasm", "values.wasm")),
        Case(stdin=CONSTANTS, grants=("--allow-create", "values.wasm", "--", "wasm", "values.wasm")),
        Case('{"file":"inputs/answer.panda","binding":{"name":"answer","value":42,"start":6,"end":12}}\n'
             '{"file":"inputs/base.panda","binding":{"name":"base","value":21,"start":6,"end":10}}\n',
             stdin=b"\xff", grants=(*READ_PARTS, "--", "constants", *PARTS)),
        Case('{"file":"inputs/answer.panda","diagnostic":{"kind":"unknown_constant","start":15,"end":19}}\n',
             failure="frontend.SourceError.InvalidSource",
             grants=("--allow-read", PARTS[0], "--", "constants", PARTS[0])),
        Case('{"file":"inputs/base.panda","diagnostic":{"kind":"duplicate_constant","start":6,"end":10}}\n',
             failure="frontend.SourceError.InvalidSource",
             grants=(*READ_PARTS, "--allow-create", "values.wasm", "--", "wasm", "values.wasm", *PARTS, PARTS[1])),
        Case(failure="std.fs.FileError",
             grants=("--allow-read", PARTS[0], "--allow-create", "values.wasm", "--", "wasm", "values.wasm", *PARTS)),
        Case(grants=(*READ_PARTS, "--allow-create", "values.wasm", "--", "wasm", "values.wasm", *PARTS)),
    ],
    "0.19/stock_report": [
        Case('{"quantities":{"B-2":3,"茶":2,"A-1":1},"total":6,"maximum":3}\n',
             (ROOT / "examples/0.19/stock_report/scans.json").read_bytes()),
        Case('{"quantities":{},"total":0,"maximum":null}\n', b"[]"),
        Case('{"quantities":{"__proto__":2,"10":1,"2":1,"":1},"total":5,"maximum":2}\n',
             b'["__proto__","10","2","","__proto__"]'),
        Case('{"quantities":{"a\\u0000b":2},"total":2,"maximum":2}\n',
             b'["a\\u0000b","a\\u0000b"]'),
        Case('{"quantities":{"é":1,"e\u0301":1,"🐼":1},"total":3,"maximum":1}\n',
             '["é","e\u0301","🐼"]'.encode()),
        Case(stdin=b'["B-2",42]', failure="std.json.DecodeError at $[1]"),
        Case(stdin=b"{}", failure="std.json.DecodeError at $"),
        Case(stdin=b"\xff", failure="InputError"),
    ],
    "csv_to_json": [
        Case('[]\n'),
        Case('[["a",""],["1","a\\r\\nb"],[]]\n', b'a,\r\n1,"a\r\nb"\r\n\n'),
        Case('[{"order":"001","name":"熊猫","note":"blue, green"},'
             '{"order":"002","name":"Ada","note":"first\\nsecond"}]\n',
             (ROOT / "examples/csv_to_json/orders.csv").read_bytes(), grants=("--", "--header")),
        Case(stdin=b'a,b\n1,"x', failure="csv.Error.UnclosedQuote"),
        Case(stdin=b"a,a\n1,2", failure="csv_to_json.ConversionError.DuplicateName",
             grants=("--", "--header")),
        Case(stdin=b"a,b\n1", failure="csv_to_json.ConversionError.WrongColumnCount",
             grants=("--", "--header")),
        Case(stdin=b"\xff", failure="InputError"),
    ],
    "0.20/dispatch": [
        Case('{"schedule":[{"id":"C","recipient":"Café"},{"id":"A","recipient":"书店"}],'
             '"waiting":{"B":"Market","D":"花店"},"rejected":['
             '{"id":"B","index":2,"reason":"index out of range"},'
             '{"id":"A","index":1,"reason":"not waiting"}]}\n',
             (ROOT / "examples/0.20/dispatch/requests.json").read_bytes()),
        Case('{"schedule":[],"waiting":{},"rejected":[]}\n',
             b'{"waiting":{},"requests":[],"undo":0}'),
        Case('{"schedule":[{"id":"A","recipient":"Shop"},{"id":"B","recipient":"Bank"}],'
             '"waiting":{},"rejected":[{"id":"B","index":-1,"reason":"index out of range"},'
             '{"id":"X","index":99,"reason":"not waiting"}]}\n',
             b'{"waiting":{"A":"Shop","B":"Bank"},"requests":[{"id":"A","index":0},'
             b'{"id":"B","index":-1},{"id":"B","index":1},{"id":"X","index":99}],"undo":0}'),
        Case('{"schedule":[{"id":"A","recipient":"A"},{"id":"B","recipient":"B"}],'
             '"waiting":{"X":"X","D":"D","C":"C"},"rejected":[{"id":"A","index":0,"reason":"not waiting"}]}\n',
             b'{"waiting":{"A":"A","B":"B","C":"C","D":"D","X":"X"},"requests":['
             b'{"id":"A","index":0},{"id":"B","index":1},{"id":"C","index":0},'
             b'{"id":"D","index":1},{"id":"A","index":0}],"undo":2}'),
        Case('{"schedule":[],"waiting":{"B":"B","A":"A"},"rejected":[]}\n',
             b'{"waiting":{"A":"A","B":"B"},"requests":[{"id":"A","index":0},'
             b'{"id":"B","index":0}],"undo":9223372036854775807}'),
        Case(stdin=b'{"waiting":{},"requests":[],"undo":-1}', failure="dispatch.BatchError.NegativeUndo"),
        Case(stdin=b'{"waiting":{},"requests":[{"id":"A","index":"0"}],"undo":0}',
             failure="std.json.DecodeError at $.requests[0].index"),
    ],
    "0.22/reconcile": [
        Case('{"removed":["山/雪.jpg","old.png"],"added":['
             '{"file":"海/月光.v2.jpg","title":"月光.v2"},{"file":"Café.png","title":"Café"}]}\n',
             (ROOT / "examples/0.22/reconcile/photos.json").read_bytes()),
        Case('{"removed":[],"added":[]}\n', b'{"before":[],"after":[]}'),
        Case('{"removed":[],"added":[]}\n',
             b'{"before":["a","b","b"],"after":["b","a","a"]}'),
        Case('{"removed":["z","a"],"added":[]}\n', b'{"before":["z","a","z"],"after":[]}'),
        Case('{"removed":[],"added":[{"file":"dir\\\\.hidden","title":".hidden"}]}\n',
             b'{"after":["dir\\\\.hidden","dir\\\\.hidden"]}'),
        Case('{"removed":[],"added":[{"file":"é.png","title":"é"},{"file":"e\u0301.png","title":"e\u0301"}]}\n',
             '{"before":null,"after":["é.png","e\u0301.png"]}'.encode()),
        Case(failure="std.json.DecodeError at $"),
        Case(stdin=b'{"before":[]}', failure="std.json.DecodeError at $.after"),
        Case(stdin=b'{"after":["a",false]}', failure="std.json.DecodeError at $.after[1]"),
        Case(stdin=b"\xff", failure="InputError"),
    ],
    "0.23/latency": [
        Case('{"total":6,"median_ms":105,"ranks":['
             '{"limit_ms":125,"below":5,"equal":0,"above":1},'
             '{"limit_ms":100,"below":1,"equal":2,"above":3}]}\n',
             (ROOT / "examples/0.23/latency/samples.json").read_bytes()),
        Case('{"total":0,"median_ms":null,"ranks":[{"limit_ms":0,"below":0,"equal":0,"above":0}]}\n',
             b'{"samples_ms":[],"limits_ms":[0]}'),
        Case('{"total":3,"median_ms":7,"ranks":['
             '{"limit_ms":0,"below":0,"equal":0,"above":3},'
             '{"limit_ms":7,"below":0,"equal":3,"above":0},'
             '{"limit_ms":8,"below":3,"equal":0,"above":0}]}\n',
             b'{"samples_ms":[7,7,7],"limits_ms":[0,7,8]}'),
        Case('{"total":2,"median_ms":9223372036854775806,"ranks":[]}\n',
             b'{"samples_ms":[9223372036854775807,9223372036854775806],"limits_ms":[]}'),
        Case(stdin=b'{"samples_ms":[2,-1],"limits_ms":[0]}', failure="latency.BatchError.NegativeSample"),
        Case(stdin=b'{"samples_ms":[1],"limits_ms":[1,-1]}', failure="latency.BatchError.NegativeLimit"),
        Case(stdin=b'{"samples_ms":[1,false],"limits_ms":[]}', failure="std.json.DecodeError at $.samples_ms[1]"),
        Case(stdin=b'{"samples_ms":[]}', failure="std.json.DecodeError at $.limits_ms"),
    ],
    "log_summary": [
        Case('{"accepted":4,"rejected":0,"timed":3,"total_ms":18,'
             '"by_level":{"INFO":2,"警告":1,"ERROR":1}}\n',
             (ROOT / "examples/log_summary/events.jsonl").read_bytes()),
        Case('{"accepted":0,"rejected":0,"timed":0,"total_ms":0,"by_level":{}}\n'),
        Case('{"accepted":2,"rejected":1,"timed":1,"total_ms":2,"by_level":{"OK":2}}\n',
             b'{"level":"OK"}\r\nbad\n{"level":"OK","duration_ms":2}', grants=("--", "--skip-invalid")),
        Case(stdin=b'{"level":"OK"}\n{"level":"x","duration_ms":-1}',
             failure="std.json.DecodeError at $.duration_ms"),
        Case(stdin=b'{"level":"OK"}\n\xff', grants=("--", "--skip-invalid"), failure="InputError"),
        Case(failure="log_summary.LogError.InvalidArguments", grants=("--", "--bad")),
    ],
    # Standard hosts have no window driver. The macOS SDK tests the linked GUI.
    "desktop/deepseek": [Case(failure="NativeError")],
    "1.0/layout_scan": [
        Case(failure="std.fs.FileError"),
        Case(failure="std.fs.FileError", grants=("--allow-read", "input.panda")),
        Case(failure="std.fs.FileError", grants=("--allow-create", "layout.bin")),
        Case(grants=("--allow-read", "input.panda", "--allow-create", "layout.bin")),
    ],
}
LIBRARIES = [("0.4", "calibration", "report"), ("0.6", "bank", "statement")]
SOURCE_LIBRARIES = [("0.17", "ring", "tail")]
NATIVE_ONLY = "0.9/compression"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def build_environment(directory):
    """Keep the host compiler toolchains out of all application builds."""
    directory.mkdir()
    if sys.platform == "darwin":
        return {key: str(directory) for key in ("PATH", "SDKROOT", "DEVELOPER_DIR")}
    tools = ("opt", "llc", "lld-link" if os.name == "nt" else "ld")
    for tool in tools:
        source = shutil.which(tool + EXE)
        if source:
            destination = directory / (tool + EXE)
            if os.name == "nt":
                # Windows symlinks may require developer mode.
                shutil.copyfile(source, destination)
                # Shared LLVM installs ship their DLLs beside the utilities.
                # Keep only those runtime libraries in the isolated tool path.
                for library in Path(source).parent.glob("LLVM*.dll"):
                    copy = directory / library.name
                    if not copy.exists():
                        shutil.copyfile(library, copy)
            else:
                destination.symlink_to(Path(source).absolute())
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("CARGO", "RUST")) and k not in {"CC", "CXX", "CLANG", "CL"}}
    env["PATH"] = str(directory)
    return env


def run(cwd, *command, data=b"", code=0, env=None):
    result = subprocess.run(command, cwd=cwd, input=data, capture_output=True, timeout=180, env=env)
    if result.returncode != code or (code == 0 and result.stderr):
        raise RuntimeError(f"{command!r} exited {result.returncode} in {cwd}\n"
                           f"stdout: {result.stdout[:1400]!r}\nstderr: {result.stderr[:1400]!r}")
    return result


def report(cwd, *command, code=0):
    result = run(cwd, *command, "--json", code=code)
    doc = json.loads(result.stdout)
    require(not result.stderr and doc["version"] == 1 and doc["ok"] == (code == 0),
            f"invalid CLI report for {command}: {result!r}")
    require(bool(doc["diagnostics"]) == bool(code), f"unexpected diagnostics: {doc}")
    return doc


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def same(first, second):
    require(first.read_bytes() == second.read_bytes(),
            f"artifact mismatch: {first} ({digest(first)}) and {second} ({digest(second)})")
    return digest(first)


def check_case(cwd, command, case):
    result = run(cwd, *command, *case.grants, data=case.stdin, code=int(bool(case.failure)))
    expected = case.output.encode()
    require(result.stdout == expected,
            f"{command} {case}: expected {expected!r}, got {result.stdout[:300]!r}")
    if case.failure:
        message = f"main failed: {case.failure}\n".encode()
        require(result.stderr.endswith(message) and result.stderr.count(b"\n") == 1,
                f"{command}: expected {message!r}, got {result.stderr[:300]!r}")


def check_layout(cwd, command, case):
    path = cwd / "layout.bin"
    if case.failure:
        require(not path.exists(), f"unexpected layout output from {command}")
        return
    spans = [(3, 9, 9), (1, 10, 12), (3, 24, 24), (3, 90, 90), (1, 91, 95),
             (3, 119, 119), (2, 120, 122), (3, 133, 133), (2, 134, 134), (0, 134, 134)]
    expected = b"".join(struct.pack("<BII", *span) for span in spans)
    require(path.read_bytes() == expected, f"wrong layout records from {command}")
    path.unlink()


def check_constant_module(cwd, command, case):
    path = cwd / "values.wasm"
    if case.failure or "wasm" not in case.grants:
        require(not path.exists(), f"unexpected constant module from {command}")
        return
    # Two immutable exported i64 globals, answer = 42 and base = 21.
    expected = bytes.fromhex("0061736d01000000 060b027e00422a0b7e0042150b "
                             "07110206616e73776572030004626173650301")
    require(path.read_bytes() == expected, f"wrong constant module from {command}")
    run(cwd, "node", "-e", """
        const mod = new WebAssembly.Module(require('node:fs').readFileSync('values.wasm'));
        const instance = new WebAssembly.Instance(mod);
        const {answer, base} = instance.exports;
        if (WebAssembly.Module.imports(mod).length || answer.value !== 42n || base.value !== 21n)
          throw new Error("invalid constant exports");
    """)
    path.unlink()


def verify(cwd, cli):
    doc = report(cwd, cli, "verify")
    require(doc["stages"]["check"]["status"] == doc["stages"]["lint"]["status"] == "passed",
            f"check or lint did not run for {cwd}")
    status = doc["stages"]["test"]
    require((status["status"] == "passed" and doc["tests"] and
             all(t["passed"] and t["assertions"] > 0 for t in doc["tests"]))
            or (status == {"status": "skipped", "reason": "no root-package tests"}
                and not doc["tests"]), f"unexpected test report: {doc}")
    for _ in range(2):
        require(not run(cwd, cli, "fmt", "--dry-run").stdout, f"format drift: {cwd}")


def generate(cwd, cli):
    source = cwd / "src/generated.panda"
    expected = source.read_bytes()
    source.unlink()
    command = (cli, "pkg", "generate", "--input")
    first = report(cwd, *command, "options.json")
    repeat = report(cwd, *command, "options.json")
    require(first["changed"] and not repeat["changed"] and
            dict(first, changed=False) == repeat and source.read_bytes() == expected,
            "generated source is not reproducible")
    shutil.copyfile(cwd / "options.json", cwd / "other.json")
    denied = report(cwd, *command, "other.json", code=1)
    require("undeclared input" in denied["diagnostics"][0]["message"] and
            source.read_bytes() == expected, "undeclared build input changed source")
    return repeat


def upgrade(root, cli):
    old = root / "upgrade"
    shutil.copytree(ROOT / "tests/fixtures/0.4", old)
    for name, command, diagnostic, start, end in (
            ("report", "check", "E0205", 18, 20), ("calibration", "test", "E1001", 170, 174)):
        cwd = old / name
        lock = (cwd / "Panda.lock").read_bytes()
        issue = report(cwd, cli, command, "--locked", code=1)["diagnostics"][0]
        span = issue["primary"]
        require((issue["code"], span["startByte"], span["endByte"]) ==
                (diagnostic, start, end), f"unexpected legacy diagnostic: {issue}")
        require((cwd / "Panda.lock").read_bytes() == lock, "legacy check changed lock")
        current = root / "examples/0.4" / name
        same(cwd / "Panda.toml", current / "Panda.toml")
        # Apply the reviewed source migration while retaining the original
        # manifests and locks. Only the dependency update may change a lock.
        shutil.rmtree(cwd / "src")
        shutil.copytree(current / "src", cwd / "src")
    stale = old / "report/Panda.lock"
    original = stale.read_bytes()
    report(old / "report", cli, "check", "--locked", code=1)
    require(stale.read_bytes() == original, "failed locked check changed lock")
    for name in ("calibration", "report"):
        cwd = old / name
        run(cwd, cli, "pkg", "lock")
        same(cwd / "Panda.lock", root / "examples/0.4" / name / "Panda.lock")
        verify(cwd, cli)


def package(root, cli, version, producer, consumer):
    base = root / "packages" / version
    base.mkdir(parents=True)
    for name in (producer, consumer):
        shutil.copytree(root / "examples" / version / name, base / name)
    lib, app = base / producer, base / consumer
    run(lib, cli, "pkg", "pack", "-o", "../object")
    shutil.rmtree(lib)
    (base / "object").rename(lib)
    require({p.name for p in lib.iterdir()} == {"Panda.pandai", "Panda.pandao"},
            f"unexpected package output in {lib}")
    before = digest(app / "Panda.lock")
    report(app, cli, "check", "--locked", code=1)
    require(digest(app / "Panda.lock") == before, "invalidated lock was overwritten")
    run(app, cli, "pkg", "lock")
    require(digest(app / "Panda.lock") != before, "object dependency did not change lock")
    verify(app, cli)


def source_package(root, cli, version, producer, consumer):
    stage = root / "staging" / version
    for name in (producer, consumer):
        shutil.copytree(root / "examples" / version / name, stage / name)
    target = root / "sources" / version / consumer
    target.parent.mkdir(parents=True, exist_ok=True)
    run(stage / consumer, cli, "pkg", "pack", "--source", "-o", target)
    same(stage / consumer / "Panda.lock", target / "Panda.lock")
    shutil.rmtree(stage)
    verify(target, cli)


def prepare(root, cli):
    root.mkdir()
    codecs = ("base64", "csv", "hex", "url")
    for path in ("examples", "sdk/zlib", "sdk/sqlite", "sdk/gui", "sdk/window_driver",
                 *(f"sdk/{name}" for name in codecs)):
        shutil.copytree(ROOT / path, root / path,
                        ignore=shutil.ignore_patterns("target", ".DS_Store", "layout.bin"))
    examples = root / "examples"
    known = set(PROGRAMS) | {f"{v}/{lib}" for v, lib, _ in LIBRARIES + SOURCE_LIBRARIES}
    known.add(NATIVE_ONLY)
    found = {p.parent.relative_to(examples).as_posix() for p in examples.rglob("Panda.toml")}
    # Some runnable scripts are nested inside projects. Exclude only package
    # source trees and the constant fragments read by the frontend example.
    sources = {examples / key / "src" for key in found}
    fragments = {examples / "0.18/frontend" / part for part in PARTS}
    scripts = {p.relative_to(examples).as_posix() for p in examples.rglob("*.panda")
               if p not in fragments and sources.isdisjoint(p.parents)}
    require(known == found, f"missing package coverage: {known ^ found}")
    require(set(SCRIPTS) == scripts, f"missing script coverage: {set(SCRIPTS) ^ scripts}")
    run(root, cli, "init", "hello")
    verify(root / "hello", cli)
    verify(root / "sdk/gui", cli)
    for name in codecs:
        verify(root / "sdk" / name, cli)
        run(root / "hello", cli, "pkg", "add", name, "--sdk")
        same(root / "sdk" / name / "src" / f"{name}.panda",
             root / "hello/vendor" / name / "src" / f"{name}.panda")
    verify(root / "hello", cli)
    for key in sorted(known):
        verify(examples / key, cli)
    for key in SCRIPTS:
        for command in ("check", "lint"):
            report(examples, cli, command, key)
    receipt = generate(examples / "0.9/features", cli)
    upgrade(root, cli)
    for args in LIBRARIES:
        package(root, cli, *args)
    for args in SOURCE_LIBRARIES:
        source_package(root, cli, *args)
    (root / "out").mkdir()
    return receipt


def build(root, cli, key, target, env):
    path = root / key
    cwd, args = (path.parent, [path.name]) if path.is_file() else (path, [".", "--locked"])
    suffix = ".wasm" if target == "wasm" else EXE
    out = root / "out" / (key.replace("/", "-").removesuffix(".panda") + suffix)
    run(cwd, cli, "build", *args, "--target", target, "-o", out, env=env)
    require(out.is_file() and out.stat().st_size > 0, f"missing {out}")
    check_paths(out.read_bytes(), [root, cli.parent])
    return cwd, args, out


def compression(root, cli, env):
    path = root / "examples" / NATIVE_ONLY
    old = root / "out/rejected.wasm"
    old.write_bytes(b"prior artifact")
    bad = run(path, cli, "build", "--locked", "--target", "wasm", "-o", old, code=1, env=env)
    require(b"zlib" in bad.stderr and old.read_bytes() == b"prior artifact",
            "unsupported target replaced artifact or omitted dependency")
    if sys.platform not in ("darwin", "linux"):
        rejected = run(path, cli, "build", "--locked", "--target", "native", "-o",
                       root / "out/unsupported.exe", code=1, env=env)
        require(b"zlib" in rejected.stderr, "missing platform limitation")
        return "unsupported target rejected"
    _, _, native = build(root, cli, "examples/" + NATIVE_ONLY, "native", env)
    text = "Panda 🐼".encode()
    check_case(path, [native], Case(f"{len(text)}\n" + "".join(f"{b}\n" for b in text)))
    return "native passed"


def corpus():
    libraries = []
    programs = {f"examples/{key}": cases for key, cases in (SCRIPTS | PROGRAMS).items()}
    programs["hello"] = [Case("144\n")]
    programs["upgrade/report"] = [Case(REPORT)]
    for version, lib, app in LIBRARIES:
        programs[f"packages/{version}/{app}"] = PROGRAMS[f"{version}/{app}"]
        for part in ("Panda.pandai", "Panda.pandao"):
            key = f"packages/{version}/{lib}/{part}"
            libraries.append(key)
    for version, _, app in SOURCE_LIBRARIES:
        programs[f"sources/{version}/{app}"] = PROGRAMS[f"{version}/{app}"]
    return programs, libraries


def check_release(root, cli, reference):
    a, b = root / "first", root / "separate-checkout"
    env = build_environment(root / "build-tools")
    label = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    for binary in (cli, reference):
        check_paths(binary.read_bytes(), [binary.parent])
        require(run(root, binary, "--version").stdout == f"panda {label}\n".encode(),
                f"compiler does not match this checkout: {binary}")
    require(prepare(a, cli) == prepare(b, reference), "generator receipts differ")
    objects = {}
    programs, libraries = corpus()
    for key in libraries:
        objects[key] = same(a / key, b / key)
        check_paths((a / key).read_bytes(), [a, b])
    wasm = {}
    runs = 0
    for key, cases in programs.items():
        cwd, args, first = build(a, cli, key, "wasm", env)
        _, _, second = build(b, reference, key, "wasm", env)
        wasm[key] = same(first, second)
        _, _, native = build(a, cli, key, "native", env)
        for case in cases:
            for command in ([cli, "run", *args], ["node", NODE, first], [native]):
                check_case(cwd, command, case)
                if key == "examples/1.0/layout_scan":
                    check_layout(cwd, command, case)
                if key == "examples/0.18/frontend":
                    check_constant_module(cwd, command, case)
                runs += 1
    for version, _, app in SOURCE_LIBRARIES:
        require(wasm[f"sources/{version}/{app}"] == wasm[f"examples/{version}/{app}"],
                f"relocated source for {app} differs from original")
    require(wasm["upgrade/report"] == wasm["examples/0.4/report"],
            "migrated application differs from clean source")
    return {"compiler": label, "compilerSha256": digest(cli),
            "referenceSha256": digest(reference), "platform": sys.platform,
            "hostRuns": runs, "zlib": compression(a, cli, env),
            "pathChecks": {"compilers": 2, "native": len(programs) + int(sys.platform in ("darwin", "linux")),
                           "wasm": 2 * len(programs), "libraryFiles": len(objects)},
            "wasmSha256": wasm, "packageSha256": objects}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", type=Path, default=ROOT / "target/release" / ("panda" + EXE))
    parser.add_argument("--reference", type=Path, help="compiler built in an independent checkout")
    parser.add_argument("--json", action="store_true", help="print the complete digest report")
    parser.add_argument("--inventory", action="store_true", help="print the portable corpus inventory")
    args = parser.parse_args()
    if args.inventory:
        programs, libraries = corpus()
        print(json.dumps({"wasm": sorted(programs), "packages": sorted(libraries),
                          "hostRuns": 3 * sum(map(len, programs.values()))}))
        return
    with tempfile.TemporaryDirectory(prefix="panda-release-") as directory:
        result = check_release(Path(directory).resolve(), args.panda.resolve(),
                               (args.reference or args.panda).resolve())
    if args.json:
        print(json.dumps(result, sort_keys=True, indent=2))
    else:
        print(f"Panda {result['compiler']} passed {result['hostRuns']} host runs, "
              f"{result['pathChecks']['native']} native builds, "
              f"{len(result['wasmSha256'])} matching Wasm builds, "
              f"{len(result['packageSha256'])} matching package files, "
              f"zlib {result['zlib']}")


if __name__ == "__main__":
    main()
