// Run after python3 tools/distribute.py build. The printed Markdown is
// deterministic. No timings from machine-specific process startup are used.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const exe = process.platform === "win32" ? ".exe" : "";
const compiler = resolve(process.argv[2] ?? "target/release/panda" + exe);
const host = fileURLToPath(new URL("./run-wasm.mjs", import.meta.url));
const size = Number(process.argv[3] ?? 16384);
assert(Number.isInteger(size) && size >= 8 && size <= 1048576,
  "Usage: node tools/memory-workloads.mjs [panda-path] [integer-size-8-through-1048576]");
const version = spawnSync(compiler, ["--version"], {encoding: "utf8", timeout: 10000});
if (version.error) throw version.error;
assert.equal(version.status, 0, version.stderr);
const aggregateOnly = /^panda 0\.3\./.test(version.stdout);
const steps = 8;
const edits = Array.from({length: steps}, (_, i) => ({
  at: (i * 7919 + 17) % size,
  value: (i + 1) * 19,
}));
const modes = [
  { name: "Exclusive buffer", buffer: true, history: 0 },
  { name: "Unique array", history: 0 },
  { name: "One snapshot", history: 1 },
  { name: "Eight snapshots", history: steps },
];

function program({buffer, history}) {
  const lines = [
    "fn checksum(_ items: View[Int]) -> Int",
    "  fails Overflow",
    "  mut total = 0",
    "  mut weight = 1",
    "  for item in items",
    "    try total += try (weight * item)",
    "    try weight += 1",
    "  total",
    "",
    "fn workload()",
    "  fails Bounds, Overflow",
    "  uses Console",
    "  let initial = " + (buffer ? "Buffer" : "Array") + "(" + size + ", 1)",
    "  mut current = " + (buffer ? "take " : "") + "initial",
  ];
  for (const [i, edit] of edits.entries()) {
    const keep = i < history;
    lines.push("  let state" + i + " = " + (keep ? "current" : "try checksum(current.view())"));
    lines.push("  try current.set!(" + edit.at + ", " + edit.value + ")");
  }
  for (let i = 0; i < steps; i++) {
    const state = "state" + i;
    lines.push("  do print(" + (i < history ? "try checksum(" + state + ".view())" : state) + ")");
  }
  lines.push("  do print(try checksum(current.view()))", "", "fn main()", "  uses Console", "", "  match do workload()",
    "    Ok(_) -> ()", "    Err(_) -> do print(-1)", "");
  return lines.join("\n");
}

// An independent BigInt model derives each checksum from the changed term.
function reference() {
  const cells = Array(size).fill(1n);
  let sum = BigInt(size) * BigInt(size + 1) / 2n;
  const states = [sum];
  for (const {at, value} of edits) {
    const next = BigInt(value);
    sum += BigInt(at + 1) * (next - cells[at]);
    cells[at] = next;
    states.push(sum);
  }
  return states.join("\n") + "\n";
}

function run(executable, args, expected = "", profile = false) {
  const result = spawnSync(executable, args, {encoding: "utf8", timeout: 120000});
  if (result.error) throw result.error;
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, expected, "Program output did not match the reference");
  if (profile) return JSON.parse(result.stderr);
  assert.equal(result.stderr, "");
}

const scratch = mkdtempSync(join(tmpdir(), "panda-collections-"));
const rows = [];
const expected = reference();
try {
  for (const mode of modes) {
    const src = join(scratch, "workload.panda");
    const wasm = join(scratch, "workload.wasm");
    const native = join(scratch, "workload" + exe);
    writeFileSync(src, program(mode));
    run(compiler, ["build", src, "-o", wasm]);
    run(process.execPath, [host, wasm], expected);
    run(compiler, ["build", src, "--target", "native", "-o", native]);
    run(native, [], expected);
    for (const lastUse of [true, false]) {
      const args = ["run", "--profile", "memory"];
      if (!lastUse) args.push("--no-last-use");
      const report = run(compiler, [...args, src], expected, true);
      assert.equal(report.version, 1);
      assert.equal(report.lastUse, lastUse);
      const m = report.memory;
      if (!aggregateOnly) {
        assert.ok(Array.isArray(report.sites), "Expected per-operation storage counters");
        for (const metric of ["allocations", "poolHits", "copiedBytes", "inPlaceWrites"]) {
          const sum = report.sites.reduce((total, site) => total + site[metric], 0);
          assert.equal(sum, m[metric], metric);
        }
        assert.equal(report.sites.length, 1 + steps);
        assert.ok(report.sites.every(site => site.executions === 1));
      }
      assert.equal(m.liveBlocks, 0);
      assert.equal(m.liveBytes, 0);
      assert.equal(m.releases, m.allocations + m.poolHits + m.retains);
      const copies = Math.max(mode.history, !mode.buffer && !lastUse ? 1 : 0);
      assert.equal(m.copiedBytes, 8 * size * copies);
      let words = size;
      if (m.heapBytes !== undefined) {
        if (size > 64 && size <= 131072) {
          const step = 2 ** (Math.ceil(Math.log2(size)) - 4);
          words = Math.ceil(size / step) * step;
        }
        assert.equal(m.heapBytes, (16 + 8 * words) * m.allocations);
        assert.equal(report.sites.reduce((sum, site) => sum + site.heapBytes, 0), m.heapBytes);
      }
      assert.equal(m.peakLiveBytes, 8 * words * (1 + copies));
      assert.equal(m.inPlaceWrites, steps - copies);
      rows.push([mode.name, lastUse ? "On" : "Off", m.allocations, m.poolHits, m.retains,
        m.releases, m.inPlaceWrites, m.copiedBytes, m.peakLiveBytes]);
    }
  }
} finally {
  rmSync(scratch, {recursive: true, force: true});
}

const table = rows.map((row) => "| " + row.join(" | ") + " |").join("\n");
console.log(`# Panda ${version.stdout.trim().split(" ")[1]} · Collection storage measurements

Each program starts with ${size} signed 64-bit elements set to 1. It updates eight positions and computes nine position-weighted sums. A snapshot preserves the state before a write. Each program computes the same sums, either immediately or from a retained snapshot.

| Input | Last use | Allocations | Pool hits | Retains | Releases | In-place writes | Copied bytes | Peak live bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
${table}

Each row measures the instrumented Wasm program. Allocations count new dynamic blocks. Pool hits reuse released blocks of the same physical size. Live bytes include rounded payload capacity. Copied bytes count initialized payload moved between blocks. Both exclude headers, free blocks, literal templates, Wasm page slack, compiler and host memory. In-place writes count updates to a unique block. Every run finishes with zero live blocks and bytes.

The buffer explicitly transfers ownership. The unique array has an ordinary assignment whose original binding is never read again. Disabling automatic last-use transfer preserves that extra reference until function exit. Retaining one or eight snapshots keeps the corresponding old values observable, so each first write after sharing needs an independent block.

The expected sums are ${expected.trim().split("\n").join(", ")}. The [workload generator](../../tools/memory-workloads.mjs) compares every line with a BigInt reference for both Wasm profiles, the ordinary module in Node.js and a native executable. The table measures storage operations only. It makes no throughput or native allocation claim.

## Reproduce

Run these commands from the repository root with Rust and Node.js on PATH.

\`\`\`sh
python3 tools/distribute.py build
node tools/memory-workloads.mjs target/release/panda ${size}
\`\`\``);
