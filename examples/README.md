# Panda by Example

## 0.1 programs

Run `panda run examples/0.1/square.panda` from the repository root. The [Wasm acceptance tests](../docs/compiler/wasm-mvp.md) exercise all three programs on two hosts.

| File | Lines of output | Features |
| --- | --- | --- |
| [Square](0.1/square.panda) | `144` | Checked multiplication, `try`, `match` and the console |
| [Fibonacci](0.1/fibonacci.panda) | `0`, `1`, `55` | Recursive calls, branch results and propagation |
| [Countdown](0.1/countdown.panda) | `3`, `2`, `1` | A mutable local, `while`, checked subtraction and a fallible effectful call |

## 0.2 programs

Run `panda run examples/0.2/readings.panda` to see how a caller can process a batch after individual failures. The [contract specification](../docs/compiler/contracts.md) describes the supported syntax.

| File | Expected lines | Features |
| --- | --- | --- |
| [Rectangle](design/rectangle.panda) | `12`, `48` | Construction, methods and independent values |
| [First positive](design/first_positive.panda) | `4`, `7`, `7` | Arrays, iteration, early exit and natural exhaustion |
| [Transfer](design/transfer.panda) | `0`, `1000`, `500` | Two mutable parameters, error propagation and checking both balances before writing |
| [Readings](0.2/readings.panda) | `42`, `-1`, `-2`, `1` | A stored result, two error types and a console effect alias |

Readings adds 1 to each nonnegative input. The reporter prints −1 for a negative reading and −2 for overflow. Neither error prevents the next reading from being processed.

### Transfer

Transfer operates on two local values. It has no payment or persistence interface. The standard cases start with balances 1000 and 500. Each case prints a success flag followed by both balances.

| Recipient frozen | Amount | Expected output | Outcome |
| --- | --- | --- | --- |
| Yes | 100 | `0, 1000, 500` | Credit rejected |
| No | 100 | `1, 900, 600` | Both writes committed |
| No | 0 | `0, 1000, 500` | Invalid amount |
| No | 1001 | `0, 1000, 500` | Insufficient funds |

The [CLI tests](../tests/cli.rs) also exercise a negative amount, a transfer of the full balance and credit overflow with the recipient at `Int.max`. They distinguish the four errors by matching the error value and verify both balances on each path.

Ordinary record updates commit on success. [Failure atomicity](../docs/compiler/ownership.md) also covers exclusive buffers, which are modified in place.

## 0.3 programs

| File | Expected lines | Features |
| --- | --- | --- |
| [Exclusive](0.3/exclusive.panda) | `1`, `-1`, `0`, `42`, `0` | One successful write, one failed write, then ownership transfer into an array |
| [Views](0.3/views.panda) | `3`, `5`, `-1`, `4` | A read-only subrange, an out-of-bounds range and a write after the last borrow |

```sh
panda run --profile memory examples/0.3/exclusive.panda
panda build examples/0.3/views.panda --target native -o target/views
./target/views
```

The profiler writes its [storage counters](../docs/compiler/memory-report.md) to standard error. The executable prints one integer per line.
## 0.4 projects

The [report application](0.4/report/src/main.panda) passes three batches through the [normalizer](0.4/report/src/batch/batch.panda). The [calibration package](0.4/calibration/src/sensor/sensor.panda) adds one to each nonnegative reading and reports negative input or overflow. A failed batch keeps all original values.

| Input | Lines printed | Outcome |
| --- | --- | --- |
| `[41, 0]` | `42`, `1` | Both updates commit |
| `[7, Int.max]` | `-2`, `7`, `9223372036854775807` | Overflow on the second reading preserves the first input |
| `[-5]` | `-1`, `-5` | Negative input is reported separately |

```sh
panda test examples/0.4/calibration --locked
panda verify examples/0.4/report
panda run examples/0.4/report --locked
panda build examples/0.4/report --locked
node tools/run-wasm.mjs examples/0.4/report/target/wasm/report.wasm
panda inspect Output --impact --project examples/0.4/report
```

The two packages have independent [manifests and locks](../docs/compiler/projects.md). See the [agent guide](../docs/tooling/agent-interface.md) for an example comparing a permission change against a separate copy.

## 0.5 programs

