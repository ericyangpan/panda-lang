# Numeric conversions

Numeric constructors accept an ordinary `value` parameter. For example, `Decimal(2)` and `Decimal(value: 2)` have the same meaning. An explicit rounding policy always uses the label `rounding:`.

## Accepted rules

1. An implicit conversion must preserve every value of the source type exactly.
2. An integer literal can take a contextual type that represents it exactly.
3. Unsuffixed fractional literals select `Float`. A `d` suffix selects `Decimal`.
4. `Int` may implicitly convert to `Decimal`.
5. No implicit conversion exists between `Float` and `Decimal`.
6. Potentially failing exact conversions declare `fails` and can propagate with `try`.
7. A permitted loss of precision requires explicit rounding intent.

The [128-bit Decimal](types.md#decimals) exactly covers −9223372036854775808 through 9223372036854775807 at scale zero.

## Typed values

An implicit conversion must be total and exact. No runtime check, rounding, truncation, saturation or wrapping may be hidden in it. Optimizer knowledge of the current value cannot affect legality.

| Source | Target | Implicit | Reason |
| --- | --- | --- | --- |
| Int | Decimal | Yes | Required domain coverage |
| Int | Float | No | Some signed 64-bit integers have no exact binary64 value |
| Float | Int | No | Fractional, out-of-range or nonfinite values |
| Decimal | Int | No | Fractional or out-of-range values |
| Decimal | Float | No | `0.1d` has no exact finite binary representation |
| Float | Decimal | No | Exact expansion can exceed capacity. Nonfinite inputs need a policy. |

## Compatibility and literals

Identical types need no conversion. `Int` and `Decimal` can share `Decimal`. Identical printed strings cannot establish compatibility between decimal and binary floats. Implicit conversion uses no multi-step search.

- Bindings, by-value arguments, returns, branch joins, arithmetic and comparisons share compatibility rules. Each operator specifies its result and failures separately.
- Mutable and borrowed storage must satisfy the required storage type. A `mut Int` cannot be wrapped as `mut Decimal` and written back. The same restriction applies to mutable collections.
- Compound assignment must also check write-back. For `n: Int`, `n += 0.5d` is invalid.
- Reject mixed comparisons lacking a lossless common type. A dedicated exact comparison API is an option.

Keep an unsuffixed integer literal exact until its unambiguous target is known. The default is `Int`. Check the sign with the digits to admit the minimum integer. `1.0` rounds once from source to binary64. `1.0d` requires exact decimal representation. An unsupported literal is a compile error.

| Expression | Expected behavior |
| --- | --- |
| `1 + 0.5` | Type the literal 1 as `Float` and produce 1.5 |
| `let n = 1` followed by `n + 0.5` | Reject a bound `Int`. Declare `let n: Float = 1` if a float was intended. |
| `let price: Decimal = 19.99` | Reject and suggest `19.99d`. A target cannot reinterpret a fractional literal. |
| `let price = 19.99d` multiplied by `quantity: Int` | Convert quantity exactly and operate in decimal |
| `let a = 1 / 2` later used as a float | Later uses cannot change the [division](arithmetic.md) already selected |

Constant folding, branch analysis and cross-function inlining do not grant literal typing to expressions. A bound value follows its declared or inferred type. Losing a literal’s original context can change which conversions are valid.

## Explicit conversions

`Target(value)` requests an exact conversion. An in-range finite input that cannot be represented exactly produces [`PrecisionLoss`](arithmetic.md#numeric-error-identities). Out-of-range results produce `Overflow`. A `rounding` argument explicitly accepts rounding. Numeric conversion is pure. The supported rounding policy is `HalfEven`. Conversion of NaN or either infinity to a finite domain fails with `NonFinite`.

| Conversion | Exact failures | With `rounding: HalfEven` |
| --- | --- | --- |
| `Int` to `Decimal` | None | Redundant rounding argument rejected |
| `Int` or `Decimal` to `Float` | `PrecisionLoss` | Total |
| `Decimal` to `Int` | `Overflow`, `PrecisionLoss` | `Overflow` |
| `Float` to `Int` or `Decimal` | `Overflow`, `PrecisionLoss`, `NonFinite` | `Overflow`, `NonFinite` |

Rounded conversion to `Decimal` uses the most fractional places available within the 34-digit limit. For example, `Decimal(0.1, rounding: HalfEven)` produces `0.1000000000000000055511151231257827d` from the actual binary64 value. Rounded integer conversion checks the range after rounding. Exact conversion checks the range before precision.

```panda
fn scale(count: Int, factor: Float) -> Float
  fails PrecisionLoss

  let n = try Float(count)
  n * factor
```

```panda
let approx = Float(count, rounding: HalfEven)
let units = try Int(amount, rounding: HalfEven)
```

For `count: Int` all inputs fit the finite range of binary64. The first call rounds ties to even. For `amount: Decimal` the second call rounds before checking the integer range. `try` expresses propagation. Only the rounding argument permits precision loss. A lossy fix requires review.

A declared [Pixel](refinements.md) domain can fit entirely in `Float`. An ordinary `Int` still requires checking its full domain.

## Boundary cases

| Conversion | Expected outcome |
| --- | --- |
| 9007199254740992, 9007199254740993 and 9007199254740994 to exact `Float` | Success, precision loss, success. Exact integers exist beyond the contiguous range. |
| −9223372036854775808 and 9223372036854775807 to exact `Float` | Success and failure. An unchecked reverse cast cannot prove exactness. |
| `0.5d` and `0.1d` to exact `Float` | Success and failure, even when the shortest printed strings agree |
| Binary64 0.1 to exact `Decimal` | Preserve the actual binary value or fail for capacity. It differs from `0.1d`. |
| `3.0d` and `3.1d` to exact `Int` | 3 and precision loss |
| NaN, infinities and binary64 2⁶³ to `Int` | Nonfinite or out-of-range errors |
| Compare bound integer 9007199254740993 and float 9007199254740992.0 | Reject implicit comparison |

Lossless conversion guarantees values at the conversion point. Binary arithmetic can still round and fixed-capacity decimals can still overflow. Float output preserves signed zero and prints a shortest round-tripping decimal in fixed notation. Ties use an even last digit. Nonfinite values print as `inf`, `-inf` and `NaN`.
