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

## Seeded compiler inputs

[Source mutation tests](../../tests/projects/fuzz.rs) edit complete examples, transactions, service code and benchmarks. Every fifth input changes an identifier, a type, an argument or a contract token. Other inputs contain one to five edits such as truncation, duplication, indentation changes and Unicode substitutions. The default Rust test checks the original programs and 192 variations.

```sh
PANDA_FUZZ_SEED=3983 PANDA_FUZZ_CASES=50000 cargo test --release --locked --test projects fuzz:: -- --nocapture
```

The checker verifies the diagnostic schema and UTF-8 spans. Accepted programs must pass PIL verification and native source emission, compile with and without last-use optimizations and retain identical Wasm after idempotent formatting. Mutated programs are never executed. To isolate an input, set `PANDA_FUZZ_START` to its zero-based index and `PANDA_FUZZ_CASES=1` with the same seed.

## Differential execution

[Generated inputs](../../tools/fuzz-programs.py) run through two fixed Panda programs. The [ledger](../../benchmarks/fuzz/ledger.pnd) tests updates to a map of arrays, snapshots, rollback after mutation and checked integer overflow. The [wire codec](../../benchmarks/fuzz/wire.pnd) tests nested records and collections, missing options, exact numbers, Unicode, duplicate keys and invalid syntax. A separate Python model computes the expected complete output, including the path of each decoding error.

```sh
python3 tools/fuzz-programs.py --panda target/release/panda --seed 70439 --cases 8192
```

Each case runs in a native executable, the Node Wasm host and the embedded host with last-use optimization both on and off. The embedded memory reports must account for all allocations, pool hits, copied bytes and in-place writes by site, with no remaining live storage. The script checks 128 cases per batch. Use `--start N --cases 1` to isolate a case or keep the batch size to reproduce interactions between inputs. Use the same Python version for exact replay.
