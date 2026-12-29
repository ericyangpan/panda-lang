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
| [First positive](design/first-positive.panda) | `4`, `7`, `7` | Arrays, iteration, early exit and natural exhaustion |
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

The [report application](0.4/report/src/main.panda) passes three batches through the [normalizer](0.4/report/src/batch.panda). The [calibration package](0.4/calibration/src/sensor.panda) adds one to each nonnegative reading and reports negative input or overflow. A failed batch keeps all original values.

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
node tools/run-wasm.mjs examples/0.4/report/target/report.wasm
panda inspect Output --impact --project examples/0.4/report
```

The two packages have independent [manifests and locks](../docs/compiler/projects.md). See the [agent guide](../docs/tooling/agent-interface.md) for an example comparing a permission change against a separate copy.
