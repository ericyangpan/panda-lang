# Arithmetic and overflow

## Signed integers · Implemented in 0.1

`Int` spans −9223372036854775808 through 9223372036854775807. Decimal integer literals include the sign when checking the range. An out-of-range literal is a compile error. An out-of-range **operation** produces a recoverable `Overflow`. Debug and release builds use the same rules.

Ordinary `+`, `-`, `*` and negation of an expression each have a failure boundary. Evaluate operands left to right and check each mathematical result in order. Propagate with `try` inside a function declaring `fails Overflow` or handle the result with `match`. Neither operation adds an external effect.

```panda
fn offset(x: Int, y: Int, z: Int) -> Int
  fails Overflow

  let product = try (x * y)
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

## Integer quotient and modulo · Accepted design

For nonzero `b`, `a // b` rounds the mathematical quotient toward negative infinity. The paired remainder `a % b` has the divisor's sign when nonzero. Over mathematical integers, `q = a // b` and `r = a % b` satisfy both rules below.

- `a = q * b + r`
- For positive `b`, `0 <= r < b`. For negative `b`, `b < r <= 0`.

| Inputs | Quotient | Remainder |
| --- | --- | --- |
| `5, 2` | 2 | 1 |
| `-5, 2` | −3 | 1 |
| `5, -2` | −3 | −1 |
| `-5, -2` | 2 | −1 |
| `-6, 2` | −3 | 0 |

Both operands must be `Int`. Integer `//` can fail with `DivisionByZero` or `Overflow`. Integer `%` can fail only with `DivisionByZero`. `/` adds `InexactDivision` to the quotient failures. All three have the same precedence as multiplication. A failing constant expression is a compile error.

The [cross-target suite](../../tests/cli.rs) checks signed operands and the two ends of the integer range against a wider mathematical reference. See the [testing guide](../tooling/testing.md) for a property distinguishing floor division from truncation.

## Exact division · Accepted design

**Exact by default. Approximate by choice.** For two `Int` operands, `/` has success type `Int`. A nonzero remainder gives a recoverable failure. The operation never silently discards a remainder or promotes the operands to `Float` or `Decimal`. Select `//` for the floor quotient. A later use of the result cannot change the operation selected.

When either operand is `Decimal` and the other is `Decimal` or `Int`, use decimal arithmetic. Division succeeds only when the exact quotient fits the [decimal value domain](types.md#decimals). Explicit rounded division takes the requested scale and rounding mode as part of that operation. Rounding an already failed exact division cannot recover the quotient.

Check zero divisors, quotient overflow where a quotient is requested, and exactness in that order. Compute `Int.min % -1` directly as zero. Preserve recoverable failures before executing any backend operation that could trap.

| Expression | Outcome |
| --- | --- |
| `6 / 2`, `5 / 2` | Integer 3, then `InexactDivision` because the quotient is fractional |
| `Int.min / -1` and `Int.min // -1` | `Overflow` |
| `1 / 0`, `1 // 0`, `1 % 0` | `DivisionByZero` |
| `5d / 2`, `1d / 3` | Exact `2.5d`, then `InexactDivision` because the decimal expansion never terminates |

## Numeric error identities

**Accepted target.** `InexactDivision` and `PrecisionLoss` are independent error types. Use `InexactDivision` when an in-range quotient cannot be represented exactly by integer or decimal division. Use `PrecisionLoss` for other in-range, inexact operations or conversions that require exactness, such as `Int(3.14d)`. Keep `DivisionByZero` and `Overflow` distinct.

```panda
errors DivisionError = DivisionByZero, Overflow, InexactDivision
errors ArithmeticError = DivisionError, PrecisionLoss
```

These [transparent sets](contracts.md#aliases) illustrate grouping. A function declaring only `fails DivisionError` cannot propagate `PrecisionLoss` from a newly added conversion. It must handle that error locally or change its public contract. A caller handling an inexact quotient can keep that recovery specific to division.

`a.divide(b, scale: 2, rounding: HalfEven)` requests a rounded quotient for a `Decimal` receiver and a `Decimal` or `Int` divisor. The label `divisor:` is optional. Both `scale:` and `rounding:` are required. The scale must be an integer literal from 0 through 34. Round once at the requested scale. `1d.divide(8, scale: 2, rounding: HalfEven)` gives `0.12d` and `3d.divide(8, scale: 2, rounding: HalfEven)` gives `0.38d`.

A zero divisor gives `DivisionByZero` and an out-of-range rounded value gives `Overflow`. A positive scale can still yield `InexactDivision` if the rounded value needs more than 34 significant digits. A scale of zero rules out this last case.

The [independent reference check](../../tools/check-numbers.py) compares the embedded runner, Node and native output against Python reference values, including error names, ordering and trailing newlines. Each arithmetic case includes ten decimal checks using exact fractions and thirteen integer checks covering [midpoints and bounds](standard-library.md#integer-midpoints-and-bounds), [sign, parity and common factors](standard-library.md#integer-signs-parity-and-common-factors), [exact powers](standard-library.md#integer-powers), `/`, `//`, `%` and [rounded quotients](standard-library.md#rounded-integer-quotients). The reference uses Python's integer `pow` for exponents from 0 through 63. At larger exponents every base with magnitude at least 2 overflows.

Separate grids exercise `Decimal.divide` at every scale from 0 through 34 with signed divisors and values below, at and above a tie. Radix probes cover 2 through 36, including both signed limits and values just outside them. Run `python3 tools/check-numbers.py --panda target/release/panda` from the repository root. To rerun one mismatching input, append the reported `--seed`, `--cases` and `--replay` options together.

Binary64 arithmetic uses IEEE 754 operations. Floating-point division produces a value without adding a recoverable failure.

| Expression | Behavior |
| --- | --- |
| `5.0 / 2` | 2 can be typed directly as `Float`. A bound `Int` requires conversion. |
| `1.0 / 0.0`, `0.0 / 0.0` | IEEE 754 positive infinity and NaN. Finiteness is a separate check. |

See [numeric conversions](numeric-conversions.md) for operand typing and [integer refinements](refinements.md) for possible static proofs of safety.
