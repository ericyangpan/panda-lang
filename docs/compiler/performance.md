# Performance and reliability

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
