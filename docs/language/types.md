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

## Decimals

**Accepted target.** `Decimal` occupies 128 bits and supports 34 significant decimal digits. It covers every `Int` exactly. `19.99d` and `3d` denote decimal values directly. Preserve the source decimal value without first rounding through `Float`. Arithmetic returns an exact representable result or a recoverable failure. Any rounding requires an explicit request. See [exact division](arithmetic.md#exact-division--accepted-design) and [numeric conversions](numeric-conversions.md).

| Example | Candidate behavior |
| --- | --- |
| `0.1 + 0.2` and `0.1d + 0.2d` | Binary floating-point arithmetic and an exact decimal result of `0.3d` respectively |
| `9007199254740993.0d` | Construct from the digits and decimal exponent |
| A `Decimal` price plus a `Float` rate | Reject implicit mixing. Select the target and rounding policy explicitly. |
| `5d / 2` and `1d / 3` | Exact `2.5d` and [`InexactDivision`](arithmetic.md#numeric-error-identities) for the repeating quotient |
| `1.0d` and `1.00d` | Evaluate numeric equality and consistent hashing separately from display and serialization |

Rounding each of three `0.005` amounts to two places with ties away from zero gives a total of `0.03`. Rounding their sum once gives `0.02`. Mutable global settings cannot influence rounding. Units and settlement policies belong to domain types.

**Draft representation.** A signed coefficient with up to 34 decimal digits and a scale from 0 through 34 is a candidate. Precision alone does not fix the scale range, bit layout or public ABI. The scale bounds and rounding modes remain open.

## Collections and text

Use methods for collection and text access. Reject subscript reads, assignments and compound updates such as `items[i]`, `items[i] = x` and `items[i] += 1`. Array literals and type arguments retain their brackets. See [collection ownership](../compiler/ownership.md#choose-a-storage-contract) for the distinction between shared arrays, exclusive buffers and borrowed views.

| Value | Iteration | Access |
| --- | --- | --- |
| `Array[Int]`, `Array[String]` | Elements in order | `get(i)`, checked `set!(i, value)` |
| `Map[String, Int]`, `Map[String, Option[Int]]` | Keys in first insertion order | `get(key)`, `set!(key, value)`. Replacing a value keeps the original position. |
| `Buffer[Int]`, `Buffer[Byte]` | Elements in order | `get(i)`, checked `set!(i, value)`, `view()` |
| `View[Int]`, `View[Byte]` | Elements in order | `get(i)` and checked `view(start..end)` |

Byte buffers store one byte per element. Reads and iteration yield an `Int` between 0 and 255. A write outside the byte range or the index range fails with `Bounds`. A `String` byte view borrows the original UTF-8 storage. A slice excludes its end position.

**The view defines the unit. Length means the number of elements you iterate.** The collection contract for `length() -> Int` guarantees O(1) time, including the first call. Its result equals the number of steps in a complete traversal of the same unchanged value. An array counts elements, a map counts entries and a byte view counts bytes. Spare capacity never contributes. An empty view has length zero. A view requiring a scan exposes `count()`, which may take linear time. A lazy cache with a linear first call cannot satisfy the length guarantee.

`String` has no `length()`. Select a unit explicitly for counting and iteration. The UTF-8 byte view exposes `text.bytes().length()`. Count Unicode scalars with `text.scalars().count()` and extended grapheme clusters with `text.graphemes().count()`. Each scanned view borrows the string. Counting scans the bytes without allocating element strings. Iteration yields an owned `String` for each scalar or cluster. Grapheme boundaries use the Unicode 18 default extended grapheme rules. Identifier normalization in the [style guide](style.md) does not decide string equality.

`text.words()` produces an `Array[String]` of maximal nonempty runs separated by the Unicode `White_Space` property. It preserves punctuation, case and the original scalar sequence. Each word occupies a separate string. See the [word counter](../../examples/README.md#07-programs).

| Text | UTF-8 bytes | Unicode scalar values | Extended grapheme clusters |
| --- | --- | --- | --- |
| `"熊猫🐼"` | 10 | 3 | 3 |
| `"é"` (U+00E9) | 2 | 1 | 1 |
| `"é"` (U+0065 and U+0301) | 3 | 2 | 1 |

## Collection access

**Collections report absence. Callers decide whether absence is failure.** For arrays, buffers and indexed views, `get(i)` returns `Some(value)` at a valid zero-based position and `None` for a negative or out-of-range index. A map returns `None` for a missing key. A stored optional value preserves both layers, so a present key containing `None` yields `Some(None)`.

```panda
let entry = users.get(id)
let user = try entry.require(UserNotFound)
let token = try tokens.get(i).require(UnexpectedEnd)
```

`Option.require(error)` returns the payload on `Some` and fails with the supplied error on `None`. Normal argument evaluation applies even on success. The caller can also handle absence with an exhaustive match. `try` alone cannot propagate an `Option`. Array writes still require a valid position and can fail with `Bounds`. Scalar and grapheme views support traversal and counting only.

## Absence

```panda
fn lookup(id: UserId) -> Option[User]
  fails DatabaseError
  uses Database.Read
```

The successful value is `Some(user)` or `None`. Database failure is separate. See [results as values](errors.md#results-as-values--implemented-subset) and [enum patterns](control-flow.md#enum-patterns). The mapping of foreign null pointers remains open. `?` already marks predicates.

[Interval refinements](refinements.md) could discharge arithmetic failures and affect [failure atomicity](memory.md). Conditions require `Bool`. Branch typing must distinguish `Unit`, paths that never return and failure unions.
