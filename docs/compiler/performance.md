# Performance and reliability

## Streaming input

`python3 tools/check-stream.py --panda target/release/panda` runs the [line filter](../../examples/README.md#017-line-filter) on all three hosts. A pipe stays open while the caller waits for each response, including a line over 512 KiB. The check also filters a varied set of UTF-8 lines repeated twenty times, with LF and CRLF terminators and a final unterminated record. The full input exceeds the 16 MiB limit for whole-stream reads.

The profiled Wasm run must finish with no live blocks. Repetition of that same distribution of line sizes must leave `heapBytes` and `peakLiveBytes` unchanged. These figures count guest storage as defined by the [memory report](memory-report.md). They exclude host memory, code and static data. Different line sizes or retaining previous lines can require more storage.

The same test feeds the long stream through [tail](../../examples/README.md#017-tail-and-the-ring-library). Its 128-line window uses a generic record from a separate package. The test requires one in-place write per line, zero collection copies, the exact final lines and no live blocks at exit.

The Wasm [literal search](../../src/wasm/search.rs) compares short patterns directly and uses two-way matching for longer patterns. Its worst-case time is linear in the combined byte length. It requires constant auxiliary space. [Reference cases](../../tests/console.rs) include all pairs over a two-symbol Unicode alphabet up to seven characters and repeated prefixes. A [worker test](../../tests/workers.rs) searches 128 KiB of repeated text for a 1 KiB pattern within the normal fuel limit.

## Cross-language measurements

[`tools/benchmark.py`](../../tools/benchmark.py) compares one workload implemented in [Panda](../../benchmarks/runtime/workload.pnd), [Rust](../../benchmarks/runtime/rust/src/main.rs), [Go](../../benchmarks/runtime/workload.go) and [TypeScript](../../benchmarks/runtime/workload.mts). It needs Python 3.9+, a release compiler, Rust and Cargo, Go and Node with `--experimental-strip-types`. Use `--panda-only` to omit the three reference programs. The Rust reference uses its own lockfile. The Go build uses the standard library with module downloads disabled.

```sh
cargo build --release --locked
python3 tools/benchmark.py --panda target/release/panda --scale 16 --samples 7 > target/runtime.json
```

Each result is the wall time for a fresh process from launch through exit, including input, computation and output capture. The report keeps the raw nanoseconds, median and nearest-rank p95. A fixed seed interleaves runners. One warmup per runner and scenario is excluded by default. The process model measures a command-line application with a warm filesystem cache. A small sample's p95 often equals its maximum.

`pandaNative` runs a compiled executable. `pandaWasmNode` runs the prebuilt Wasm module with the independent Node host. `pandaRun` includes compilation and embedded execution. `typescript` includes Node's type stripping. Native compilation uses Rust optimization level 2 for both Panda and the checked Rust reference. All implementations receive the same UTF-8 input and must match a separately computed Python result byte for byte on every run. An incorrect result or a nonzero exit fails the comparison.

| Scenario | Per scale unit | Work |
| --- | ---: | --- |
| `startup` | One process | Read empty input and print zero |
| `cpu` | 500,000 iterations | Modular multiplication with intermediate results below 2⁵³ |
| `collections` | 4,096 rows | Grow a record array, retain a snapshot, mutate one row and aggregate the original into 257 keys |
| `sort` | 2,048 integers | Decode JSON, perform a stable sort and compute a position-weighted checksum |
| `text` | 1,024 lines | Split mixed-script words and weight their UTF-8 byte lengths by position |
| `json` | 512 records | Decode and encode a typed array with Unicode, escapes, signed counts and Boolean fields |

Available scales are 1, 4 and 16. Rust and Go explicitly clone the record vector for the snapshot. TypeScript slices its array and replaces a whole element. Panda uses value semantics. The programs have equivalent results on the corpus and different validation and allocation strategies. The TypeScript and Go decoders do not implement Panda's full error contract. Process timings include runtime initialization and cannot establish a universal language speed ratio.

The report includes tool versions, executable and Wasm sizes, compiler and artifact digests, check and build durations, input and output sizes and the expected output digest. An untimed `panda run --profile memory` pass records [guest storage counters](memory-report.md) and rejects retained managed blocks. Those counters exclude host allocations and do not measure process RSS. CI compares outputs and storage invariants and imposes no timing thresholds.

## Seeded compiler inputs

[Source mutation tests](../../tests/projects/fuzz.rs) edit complete examples, transactions, service code and benchmarks. Every fifth input changes an identifier, a type, an argument or a contract token. Other inputs contain one to five edits such as truncation, duplication, indentation changes and Unicode substitutions. The default Rust test checks the original programs and 192 variations.

```sh
PANDA_FUZZ_SEED=3983 PANDA_FUZZ_CASES=50000 cargo test --release --locked --test projects fuzz:: -- --nocapture
```

The checker verifies the diagnostic schema and UTF-8 spans. Accepted programs must pass PIL verification and native source emission, compile with and without last-use optimizations and retain identical Wasm after idempotent formatting. Mutated programs are never executed. To isolate an input, set `PANDA_FUZZ_START` to its zero-based index and `PANDA_FUZZ_CASES=1` with the same seed.

## Differential execution

[Generated inputs](../../tools/fuzz-programs.py) run through three fixed Panda programs. The [ledger](../../benchmarks/fuzz/ledger.pnd) tests updates to a map of arrays, snapshots, rollback after mutation and checked integer overflow. The [wire codec](../../benchmarks/fuzz/wire.pnd) tests nested records and collections, missing options, exact numbers, Unicode, duplicate keys and invalid syntax. The [ordering test](../../benchmarks/fuzz/ordering.pnd) reads a checked slice, edits a buffer and sorts records with duplicate keys. It checks the selected value, success flag, stable order, nested fields and original snapshot. A separate Python model computes the expected complete output, including the path of each decoding error.

```sh
python3 tools/fuzz-programs.py --panda target/release/panda --seed 70439 --cases 8192
```

Each case runs in a native executable, the Node Wasm host and the embedded host with last-use optimization both on and off. The embedded memory reports must account for all allocations, pool hits, copied bytes and in-place writes by site, with no remaining live storage. The script checks 128 cases per batch. Use `--start N --cases 1` to isolate a case or keep the batch size to reproduce interactions between inputs. Use the same Python version for exact replay.

## Multi-package projects

[The workspace check](../../tools/check-workspace.py) generates an application with a shared generic library and a grid of packages. Every lane calls the previous level and its neighbor. A package uses sibling files, a private function, a package-visible module, public record methods and a shared array implementation. The application encodes the final readings as JSON.

```sh
python3 tools/check-workspace.py --panda target/release/panda --width 24 --levels 10
```

This configuration has 242 packages and 967 source files. It checks every host against a separate arithmetic model, counts shared packages once in the lock and traces transitive callers through the entry point. A body edit invalidates the lock. A signature edit must produce bounded diagnostics and a partial API diff that reaches `main`. Failed builds preserve both the previous Wasm file and the lock. A copy exported with `pkg pack --source` must rebuild byte-identical Wasm and a working native executable after the original workspace moves away.

The default is 50 packages. CI exercises 14 packages on each OS and 50 under a limit of 256 open file descriptors on Linux. The output is staged privately and published as a single directory. While publishing, Panda retains shared directory locks for inputs on supported filesystems. Larger graphs may need a higher per-process file descriptor limit. The report includes per-command wall times in milliseconds and output checksums.
