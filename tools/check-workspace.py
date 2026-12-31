"""Generate a connected multi-package application. Verify sources, edits and all hosts."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode())


def package(directory, name, deps, sources):
    manifest = f'[package]\nname = "{name}"\nversion = "0.1.0"\n'
    if deps:
        manifest += "\n[dependencies]\n"
    for dep in sorted(set(deps)):
        manifest += f'{dep} = {{ path = "../{dep}", version = "^0.1" }}\n'
    write(directory / name / "Panda.toml", manifest)
    for file, content in sources.items():
        write(directory / name / "src" / file, content)


def station(level, lane):
    return f"station{level:02d}_{lane:03d}"


def weight(level, lane):
    return 1 + (17 * level + 53 * lane) % 97


def expected(width, levels, base):
    rows = []
    for lane in range(width):
        values = [base, base]
        for level in range(levels):
            values.append(weight(level, lane))
            if level:
                values.append(weight(level - 1, (lane + 1) % width))
        rows.append({"id": (levels - 1) * width + lane, "total": sum(values)})
    return (json.dumps(rows, separators=(",", ":")) + "\n").encode()


def generate(directory, width, levels):
    package(directory, "signals", [], {
        "model.panda": """use std.json

pub type Reading
  pub init
  pub id: Int
  pub total: Int

extend Reading as json.Encodable
  derive
""",
        "methods.panda": """extend Reading
  pub fn adjusted(by: Int) -> Reading
    fails Overflow

    Reading(id: @id, total: try (@total + by))
""",
        "pairs.panda": """pub fn pair[T](_ first: T, _ second: T) -> Array[T]
  [first, second]

pub fn select[T](_ items: Array[T], at: Int) -> T
  fails Bounds

  try items.get(at).require(Bounds)
""",
        "baseline.panda": "pub fn baseline() -> Int => 7\n",
    })
    for level in range(levels):
        for lane in range(width):
            name = station(level, lane)
            identifier = level * width + lane
            deps = ["signals"]
            if level:
                left = station(level - 1, lane)
                right = station(level - 1, (lane + 1) % width)
                deps.extend([left, right])
                imports = f"use {left}.read_{left}\nuse {right}.bias_{right}"
                data = f"let sample = try read_{left}()\n  let values = pair(sample.total, bias_{right}())"
            else:
                imports = "use signals.baseline"
                data = "let values = pair(baseline(), baseline())"
            package(directory, name, deps, {
                "read.panda": f"""use signals.Reading
use signals.pair
use policy.local_bias
{imports}

pub fn read_{name}() -> Reading
  fails Bounds, Overflow

  {data}
  let point = Reading(id: {identifier}, total: try combine(values))
  try point.adjusted(by: local_bias())
""",
                "sum.panda": """use signals.select

fn combine(_ values: Array[Int]) -> Int
  fails Bounds, Overflow

  let left = try select(values, at: 0)
  let right = try select(values, at: 1)
  try (left + right)
""",
                "bias.panda": f"""use policy.local_bias

pub fn bias_{name}() -> Int => local_bias()
""",
                "policy/local.panda": f"pkg fn local_bias() -> Int => {weight(level, lane)}\n",
            })
    top = [station(levels - 1, lane) for lane in range(width)]
    imports = "".join(f"use {name}.read_{name}\n" for name in top)
    calls = "".join(f"  readings.append!(try read_{name}())\n" for name in top)
    package(directory, "report", [*top, "signals"], {
        "readings.panda": f"""use signals.Reading
{imports}
fn latest() -> Array[Reading]
  fails Bounds, Overflow

  mut readings: Array[Reading] = []
{calls}  readings
""",
        "main.panda": """use std.json

fn main()
  fails Bounds, Overflow, json.EncodeError
  uses Console

  do print(try json.encode(try latest()))
""",
        "tests.panda": f"""fn test_all_lanes()
  match latest()
    Ok(readings) -> assert(readings.length() == {width})
    Err(_) -> assert(false)
