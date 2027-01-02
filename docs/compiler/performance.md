# Performance and reliability

## Streaming input

`python3 tools/check-stream.py --panda target/release/panda` runs the [line filter](../../examples/README.md#017-line-filter) on all three hosts. A pipe stays open while the caller waits for each response, including a line over 512 KiB. The check also filters a varied set of UTF-8 lines repeated twenty times, with LF and CRLF terminators and a final unterminated record. The full input exceeds the 16 MiB limit for whole-stream reads.

The hosts use up to 64 KiB of explicit output buffering for redirected streams. Before an input refill, the host flushes pending replies even if it has already read part of the next line. The stream check covers this case, switching to a whole-stream read, and the order of output and failure diagnostics. On Unix, a pseudo-terminal must receive both an integer and a UTF-8 prompt before the program is allowed to reach its first input read.

The profiled Wasm run must finish with no live blocks. Repetition of that same distribution of line sizes must leave `heapBytes` and `peakLiveBytes` unchanged. These figures count guest storage as defined by the [memory report](memory-report.md). They exclude host memory, code and static data. Different line sizes or retaining previous lines can require more storage.

The same test feeds the long stream through [tail](../../examples/README.md#017-tail-and-the-ring-library). Its 128-line window uses a generic record from a separate package. The test requires one in-place write per line, zero collection copies, the exact final lines and no live blocks at exit.

The Wasm [literal search](../../src/wasm/search.rs) compares short patterns directly and uses two-way matching for longer patterns. Its worst-case time is linear in the combined byte length. It requires constant auxiliary space. [Reference cases](../../tests/console.rs) include all pairs over a two-symbol Unicode alphabet up to seven characters and repeated prefixes. A [worker test](../../tests/workers.rs) searches 128 KiB of repeated text for a 1 KiB pattern within the normal fuel limit.

## Integer map keys

The [map library](../../sdk/std/map.panda) probes a power-of-two index and stores entries in insertion order. Both backends mix the complete integer before choosing a slot, so a shared alignment such as a 4 KiB page boundary does not force every key to start probing at the same position. Collisions still require key comparisons.

The [offset workload](../../tests/fixtures/key_spacing.panda) inserts 4,096 entries and reads them back in iteration order. The [worker check](../../tests/workers.rs) uses eight spacings, including consecutive integers, page offsets, high bits and negative values. The required weighted sum is 11,453,245,440 in each case under the ordinary per-worker budget. The [three-host check](../../tests/console.rs) also covers 4,096 writes to a single key.

## Cross-language measurements

[`tools/benchmark.py`](../../tools/benchmark.py) compares one workload implemented in [Panda](../../benchmarks/runtime/workload.panda), [Rust](../../benchmarks/runtime/rust/src/main.rs), [Go](../../benchmarks/runtime/workload.go) and [TypeScript](../../benchmarks/runtime/workload.mts). It needs Python 3.9+, a release compiler, [native build tools](../tooling/installation.md#native-build-requirements) and Node. The three reference programs also need Rust and Cargo, Go and Node with `--experimental-strip-types`. Use `--panda-only` to omit those programs. The Rust reference uses its own lockfile. The Go build uses the standard library with module downloads disabled.

```sh
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
python3 tools/benchmark.py --panda target/release/panda --scale 16 --samples 7 > target/runtime.json
```

Each result is the wall time for a fresh process from launch through exit, including input, computation and output capture. The report keeps the raw nanoseconds, median and nearest-rank p95. A fixed seed interleaves runners. One warmup per runner and scenario is excluded by default. The process model measures a command-line application with a warm filesystem cache. A small sample's p95 often equals its maximum.

`pandaNative` runs a compiled executable. `pandaWasmNode` runs the prebuilt Wasm module with the independent Node host. `pandaRun` includes compilation and embedded execution. `typescript` includes Node's type stripping. The Panda native build uses the default [balanced optimization mode](../tooling/cli.md#native-optimization). The checked Rust reference uses Rust optimization level 2. All implementations receive the same UTF-8 input and must match a separately computed Python result byte for byte on every run. An incorrect result or a nonzero exit fails the comparison.

| Scenario | Per scale unit | Work |
| --- | ---: | --- |
| `startup` | One process | Read empty input and print zero |
| `cpu` | 500,000 iterations | Modular multiplication with intermediate results below 2⁵³ |
| `collections` | 4,096 rows | Grow a record array, retain a snapshot, mutate one row and aggregate the original into 257 keys |
| `sort` | 2,048 integers | Decode JSON, perform a stable sort and compute a position-weighted checksum |
| `text` | 1,024 lines | Split mixed-script words and weight their UTF-8 byte lengths by position |
| `json` | 512 records | Decode and encode a typed array with Unicode, escapes, signed counts and Boolean fields |
| `jsonDecode` | 512 records | Decode the same array and sum each UTF-8 city length, signed count and Boolean flag |
| `jsonDecodeShuffled` | 512 records | Decode the same values with per-record field permutations, compact separators and ASCII escapes for non-ASCII characters |
| `jsonEncode` | 512 records | Construct the typed records from a row count and encode them to the same compact JSON |
| `jsonIntegers` | 1,024 integers | Decode a signed array once and encode it repeatedly, including values at both ends of the JavaScript safe integer range. |
| `jsonGroups` | 512 records | Decode and encode 128 named groups, each with an array of four typed records |
| `jsonLongText` | 32 records | Decode and encode long UTF-8 strings spanning several scripts and emoji |
| `jsonLongTextDecode` | 32 records | Decode the long UTF-8 array and checksum all fields on every iteration |
| `jsonLongTextEncode` | 32 records | Decode the long UTF-8 array once and encode it on every iteration |
| `jsonEscapes` | 32 records | Decode and encode strings with dense quotes, backslashes, whitespace and control escapes |
| `jsonEscapesDecode` | 32 records | Decode the densely escaped array and checksum all fields on every iteration |
| `jsonEscapesEncode` | 32 records | Decode the densely escaped array once and encode it on every iteration |

The `jsonIntegers` input starts with zero, −1, 1 and ±(2⁵³ − 1). The remaining values sample signed ranges with one through fifteen decimal digits. The final JSON array must match the compact input byte for byte. When the iteration count exceeds one, the program also reports the total bytes from the earlier encodings. The time includes the initial decode.

`jsonGroups` uses escaped Unicode object keys in ascending order. Panda keeps insertion order, Rust uses a `BTreeMap`, Go sorts map keys while encoding and TypeScript preserves the order of these non-index names. The result must include every nested field in compact UTF-8.

`--json-only` selects startup, four round trips and eight split cases. `--baseline <compiler>` builds the same source with a second Panda compiler and interleaves its native executable with the other runners. Both compiler digests are recorded. The following command runs ten iterations per sample for each split case.

```sh
python3 tools/benchmark.py --panda target/release/panda --json-only --scale 16 --json-iterations 10 --warmups 3 --samples 17
```

`json`, `jsonGroups`, `jsonLongText` and `jsonEscapes` each perform one round trip regardless of `--json-iterations`. For `jsonLongText` and `jsonEscapes`, the round trip and both split cases use identical input bytes. The `stdinSha256` values in the report identify matching inputs.

Each split decoder reads stdin once, materializes fresh records on every iteration and sums the UTF-8 city lengths, signed counts and Boolean flags across all iterations. `jsonEncode` constructs one array from a row count. The other split encoders decode their array once from stdin. For N iterations, each encoder prints the total UTF-8 bytes of the first N − 1 encodings when N exceeds one, then prints the final compact JSON once. The Python oracle checks the totals and exact output bytes.

Timings include process startup, I/O, checksums and setup, including any initial decode. Divide a split timing by the scenario's `iterations` to obtain amortized time per batch.

Available scales are 1, 4 and 16. Rust and Go explicitly clone the record vector for the snapshot. TypeScript slices its array and replaces a whole element. Panda uses value semantics. The programs have equivalent results on the corpus and different validation and allocation strategies. The TypeScript and Go decoders do not implement Panda's full error contract. Process timings include runtime initialization and cannot establish a universal language speed ratio.

The report includes tool versions, executable and Wasm sizes, compiler and artifact digests, check and build durations, and the sizes and digests of the input and expected output. An untimed `panda run --profile memory` pass records [guest storage counters](memory-report.md) and rejects retained managed blocks. Those counters exclude host allocations and do not measure process RSS. The full Linux suite compares outputs and storage invariants and imposes no timing thresholds.

### Native JSON

The [LLVM emitter](llvm.md) uses the checked Panda codecs and the [precompiled JSON interface](../../sdk/bridge/support/codec.rs). The application and embedded host share the same token validation, scalar conversions and error paths. GUI entries that need only a subset of object decoding can use a [compact implementation](../../sdk/llvm/json.c).

#### Rust reference translation

The [reference generator](../../src/native/codec.rs) recognizes the two checked standard wrappers. The compiler records each requested [derivation](../language/derivation.md) separately and verifies the types of literal defaults in PIL. A [reader](../../src/native/json_decode.rs) builds the typed result in one traversal. A [writer](../../src/native/json_encode.rs) appends to one bounded string. Both use [the same token conversions and limits](../../src/json.rs) as the embedded host.

The reference writer formats each `Int` in a 20-byte stack buffer. It converts the unsigned magnitude in groups of four digits so `Int.min` fits with its sign. The [integer width tests](../../tests/console/json_sdk.rs) check decimal boundaries and count closing delimiters against the 16 MiB limit.

The reference writer and embedded Wasm host share a [UTF-8 scanner](../../src/json.rs). After an initial eight-byte word, long strings use blocks of 32 bytes. The scanner stops at quotes, backslashes and ASCII control bytes. The writer copies ordinary spans directly, then checks the remaining wire budget before writing each two-byte or six-byte escape. The length limit counts the encoded bytes, including the surrounding quotes.

The entire reachable type graph must qualify in the requested direction. Eligible types are JSON scalars, arrays, options, string-keyed maps and explicitly derived records. The reader accepts reordered and escaped keys. A missing field can use a checked constant or become `None`. The enclosing operation keeps its checked implementation when the graph includes a manual codec or a domain. A nested standard call may still qualify independently.

For `Map[String, V]` the reader inserts one typed key and value at a time using the specialized [Panda setter](../../sdk/std/map.panda). A repeated key leaves the key count unchanged and triggers normal diagnostic handling. The writer reads both dense columns in insertion order. A member name consumes no JSON value or nesting step. [PIL checks](../../src/pil.rs) verify the columns, setter signature and library identity before native lowering.

On a failed direct operation the checked implementation runs on the original input. This preserves whole-document validation, error precedence and paths. Invalid inputs can take longer because the direct attempt has already inspected part of the document.

### Wasm JSON

Wasm uses the [collection codecs](../../sdk/std/json.panda) and host operations. The [Node adapter](../../tools/json.mjs) writes UTF-8 text into the allocated guest destination. [Wasm lowering](../../src/wasm/json.rs) combines up to 16 wire fragments per allocation, checking each original byte limit in evaluation order. A failed field releases pending fragments. Boolean tokens use static storage. Read-only host operations can borrow unchanged strings for the duration of a synchronous call.

The [worker regression test](../../tests/workers.rs) decodes and encodes 3,072 [orders](../../tests/fixtures/orders_json.panda) with three line items per order in a single invocation. The test uses the standard 25 million fuel budget. Fuel consumption depends on the document shape and code executed. The 1 MiB message limit alone cannot predict whether a particular request will fit.

### 0.18.1 string handling on macOS arm64

The [wire codec](../../src/json.rs) scans eight bytes at a time for quotes, backslashes and control bytes. It stops at the first matching byte and handles the short tail without reading past the input. Encoding checks escape expansion against the remaining byte budget. Decoding validates each four-digit Unicode escape and its surrogate pairing. The native target and the embedded Wasm host use this code. Node has a separate implementation.

These medians use 17 measured launches after three warmups per scenario, with `--json-iterations 10`, `--scale 16` and `--baseline` pointing to 0.18.0 at `95ab699`. The compiler at `28ae658` and the baseline used the same workload and inputs. The machine was an Apple M4 Max with macOS 27.2.1, rustc 1.100.1, `serde_json` 1.0.157, Go 1.26.1 and Node 24.22.3. All figures are **milliseconds per process**, including startup and I/O.

| Work | 0.18.0 native | 0.18.1 native | Rust | Go | 0.18.1 Wasm on Node | 0.18.1 `panda run` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Startup | 2.83 | 2.89 | 2.86 | 3.21 | 26.38 | 7.85 |
| Array round trip | 5.45 | 5.27 | 5.47 | 9.00 | 92.00 | 34.72 |
| Grouped round trip | 6.46 | 6.28 | 6.36 | 10.12 | 104.07 | 49.20 |
| Long UTF-8 round trip | 27.39 | 23.33 | 25.58 | 39.25 | 210.47 | 58.79 |
| Dense escape round trip | 23.43 | 18.03 | 19.36 | 25.73 | 101.48 | 33.39 |
| Decode ten times | 9.49 | 9.40 | 10.91 | 33.28 | 359.56 | 164.66 |
| Decode shuffled ten times | 11.62 | 11.45 | 11.59 | 37.70 | 356.01 | 166.13 |
| Encode ten times | 6.02 | 5.60 | 6.24 | 9.48 | 202.33 | 113.49 |

The two string scenarios each contain 512 records. Native medians fell by 15% on 4,352,947 bytes of long UTF-8 and 23% on 2,780,083 bytes of dense escapes. The other scenarios contain 8,192 records per batch. These observations apply to the measured input shapes, versions and host. Small differences are sensitive to machine load.

### 0.18 typed JSON on macOS arm64

The measurements below use the JSON command above with `--baseline` pointing to Panda 0.17.0 at `99f1606`. Panda 0.18.0 at `68bf905` and the baseline compiled the same workload. Each row reports median **milliseconds per process** across 17 launches after three warmups on an Apple M4 Max with macOS 27.2.1, rustc 1.100.1, `serde_json` 1.0.157, Go 1.26.1 and Node 24.22.3.

| Work | 0.17 native | 0.18 native | Rust | Go | 0.18 Wasm on Node | 0.18 `panda run` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Startup | 2.66 | 2.69 | 2.72 | 2.97 | 26.33 | 7.28 |
| Array round trip | 5.54 | 5.43 | 5.38 | 9.06 | 94.34 | 35.21 |
| Grouped round trip | 9.86 | 6.90 | 6.65 | 10.13 | 104.45 | 52.51 |
| Decode ten times | 9.80 | 9.71 | 10.55 | 35.22 | 357.56 | 163.17 |
| Decode shuffled ten times | 11.95 | 12.04 | 11.93 | 36.85 | 352.27 | 165.46 |
| Encode ten times | 5.80 | 5.73 | 6.04 | 8.50 | 202.90 | 112.89 |

Every batch includes 8,192 records. The grouped case contains 2,048 Unicode keys and consumes 470,609 input bytes. It emits 433,742 bytes including the final newline. Its native median fell by 30%. The figures describe successful typed inputs and include launch costs. Small differences between languages are sensitive to scheduling and machine load.

### 0.17 typed records on macOS arm64

The table gives median elapsed milliseconds per **process** on an Apple M4 Max with macOS 27.2.1, rustc 1.100.1, `serde_json` 1.0.157, Go 1.26.1 (`encoding/json`) and Node 24.22.3. Both Panda compilers report 0.17.0. The baseline is revision `157669f`. All runners use the same 0.17 workload. Each batch contains 8,192 records with `String`, `Int` and `Bool` fields. The ordered input is 435,788 bytes. The shuffled input is 411,217 bytes. The encoded array is 386,637 bytes before the final newline.

| Operation | Baseline native | Panda native | Rust | Go | Panda Wasm on Node | `panda run` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Startup | 2.77 | 2.97 | 3.02 | 3.47 | 27.98 | 7.29 |
| Decode and encode once | 15.84 | 6.52 | 6.35 | 9.95 | 124.47 | 48.62 |
| Decode once | 9.97 | 5.90 | 5.70 | 8.83 | 71.80 | 27.05 |
| Decode shuffled once | 10.75 | 6.04 | 5.78 | 9.22 | 71.47 | 27.14 |
| Encode once | 8.87 | 4.29 | 3.79 | 4.68 | 84.69 | 31.65 |
| Decode ten times | 53.21 | 10.48 | 11.06 | 35.57 | 373.27 | 181.05 |
| Decode shuffled ten times | 59.65 | 12.91 | 12.40 | 39.20 | 370.84 | 183.48 |
| Encode ten times | 57.75 | 6.40 | 6.68 | 9.45 | 445.49 | 221.40 |

Single-batch rows use two warmups and 13 measured launches. Repeated rows use three warmups and 17 measured launches. Each repeated row includes ten batches in one process, with one input read or one array construction. No startup estimate is subtracted. The native workload executable measured 795,768 bytes with direct codecs and 793,672 bytes with the baseline compiler. These results apply to this schema and machine. They do not measure malformed input, arbitrary JSON trees, maps or application service latency.

### Baseline comparison with 0.16

The following wall times are medians in milliseconds at scale 16 on one macOS arm64 host. Each scenario had one warmup and seven measured launches per runner. The tools were rustc 1.100.1, Go 1.26.1 and Node 24.22.3. The first column of results uses the 0.16.0 compiler on the same machine in a separate run. The 0.17.0 columns use the six-scenario workload at `157669f`. See [native JSON](#native-json) for the expanded workload and direct codecs.

| Scenario | 0.16 native | 0.17 native | 0.17 Wasm on Node | 0.17 `panda run` | Rust | Go | TypeScript |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Startup | 3.29 | 2.97 | 27.79 | 7.90 | 3.05 | 3.38 | 52.15 |
| 8,000,000 modular steps | 26.99 | 26.21 | 75.95 | 475.24 | 28.72 | 23.60 | 241.02 |
| 65,536 collection rows | 4.42 | 3.45 | 29.95 | 44.57 | 4.00 | 4.71 | 60.11 |
| 32,768 sorted integers | 10.56 | 7.40 | 46.28 | 124.51 | 4.81 | 11.96 | 56.58 |
| 16,384 lines of text | 9.63 | 7.36 | 33.74 | 38.03 | 5.88 | 8.89 | 58.75 |
| 8,192 JSON records | 24.31 | 16.55 | 133.76 | 47.36 | 5.77 | 9.32 | 56.12 |

The shortest timings are close to process startup. The embedded interpreter spent considerably more time on the arithmetic loop than either compiled target. These observations describe this workload and host only.

In the guest memory reports, sorting retained three handles in 0.17, down from 1,391,713 in 0.16. Peak active capacity stayed at 524,288 bytes. The [sort implementation](../../sdk/std/collections.panda) reads borrowed views and writes exclusive buffers. [Direct word iteration](memory-report.md) reduced the text case's peak active capacity from 2,031,640 to 655,376 bytes, including the input. All six scenarios ended with zero live blocks.

The collection scenario recorded 12 guest retains with [read-only parameters](ownership.md#storage-and-measurement), compared with 592,908 in the same workload before the calling convention changed. Both runs copied 2,105,152 bytes and reached 2,115,584 peak live bytes. The reference counts measure a separate cost from copying and wall time.

The Wasm artifact for the combined workload measured 32,520 bytes in 0.17 and 40,328 bytes in 0.16. The native executable grew from 774,872 to 776,408 bytes. Three builds of each target gave median compile times of 30.7 ms for Wasm and 810.3 ms for native in 0.17, compared with 25.5 ms and 677.5 ms in 0.16.

## Seeded compiler inputs

[Source mutation tests](../../tests/projects/fuzz.rs) edit complete examples, transactions, service code and benchmarks. Every fifth input changes an identifier, a type, an argument or a contract token. Other inputs contain one to five edits such as truncation, duplication, indentation changes and Unicode substitutions. The default Rust test checks the original programs and 192 variations.

```sh
PANDA_FUZZ_SEED=3983 PANDA_FUZZ_CASES=50000 cargo test --release --locked --test projects fuzz:: -- --nocapture
```

The checker verifies the diagnostic schema and UTF-8 spans. Accepted programs must pass PIL verification, compile with and without last-use optimizations and retain identical Wasm after idempotent formatting. The `rustc --emit=metadata` check covers type and ownership errors in the compiler's Rust reference translation. Accepted inputs also build through the [direct LLVM backend](llvm.md) and host linker. The tests never execute mutated programs. To isolate an input, set `PANDA_FUZZ_START` to its zero-based index and `PANDA_FUZZ_CASES=1` with the same seed.

## Differential execution

[Generated inputs](../../tools/fuzz-programs.py) run through fixed Panda programs. The [ledger](../../benchmarks/fuzz/ledger.panda) tests updates to a map of arrays, snapshots, rollback after mutation and checked integer overflow. The [wire codec](../../benchmarks/fuzz/wire.panda) tests nested records and collections, missing options, exact numbers, Unicode, duplicate keys and invalid syntax. The [ordering test](../../benchmarks/fuzz/ordering.panda) reads a checked slice, edits a buffer and sorts records with duplicate keys. It checks the selected value, success flag, stable order, both insertion bounds, first minimum and maximum positions, nested fields and the original snapshot. Python stably sorts the concatenated inputs to check the merge of two independently sorted runs.

The [quote test](../../benchmarks/fuzz/quotes.panda) compares untyped validation and typed decoding of nested offers. Python parses numbers with `Decimal` and retains duplicate members. The reference checks the first failing path, distinguishes wire errors from type errors and compares successful encodings byte for byte. Cases include signed 64-bit bounds, decimal precision and scale, defaults, nullable quotes, repeated names and the nesting limit.

The [bounds test](../../benchmarks/fuzz/bounds.panda) compares binary searches on sorted integers with counts taken before sorting. It checks whether keys are unique, the first appearance order of repeated keys and signed midpoints using Python integers. Inputs include pairs whose sum exceeds the signed 64-bit range.

The [standard library test](../../benchmarks/fuzz/stdlib.panda) counts integer frequencies and checks the insertion order of map keys and values before and after replacements and growth. For the input and both value snapshots, it checks membership, occurrence counts, the first matching index, ordering, extrema, sums and products. The Python model checks each arithmetic step against the signed 64-bit range, including cases where cancellation or a later zero would hide an earlier overflow.

The [arithmetic test](../../benchmarks/fuzz/arithmetic.panda) checks extrema, signed midpoints, clamping, absolute values, signs, parity, common divisors, common multiples and powers against Python integers. Python fractions provide exact references for ceilings and ties-to-even rounding of signed quotients. The test checks each failure category for negative exponents and distinguishes an exact negative power of two at the signed minimum from positive overflow. Square roots use exact integer squares and negative inputs.

The [calendar test](../../benchmarks/fuzz/calendar.panda) splits random signed millisecond values into UTC days and Gregorian dates and checks both reconstructions. The Python model shifts dates by whole 400-year periods to fit `datetime` and computes day shifts with unbounded integers. Test inputs include both sides of each instant's representable shift limits.

The [numeric parsing test](../../benchmarks/fuzz/parsing.panda) compares `text.parse_decimal` and `text.parse_float` with Python `Decimal` and `float`. It also checks the nonempty ASCII digit predicate on the same tokens. Inputs include invalid tokens, fixed-point limits, signed zero, binary64 rounding boundaries, and mantissas long enough to offset a large exponent.

The [collection edits test](../../benchmarks/fuzz/mutations.panda) pairs map replacement or removal with array insertion, indexed removal or a pop. It checks the returned values and retains snapshots until the sequence ends. An invalid index or a cancelled edit rolls back both collections. Every fourth case also removes and reinserts a key in a cluster of colliding keys, drains both collections and reuses them.

The [text test](../../benchmarks/fuzz/text.panda) checks blank and ASCII predicates, trimming at either or both ends, ASCII case conversion, line splitting, prefix and suffix matching and removal, ordering and repetition. It also counts, splits and replaces nonoverlapping literal matches and checks `replace_first` and `replace_last` on overlapping matches. The Python model uses Unicode `White_Space` explicitly and measures the 16 MiB repetition limit in UTF-8 bytes. An empty pattern preserves the input for `remove_prefix` and `remove_suffix` and yields JSON `null` for `count`, `split` and all three replacement functions. A negative count or oversized result yields `null` for `repeat`.

The [path test](../../benchmarks/fuzz/paths.panda) checks file names, parents, stems, extensions, name edits, joins and absolute prefixes against a lexical Python model. Python isolates the drive or UNC root and uses `posixpath.normpath` to reduce dot components. Inputs include drive-relative paths, repeated and mixed separators, dot files, combining marks and NUL. A rejected operation yields JSON `null`.

The [set operations test](../../benchmarks/fuzz/sets.panda) checks first-occurrence order for union, intersection, difference and symmetric difference on string arrays. It compares `subset?` and `disjoint?` with Python set operations. Inputs include empty arrays, repeated and colliding keys, and composed and decomposed spellings of the same character. The program retains the original left array, replaces its first element when present and appends the right array. It checks both snapshots for the right array as a prefix and suffix and for the last index of a selected string. Python also checks the edited array's frequencies in insertion order.

The [reordering test](../../benchmarks/fuzz/reorder.panda) checks that invalid and same-position swaps neither detach nor write array storage. It pairs swaps and reversals with `get_or_insert!` and `merge!` on maps of optional arrays. Each step retains the array and the map’s ordered keys and values. A failed swap or cancellation rolls back both collections.

The [rotation test](../../benchmarks/fuzz/rotate.panda) rotates strings by signed distances, saves checked slices in an ordered map and cancels selected edits. It checks that a whole turn performs no writes. Positional reads distinguish missing entries, stored `None` and empty slices.

Run `python3 tools/check-collection-limits.py --panda target/release/panda` for the [large collection cases](../../benchmarks/large_collections). The script runs Node Wasm and native executables one at a time and needs several GiB of free memory. It checks the 8,388,609th distinct map insertion against a retained snapshot. It also checks slicing, sorting, stable merging and symmetric difference with results longer than the 16,777,216-element initial construction limit. The JSON map case checks the root value count and compares escaped key sizes with complete object sizes at the 16 MiB wire limit.

The [bucket edits](../../benchmarks/fuzz/buckets.panda) check key order, nested array snapshots and rollback of a removed map entry. The [byte views](../../benchmarks/fuzz/byte_views.panda) distinguish invalid slices from valid slices with an absent index and compare every edit with a Python byte array.

The [transfer test](../../benchmarks/fuzz/transfer.panda) compares each step with a Python stack and a history of ordinary array values. It exercises growth, empty and nonempty pops, checked truncation, clearing, and transfer of popped buffers into ordinary arrays. Each saved snapshot must survive later changes and cancelled writes.

The [collection shrinking test](../../benchmarks/fuzz/shrink.panda) combines `Array.truncate!`, `Array.clear!` and `Map.clear!` with appends and repeated keys. It retains both collections after each step, checks rollback after a bounds failure or cancellation and verifies insertion order after reuse. Lookups on the previous and current maps use `some?`, `none?` and `value_or` to distinguish absent keys, stored `None` values and empty arrays. Direct truncation checks verify that invalid and unchanged lengths cause no allocations, copies or writes.

Python computes the complete expected output for each program, including the path of each decoding error.

```sh
python3 tools/fuzz-programs.py --panda target/release/panda --seed 70439 --cases 8192
```

Each case runs in a native executable, the Node Wasm host and the embedded host with last-use optimization both on and off. The embedded memory reports must account for all allocations, pool hits, copied bytes and in-place writes by site, with no remaining live storage. The script checks 128 cases per batch. Use `--start N --cases 1` to isolate a case or keep the batch size to reproduce interactions between inputs. Use the same Python version and seed for exact replay. The optional `--program` flag selects one program.

```sh
python3 tools/fuzz-programs.py --panda target/release/panda --program stdlib --seed 70439 --start 3 --cases 1
python3 tools/fuzz-programs.py --panda target/release/panda --program mutations --seed 70439 --start 0 --cases 1
python3 tools/fuzz-programs.py --panda target/release/panda --program text --seed 70439 --cases 1024
python3 tools/fuzz-programs.py --panda target/release/panda --program paths --seed 70439 --cases 1024
python3 tools/fuzz-programs.py --panda target/release/panda --program sets --seed 70439 --start 3 --cases 1
python3 tools/fuzz-programs.py --panda target/release/panda --program reorder --seed 70439 --start 3 --cases 1
python3 tools/fuzz-programs.py --panda target/release/panda --program bounds --seed 70439 --cases 1024
python3 tools/fuzz-programs.py --panda target/release/panda --program rotate --seed 70439 --cases 1024
python3 tools/fuzz-programs.py --panda target/release/panda --program shrink --seed 70439 --start 3 --cases 1
```

## Multi-package projects

[The workspace check](../../tools/check-workspace.py) generates an application with a shared generic library and a grid of packages. Every lane calls the previous level and its neighbor. A package uses sibling files, a private function, a package-visible module, public record methods and a shared array implementation. The application encodes the final readings as JSON.

```sh
python3 tools/check-workspace.py --panda target/release/panda --width 24 --levels 10
```

This configuration has 242 packages and 967 source files. It checks every host against a separate arithmetic model, counts shared packages once in the lock and traces transitive callers through the entry point. A body edit invalidates the lock. A signature edit must produce bounded diagnostics and a partial API diff that reaches `main`. Failed builds preserve both the previous Wasm file and the lock. A copy exported with `pkg pack --source` must rebuild byte-identical Wasm and a working native executable after the original workspace moves away.

The default is 50 packages. The full platform suites exercise 14 packages on each OS and 50 under a limit of 256 open file descriptors on Linux. The output is staged privately and published as a single directory. While publishing, Panda retains shared directory locks for inputs on supported filesystems. Larger graphs may need a higher per-process file descriptor limit. The report includes per-command wall times in milliseconds and output checksums.
