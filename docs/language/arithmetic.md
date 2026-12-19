# Arithmetic and overflow

## Signed integers · Implemented in 0.1

`Int` spans −9223372036854775808 through 9223372036854775807. Decimal integer literals include the sign when checking the range. An out-of-range literal is a compile error. An out-of-range **operation** produces a recoverable `Overflow`. Debug and release builds use the same rules.

Ordinary `+`, `-`, `*` and negation of an expression each have a failure boundary. Evaluate operands left to right and check each mathematical result in order. Propagate with `try` inside a function declaring `fails Overflow` or handle the result with `match`. Neither operation adds an external effect.

```panda
fn offset(x: Int, y: Int, z: Int) -> Int
  fails Overflow

  product = try (x * y)
  try (product + z)
```

`try (x * y + z)` leaves the multiplication unhandled. The same rule applies when a function replaces the multiplication. In `try (try (Int.max + 1) - 1)` the addition fails even though the mathematical expression would fit after subtraction. Optimizations must preserve the first failure. Inlining and known-safe callers cannot remove a public function's contract.

`try counter -= step` reads the local, evaluates the step, checks the subtraction and writes only on success. Explicit wrapping, saturation and wider arithmetic require separate APIs. Generic addition must reflect the chosen implementation's failure contract.

### WebAssembly

The [Wasm numeric instructions](https://webassembly.github.io/spec/core/exec/numerics.html) retain low bits for ordinary integer products. The backend detects signed overflow and returns a status. Its internal multiplication check handles divisors zero and −1 separately to avoid a Wasm division trap. A Panda failure can be matched even when the input is constant. Host traps remain runtime errors.

| Test | Outcome |
| --- | --- |
| [Square](../../examples/0.1/square.panda) of 3037000499 | 9223372030926249001 |
| Square of 3037000500 | `Overflow` |
| `Int.max + 1`, `Int.min - 1`, `-Int.min` | `Overflow` |
| `Int.min * 0` | 0 |
| `Int.min * -1` or `-1 * Int.min` | `Overflow` |

The square example prints −1 in its error arm because a successful square cannot be negative. This marker belongs to the program.

## Division and remainder · Draft

The following candidates assume signed 64-bit integers and binary64 floats. Check zero divisors, quotient overflow and exactness in that order. The truncating quotient and remainder satisfy `a = q * b + r` over mathematical integers. The remainder has the dividend's sign when nonzero. Compute `Int.min % -1` directly as zero.

| Expression | Proposed behavior |
| --- | --- |
| `6 / 2`, `5 / 2` | Integer 3, then `InexactDivision` |
| `5 // 2`, `-5 // 2`, `-5 % 2` | 2, −2 and −1 |
| `Int.min / -1` and `Int.min // -1` | `Overflow` |
| `1 / 0`, `1 // 0`, `1 % 0` | `DivisionByZero` |
| `5d / 2`, `1d / 3` | `2.5d`, then `InexactDivision` unless precision and rounding are explicit |
| `5.0 / 2` | 2 can be typed directly as `Float`. A bound `Int` requires conversion. |
| `1.0 / 0.0`, `0.0 / 0.0` | IEEE 754 positive infinity and NaN. Finiteness is a separate check. |

The spelling of `//` and choice of rounding direction remain open. Another candidate forbids integer `/` and requires the author to select an integer quotient, a decimal operation or a floating-point operation. Neither design silently discards a remainder. A backend must check trapping operands before executing signed division.

See [numeric conversions](numeric-conversions.md) for operand typing and [integer refinements](refinements.md) for possible static proofs of safety.