The [log checker](0.5/log_check/src/main.panda) reads UTF-8 input and prints one line. Run `printf '前缀 ERROR 后缀\n' | panda run examples/0.5/log_check --locked` to see `发现错误`. Ordinary input produces `正常`. Invalid input produces `输入错误`. The [acceptance matrix](../docs/compiler/first-programs.md#acceptance-matrix) covers the embedded runner, independent Node host and native binary.

## 0.6 projects

The [bank library](0.6/bank/src/accounts/account.panda) declares `Account` and its factory. A [sibling file](0.6/bank/src/accounts/credit.panda) changes the private balance. The [summary module](0.6/bank/src/summary/statement.panda) reads the balance through a `pkg` method. A separate [statement application](0.6/statement/src/application.panda) has access to the public factory and statement data.

```sh
panda verify examples/0.6/bank
panda verify examples/0.6/statement
panda run examples/0.6/statement --locked
```

The application prints `小熊猫`, `0`, `120` and `CNY` on separate lines. The opening snapshot retains its initial balance. The currency comes from a constant field default.

## 0.7 programs

The [word counter](0.7/word_count/src/main.panda) splits UTF-8 input at Unicode white space, dropping empty pieces. Case, punctuation and the original spelling of Unicode characters are significant. The first line gives the number of distinct words. Each key and its count follow on separate lines, in first occurrence order.

| Input | Output lines |
| --- | --- |
| Empty or whitespace only | `0` |
| `red blue red` | `2`, `red`, `2`, `blue`, `1` |
| `熊猫　🐼 熊猫 café café` | `4`, `熊猫`, `2`, `🐼`, `1`, `café`, `1`, `café`, `1` |
| Invalid UTF-8 | Empty output, `InputError` on standard error, unsuccessful exit |

```sh
panda verify examples/0.7/word_count
printf 'red blue red\n' | panda run examples/0.7/word_count --locked
```

The [checked calculator](0.7/calculator/src/main.panda) reads one expression from standard input. Separate two signed base-ten integers and the operator with whitespace. The parser accumulates the signed value one digit at a time so the entire `Int` range is usable. The calculator emits one result on success. On failure it exits unsuccessfully, with an empty standard output and the failure name on standard error. User-defined failures include their package and type. For example, `1 ^ 2` reports `calculator.ExpressionError.UnknownOperator`.

```sh
panda verify examples/0.7/calculator
printf '5 decimal 2\n' | panda run examples/0.7/calculator --locked
```

| Input | Result or failure |
| --- | --- |
| `+3 + -4`, `2 - -3`, `123 * 456` | `-1`, `5`, `56088` |
| `6 / -2`, `5 / 2` | `-3`, `InexactDivision` |
| `-5 // 2`, `5 % -2` | `-3`, `-1` |
| `5 decimal 2`, `1 decimal 3` | `2.5`, `InexactDivision` |
| `1 round2 8`, `3 round2 8` | `0.12`, `0.38` with ties to even |
| `9223372036854775807 + 1`, `5 / 0` | `Overflow`, `DivisionByZero` |
| `1+2`, `a + 2`, `1 ^ 2` | `ExpectedExpression`, `InvalidInteger`, `UnknownOperator` |

See the [CLI input matrix](../tests/console.rs) and [rational reference](../tools/check-numbers.py).

## 0.8 programs

The [mock checkout](0.8/mock_payment/src/main.panda) calls an explicitly selected `Payment` implementation. Running it without a transport returns `std.net.NetworkError`. The local response prints `receipt` and never contacts a service.

```sh
panda verify examples/0.8/mock_payment
panda inspect main --project examples/0.8/mock_payment --json
panda run examples/0.8/mock_payment --locked --mock-network receipt
```

The [configuration reader](0.8/config/src/main.panda) uses a generic source. Its test runs against memory. Its entry reads the [sample file](0.8/config/config.json), checks the port and prints `{"host":"local","port":8080,"enabled":true}`. Omitting `--allow-read` returns `std.fs.FileError`.

```sh
panda verify examples/0.8/config
(cd examples/0.8/config && panda run --locked --allow-read config.json)
```

## Native compression

The [locked zlib program](0.9/compression/src/main.panda) prints `10` followed by the UTF-8 bytes of `Panda 🐼`, one per line. It uses the [system zlib adapter](../docs/compiler/module-interfaces.md#native-zlib) on macOS and Linux. Run from the repository root.

```sh
panda check examples/0.9/compression --locked
panda inspect main --project examples/0.9/compression --json --locked
panda build examples/0.9/compression --locked --target native -o target/compression
target/compression
```

## Source generation

The [generator](0.9/features/generate.panda) decodes [one declared JSON input](0.9/features/options.json) and emits a [predicate](0.9/features/src/generated.panda). A second invocation with the same inputs reports `changed: false`. The application prints `logging enabled`. Run these commands from the repository root.

```sh
panda pkg generate examples/0.9/features --input options.json --json
panda verify examples/0.9/features
panda run examples/0.9/features --locked
```

## 0.11 collections

Run `panda run examples/0.11/orders.panda` to traverse nested records and typed arrays. The [order index](0.11/order_index.panda) groups them by customer and calculates exact totals. The [exchange example](0.11/exchange.panda) extracts and replaces a nested array. `panda run --profile memory examples/0.11/exchange.panda` reports the copied bytes separately from program output.

## 0.12 orders

The [orders tool](0.12/orders/src/main.panda) accepts UTF-8 JSON on standard input or reads a named file. See the [call examples and expected report](../docs/language/standard-library.md#processing-orders).

## 0.14 networking and SQLite

The [HTTP client](0.14/fetch/src/main.panda) reads a JSON response from an explicitly granted URL. The [frequency counter](0.14/frequencies/src/main.panda) passes a batch of input to a [SQLite adapter](../docs/compiler/foreign-bindings.md#sqlite-example) with an explicit native grant.

## 0.15 word service

Run `panda serve examples/0.15/word_service --locked --listen 127.0.0.1:8080` and send requests to the [local HTTP service](../docs/language/concurrency.md#request-handling). Each request gets a separate instance.

## 0.17 line filter

The [line filter](0.17/find_lines/src/main.panda) searches UTF-8 standard input for a literal pattern. The first argument is always the pattern, even if it starts with a dash. An empty pattern matches every line. Each output line ends with LF.

```sh
printf 'info ready\nERROR 熊猫\n' | panda run examples/0.17/find_lines --locked -- error --ignore-case --line-number
printf 'a\nb\nc\n' | panda run examples/0.17/find_lines --locked -- b --invert --count
```

The first command prints `2:ERROR 熊猫`. The second prints `2`. The [query](0.17/find_lines/src/query.panda) folds only ASCII letters with `--ignore-case`. `--invert` selects nonmatching lines. Use either `--line-number` for one-based input positions or `--count` for a single total. Invalid options fail before input is read. [Input limits](../docs/language/standard-library.md#line-input) apply per line. A numbered line including the prefix must fit the 16 MiB text limit. Any lines printed before a failure remain visible.

## 0.17 tail and the ring library

The [tail application](0.17/tail/src/main.panda) retains the most recent lines on standard input and prints them at EOF. Its optional argument is a positive limit. The default is ten. Input records can exceed the total size of memory retained by the window.

```sh
panda verify examples/0.17/ring
panda verify examples/0.17/tail
printf 'a\nb\n熊猫\n' | panda run examples/0.17/tail --locked -- 2
panda inspect 'Ring.push!' --project examples/0.17/ring --json
```

The output is `b` followed by `熊猫`. The application imports a [generic record](0.17/ring/src/ring.panda) from a separate package. `Ring.create` reserves its array once. `push!` returns the displaced value when the window is full. Lookup by age and insertion into a unique window take constant time for fixed-width elements. Holding an older snapshot can force a copy on the next write. Use [source packaging](../docs/compiler/projects.md#source-packages) to move both packages together.

## 0.18 Panda front end

The [front end](0.18/frontend/src/main.panda) reads UTF-8 source from standard input. The default mode emits a JSON object per token. Each record includes its kind and half-open byte range in the original input. Run from the repository root.

```sh
panda verify examples/0.18/frontend
panda run examples/0.18/frontend --locked < examples/0.18/frontend/src/main.panda
printf 'const answer = base * 2\nconst base = 10 + 22 // 2\n' | panda run examples/0.18/frontend --locked -- constants
```

The final command prints these declarations in source order.

```jsonl
{"name":"answer","value":42,"start":6,"end":12}
{"name":"base","value":21,"start":30,"end":34}
```

The `wasm` mode exports each constant as an immutable i64 global. It requires permission to create the named file. Existing files are preserved. Node can load the output directly.

```sh
work=$(mktemp -d)
printf 'const answer = 6 * 7\n' | panda run examples/0.18/frontend --locked --allow-create "$work/answer.wasm" -- wasm "$work/answer.wasm"
node -e 'const m = new WebAssembly.Module(require("node:fs").readFileSync(process.argv[1])); console.log(new WebAssembly.Instance(m).exports.answer.value)' "$work/answer.wasm"
```

Node prints `42n`. Both [constant modes](../docs/compiler/bootstrap.md#panda-front-end) accept integer expressions and forward references. An invalid module produces a single diagnostic record and fails with `frontend.SourceError.InvalidSource`. For `const n = 10 / 3` the record is `{"kind":"inexact_division","start":13,"end":14}`.

Provide source paths after `constants` or the Wasm output path to read multiple files as one constant module. The first file below uses a name defined in the second. Each input needs its own read grant.

```sh
cd examples/0.18/frontend
work=$(mktemp -d)
panda run . --locked --allow-read inputs/answer.panda --allow-read inputs/base.panda \
  --allow-create "$work/values.wasm" -- wasm "$work/values.wasm" inputs/answer.panda inputs/base.panda
node -e "const m = new WebAssembly.Module(require('fs').readFileSync(process.argv[1])); console.log(new WebAssembly.Instance(m).exports.answer.value)" "$work/values.wasm"
```

The export is `42n`. Use `-- constants inputs/answer.panda inputs/base.panda` with the same read grants to print each resolved binding with its source file.

## 0.19 Stock report

The [stock report](0.19/stock_report/src/main.panda) reads a JSON array of product codes from standard input. `collections.frequencies` counts each code once per scan. `math.maximum(quantities.values())` finds the largest count without copying the values. The report preserves the order in which products were first scanned.

```sh
panda verify examples/0.19/stock_report
panda run examples/0.19/stock_report --locked < examples/0.19/stock_report/scans.json
```

The [six scans](0.19/stock_report/scans.json) produce one line.

```json
{"quantities":{"B-2":3,"茶":2,"A-1":1},"total":6,"maximum":3}
```

An empty array gives `total` zero and `maximum` null. The property test checks the sum against the number of scans and each quantity against a separate linear count.

## 0.20 Dispatch

The [dispatch planner](0.20/dispatch/src/main.panda) reads a JSON batch from standard input. `waiting` maps delivery IDs to recipients. Each entry in `requests` gives an `id` and a zero-based insertion `index`. An index equal to the current schedule length appends a delivery.

```sh
panda verify examples/0.20/dispatch
panda run examples/0.20/dispatch --locked < examples/0.20/dispatch/requests.json
```

In the [sample batch](0.20/dispatch/requests.json), B requests index 2 when the schedule has only one delivery. The failed insertion rolls back the removal of B from the waiting list. A second request for A fails because A is already scheduled. Undoing the last booking returns D to the end of the waiting list.

```json
{"schedule":[{"id":"C","recipient":"Café"},{"id":"A","recipient":"书店"}],"waiting":{"B":"Market","D":"花店"},"rejected":[{"id":"B","index":2,"reason":"index out of range"},{"id":"A","index":1,"reason":"not waiting"}]}
```

The planner checks the ID before the index. Rejections stay in request order. Only successful bookings add an index to the undo stack. `undo` reverses up to that many bookings, newest first, and stops when the stack is empty. A negative count fails with `dispatch.BatchError.NegativeUndo`.

## 0.22 Photo album changes

The [album tool](0.22/reconcile/src/main.panda) reads one JSON object from standard input. The `before` and `after` arrays contain file paths. For a first import, supply just `after`. A missing or null `before` becomes an empty list through `value_or([])`.

```sh
panda verify examples/0.22/reconcile
panda run examples/0.22/reconcile --locked < examples/0.22/reconcile/photos.json
```

The [sample album](0.22/reconcile/photos.json) loses two photos and gains two. Each new photo gets a title from `path.stem`, which strips the directory and the final extension.

```json
{"removed":["山/雪.jpg","old.png"],"added":[{"file":"海/月光.v2.jpg","title":"月光.v2"},{"file":"Café.png","title":"Café"}]}
```

`collections.symmetric_difference` compares exact path strings and skips duplicates. Removals follow the order of first appearance in `before`, additions in `after`. The tool never opens the files. Empty lists produce `{"removed":[],"added":[]}`. Empty standard input fails with `std.json.DecodeError at $`.

## 0.23 Latency report

The [latency report](0.23/latency/src/main.panda) reads one JSON object from standard input. Supply request durations in `samples_ms` and the thresholds to check in `limits_ms`. Both arrays contain nonnegative integers in milliseconds.

```sh
panda verify examples/0.23/latency
panda run examples/0.23/latency --locked < examples/0.23/latency/samples.json
```

Of the [six requests](0.23/latency/samples.json), one finished in under 100 ms and two took exactly 100 ms. Three met a limit of **at most** 100 ms. The report lists the limits in input order.

```json
{"total":6,"median_ms":105,"ranks":[{"limit_ms":125,"below":5,"equal":0,"above":1},{"limit_ms":100,"below":1,"equal":2,"above":3}]}
```

The program sorts the samples once. For each limit, `collections.lower_bound` counts faster requests and `collections.upper_bound` counts those at or below the limit. Their difference gives the number of ties. For an even sample count, `math.midpoint` rounds the mean of the two middle values down to a whole millisecond. Here, 100 and 111 give 105.

An empty sample array produces `"median_ms":null` and zero counts for every limit. A negative duration fails with `latency.BatchError.NegativeSample`. A negative limit fails with `latency.BatchError.NegativeLimit`. Neither failure prints a partial report.

## 1.0 layout scanner

The [scanner](1.0/layout_scan/src/layout/scan.panda) reads [Panda source](1.0/layout_scan/input.panda) and emits the layout tokens that delimit lines and blocks. The [entry](1.0/layout_scan/src/main.panda) needs permission to read one file and create another. Run from the repository root on a volume with hard links.

```sh
panda verify examples/1.0/layout_scan
sample="$PWD/examples/1.0/layout_scan"
work=$(mktemp -d)
cp "$sample/input.panda" "$work/"
(cd "$work" && panda run "$sample" --locked --allow-read input.panda --allow-create layout.bin)
python3 -c 'import pathlib,struct,sys; print(list(struct.iter_unpack("<BII", pathlib.Path(sys.argv[1]).read_bytes())))' "$work/layout.bin"
```

The supplied input produces ten 9-byte records. Each holds a tag, then two little-endian unsigned 32-bit offsets. Tags 0 through 3 mean end of file, indent, dedent and newline. The first record is `(3, 9, 9)` and the final record is `(0, 134, 134)`. Reusing the same output name raises `std.fs.FileError` and preserves the prior bytes. See [the compiler comparison](../docs/compiler/bootstrap.md#layout-scanner) for scope and limits.

## CSV to JSON

The [converter](csv_to_json/README.md) reads a complete CSV document from standard input. By default it produces an array of rows. With `--header`, it takes keys from the first row and checks every following row against that header. The [sample](csv_to_json/orders.csv) includes a comma and a line break inside quoted fields.

```sh
panda verify examples/csv_to_json
panda run examples/csv_to_json --locked -- --header < examples/csv_to_json/orders.csv
```

## Streaming log summary

The [log summary](log_summary/src/main.panda) reads one JSON object per UTF-8 line and prints a single report at EOF. It counts exact `level` strings in first-seen order. `timed` counts events with a duration, including zero. `total_ms` sums those durations.

```sh
panda verify examples/log_summary
panda run examples/log_summary --locked < examples/log_summary/events.jsonl
```

The [four events](log_summary/events.jsonl) produce this report.

```json
{"accepted":4,"rejected":0,"timed":3,"total_ms":18,"by_level":{"INFO":2,"警告":1,"ERROR":1}}
```

Each event requires a nonblank `level` of at most 64 UTF-8 bytes. Optional fields are `service`, `timestamp` and `message` (strings) and `duration_ms` (a nonnegative `Int`). Omitted and null optional fields are equivalent. Blank lines, malformed JSON, unknown or duplicate keys and schema violations count as bad records.

By default a bad record stops the run. Pass `-- --skip-invalid` after `--locked` to count up to 1,000 bad records as `rejected` and continue. Both modes stop on more than 256 distinct levels, integer overflow or an [input error](../docs/language/standard-library.md#line-input), including invalid UTF-8 and lines over 16 MiB. An unsuccessful run exits with status 1 and prints no partial report.

Run `python3 tools/check-log-summary.py --panda target/release/panda` to compare all three hosts against Python and check embedded Wasm memory use on a stream larger than 16 MiB.

## macOS desktop application

[DeepSeek Chat](macos/deepseek/README.md) loads a single HTTPS site with the experimental [WebView SDK](../sdk/macos/README.md). The [Panda entry](macos/deepseek/src/main.panda) declares a window and opts in to external browser links. The native AppKit host embeds WebKit and delegates site policy to the compiled Panda program. The application protocol can be tested offline on all three Panda execution hosts.
