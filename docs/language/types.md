# Basic types

**Accepted design.** Panda uses strong static typing, local inference and ordinary value semantics. Functions may declare recoverable failures. Implicit numeric conversions must be lossless. `Decimal` and the `d` suffix are accepted language designs beyond the [0.2 implementation](../compiler/contracts.md).

## Numeric defaults

`Int` is a signed 64-bit integer, independent of address width. `Float` defaults to IEEE 754 binary64. Defaults should agree across targets. Additional widths, index types and some contextual typing rules remain open.

| Example | Expected constraint |
| --- | --- |
| `let count = 42` | Use `Int` without another target. An integer literal may take a type that represents it exactly. |
| `let n = 2147483648` | Preserve all bits beyond the signed 32-bit range. |
| `let x = 9007199254740993` | The Wasm host must print this integer without an intermediate binary64 conversion. |
| `square(50000)` | A successful result of 2500000000 detects accidental 32-bit multiplication. |
| `1 + 0.5` | The integer literal can be typed as `Float`. A previously bound `Int` needs explicit conversion. |
| `5 / 2`, `0 - 1` | Distinguish exact division, signed results and explicit narrowing. |
| `Int.max + 1` | Recoverable `Overflow`. See [arithmetic](arithmetic.md). |

## Decimals · Accepted literals, draft arithmetic

`19.99d` and `3d` denote `Decimal` directly. Preserve the source decimal value without first rounding through `Float`. The candidate standard library implementation must cover all `Int` values exactly. [Numeric conversions](numeric-conversions.md) describes all six directions. Representability of the result is checked separately.

| Example | Candidate behavior |
| --- | --- |
| `0.1 + 0.2` and `0.1d + 0.2d` | Binary floating-point arithmetic and an exact decimal result of `0.3d` respectively |
| `9007199254740993.0d` | Construct from the digits and decimal exponent |
| A `Decimal` price plus a `Float` rate | Reject implicit mixing. Select the target and rounding policy explicitly. |
| `5d / 2` and `1d / 3` | Exact `2.5d` and `InexactDivision` unless precision and rounding are specified |
| `1.0d` and `1.00d` | Evaluate numeric equality and consistent hashing separately from display and serialization |

Rounding each of three `0.005` amounts to two places with ties away from zero gives a total of `0.03`. Rounding their sum once gives `0.02`. Pure code must specify rounding in the operation or a fixed contract. Mutable global settings cannot influence it. Storage capacity, failure behavior and parity between constant evaluation and runtime remain open. Units and settlement policies belong to domain types.

## Collections and text

**Accepted target.** Use methods for collection and text access. Reject subscript reads, assignments and compound updates such as `items[i]`, `items[i] = x` and `items[i] += 1`. Array literals and type arguments retain their brackets. The [0.4 collection methods](../compiler/ownership.md#choose-a-storage-contract) describe the current implementation.

**The view defines the unit. Length means the number of elements you iterate.** For a finite collection or view that exposes `length()`, count one element per step of a complete traversal of the same unchanged value. An array counts elements, a map counts entries and a byte view counts bytes. Spare capacity never contributes. An empty view has length zero.

The initial UTF-8 subset leaves the default text unit open. Identifier normalization in the [style guide](style.md) does not decide string equality.

| Text | UTF-8 bytes | Unicode scalar values | Extended grapheme clusters |
| --- | --- | --- | --- |
| `"熊猫🐼"` | 10 | 3 | 3 |
| `"é"` (U+00E9) | 2 | 1 | 1 |
| `"é"` (U+0065 and U+0301) | 3 | 2 | 1 |

**Open.** Decide which text views support constant-time length and positional lookup. The choice of a default traversal unit, the method names and the distinction between optional and required lookup remain open.

## Absence

```panda
fn lookup(id: UserId) -> Option[User]
  fails DatabaseError
  uses Database.Read
```

The successful value is `Some(user)` or `None`. Database failure is separate. See [results as values](errors.md#results-as-values--implemented-subset) and [enum patterns](control-flow.md#enum-patterns). The mapping of foreign null pointers remains open. `?` already marks predicates.

[Interval refinements](refinements.md) could discharge arithmetic failures and affect [failure atomicity](memory.md). Conditions require `Bool`. Branch typing must distinguish `Unit`, paths that never return and failure unions.