""",
    })
    return directory / "report"


def exercise(args, root):
    original = root / "workspace"
    app = generate(original, args.width, args.levels)
    sources = list(original.rglob("*.panda"))
    total = args.width * args.levels + 2
    result = {"width": args.width, "levels": args.levels, "packages": total,
              "sources": len(sources),
              "lines": sum(len(path.read_bytes().splitlines()) for path in sources)}
    panda = args.panda.resolve()
    timings = {}

    def run(key, command, fail=False, cwd=app):
        start = time.perf_counter_ns()
        out = subprocess.run(command, cwd=cwd, capture_output=True, timeout=300)
        timings[key] = round((time.perf_counter_ns() - start) / 1e6, 2)
        if out.returncode != int(fail):
            raise AssertionError(f"{key} {command}: {out.returncode}\n{out.stderr[:1500]!r}\n{out.stdout[:1500]!r}")
        return out

    def cli(key, *params, **options):
        return run(key, [panda, *params], **options).stdout

    def require(condition, message):
        if not condition:
            raise AssertionError(message)

    def check_lock():
        data = (app / "Panda.lock").read_bytes()
        require(data.count(b"[[package]]") == total, "a shared dependency should appear once")
        return data

    before = expected(args.width, args.levels, 7)
    cli("resolve", "pkg", "lock")
    initial_lock = check_lock()
    cli("fullCheck", "check", "--locked")
    cli("verify", "verify")
    cli("buildWasm", "build", "--locked", "-o", "report.wasm")
    wasm = app / "report.wasm"
    original_bytes = wasm.read_bytes()
    require(cli("run", "run", "--locked") == before, "embedded run differs")
    node = ["node", ROOT / "tools/run-wasm.mjs", wasm]
    require(run("node", node).stdout == before, "Node run differs")
    query = ["inspect", "signals.baseline", "--impact", "--json"]
    impact = json.loads(cli("impact", *query, "--locked"))
    affected = {entry["from"] for entry in impact["affected"]}
    require(impact["checked"] and "report.main" in affected and len(affected) >= total,
            f"incomplete dependency impact: {sorted(affected)[:8]}")
    result["affected"] = len(affected)
    portable = root / "portable"
    cli("export", "pkg", "pack", "--source", "-o", portable)
    require((portable / "Panda.lock").read_bytes() == initial_lock, "relocation changed lock")
    changed = original / "signals/src/baseline.panda"
    write(changed, "pub fn baseline() -> Int => 19\n")
    cli("rejectStale", "build", "--locked", "-o", "report.wasm", fail=True)
    require(wasm.read_bytes() == original_bytes and check_lock() == initial_lock,
            "a rejected build modified a prior output")
    cli("relock", "pkg", "lock")
    second_lock = check_lock()
    require(second_lock != initial_lock, "source changes must invalidate a dependent lock")
    cli("recheckAfterEdit", "check", "--locked")
    cli("rebuildAfterEdit", "build", "--locked", "-o", "report.wasm")
    updated = wasm.read_bytes()
    require(original_bytes != updated, "a transitive edit should change the module")
    require(run("updatedNode", node).stdout == expected(args.width, args.levels, 19),
            "wrong result after edit")
    write(changed, "pub fn baseline(raw: Int) -> Int => raw\n")
    rejected = json.loads(cli("brokenCheck", "check", "--json", fail=True))
    require(0 < len(rejected["diagnostics"]) <= 32, "expected bounded caller diagnostics")
    difference = json.loads(cli("contractDiff", "diff", portable, "--json"))
    require(not difference["checked"] and any(
        c["name"] == "signals.baseline" and "report.main" in c["affected"]
        for c in difference["changes"]), "missing transitive impact in a partial diff")
    cli("rejectInvalid", "build", "-o", "report.wasm", fail=True)
    require(wasm.read_bytes() == updated and check_lock() == second_lock,
            "a failed compile published a changed lock or artifact")
    original.rename(root / "offline")
    cli("relocatedVerify", "verify", cwd=portable)
    cli("relocatedBuild", "build", "--locked", "-o", "report.wasm", cwd=portable)
    require((portable / "report.wasm").read_bytes() == original_bytes, "Wasm changed on relocation")
    native = root / ("report" + EXE)
    cli("nativeBuild", "build", "--locked", "--target", "native", "-o", native, cwd=portable)
    require(run("native", [native], cwd=portable).stdout == before, "native run differs")
    result.update(diagnostics=len(rejected["diagnostics"]),
                  wasmBytes=len(original_bytes), wasmSha256=sha256(original_bytes).hexdigest(),
                  nativeBytes=native.stat().st_size, milliseconds=timings)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", required=True, type=Path)
    parser.add_argument("--width", type=int, default=8)
    parser.add_argument("--levels", type=int, default=6)
    args = parser.parse_args()
    if not (2 <= args.width <= 64 and 1 <= args.levels <= 24):
        parser.error("expected width 2..64 and levels 1..24")
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(exercise(args, Path(tmp)), indent=2))


if __name__ == "__main__":
    main()
