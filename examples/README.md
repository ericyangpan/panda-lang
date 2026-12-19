# Panda by Example

## 0.1 programs

Run `panda run examples/0.1/square.panda` from the repository root. The [Wasm acceptance tests](../docs/compiler/wasm-mvp.md) exercise all three programs on two hosts.

| File | Lines of output | Features |
| --- | --- | --- |
| [Square](0.1/square.panda) | `144` | Checked multiplication, `try`, `match` and the console |
| [Fibonacci](0.1/fibonacci.panda) | `0`, `1`, `55` | Recursive calls, branch results and propagation |
| [Countdown](0.1/countdown.panda) | `3`, `2`, `1` | A mutable local, `while`, checked subtraction and a fallible effectful call |

## Design examples for 0.2

| File | Expected lines | Features |
| --- | --- | --- |
| [Rectangle](design/rectangle.panda) | `12`, `48` | Construction, methods and independent values |
| [First positive](design/first-positive.panda) | `4`, `7`, `7` | Arrays, iteration, early exit and natural exhaustion |
| [Transfer](design/transfer.panda) | `0`, `1000`, `500` | Two mutable parameters, error propagation and checking both balances before writing |

Transfer operates on two local values. It has no payment or persistence interface. Each case starts with balances 1000 and 500 and prints a success flag followed by both balances.

| Recipient frozen | Amount | Expected output | Outcome |
| --- | --- | --- | --- |
| Yes | 100 | `0, 1000, 500` | Credit rejected |
| No | 100 | `1, 900, 600` | Both writes committed |
| No | 0 | `0, 1000, 500` | Invalid amount |
| No | 1001 | `0, 1000, 500` | Insufficient funds |

The [failure atomicity proposal](../docs/language/memory.md) would diagnose moving the source write before a fallible credit check.
