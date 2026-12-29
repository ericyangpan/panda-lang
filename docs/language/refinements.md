# Integer interval refinements · Draft

**Accepted direction.** Use declared types and limited local proofs to exclude specific failures. It assumes signed 64-bit `Int`, binary64 `Float` and [checked integer arithmetic](arithmetic.md).

## Bounds

```panda
alias Pixel = Int[0..=255]
alias Percent = Int[0..=100]
alias Side = Int[1..=16384]
```

The checker supports nonempty closed intervals with integer literal bounds, `Int.min` or `Int.max`. A refinement limits the domain while retaining the base type's storage and arithmetic rules. `Pixel` promises neither eight-bit storage nor wrapping. The examples use [transparent aliases](type-identity.md). Two independent concepts can instead have nominal types. A refinement grants no additional write permission.

| Case | Proposed behavior |
| --- | --- |
| `let p: Pixel = 255` | Accept an in-range literal |
| `let p: Pixel = 256` | Diagnose 256 against the upper bound of 255 |
| `let p = try Pixel(raw)` with `raw: Int` | Validate explicitly, yielding `Pixel` or `Invalid[Pixel]` |
| Pass `p: Pixel` to `Int` or `Float` by value | All possible inputs are exact |
| Pass `mut Pixel` to `mut Int` | Reject a potential write of 256 |
| Pass `let n: Int = 42` to `Float` | Apply [whole-domain conversion rules](numeric-conversions.md) even if the optimizer knows the current value |

A literal outside its declared range is a compile error, including as a constructor argument. A constructor on an ordinary `Int` retains the runtime failure even if its current value is known. A narrower input interval contained by the required interval proves construction safe. The constructor then returns a value directly. `try` requires a fallible expression.

A computation involving a declared interval carries its derived bounds through the current expression. An ordinary `Int` binding preserves its full declared range. Integer operations on ordinary values keep the checked arithmetic contract.

## Propagation

```panda
fn invert(_ p: Pixel) -> Pixel
  255 - p

fn normalize(_ p: Pixel) -> Float
  p / 255.0

fn rgba_size(_ width: Side, _ height: Side) -> Int
  width * height * 4

fn brighten(_ p: Pixel, _ delta: Pixel) -> Pixel
  fails Invalid[Pixel]

  try Pixel(p + delta)
```

- `255 - p` lies between 0 and 255.
- Conversion to `Float` is exact in `normalize`. Division can still round.
- The area ranges from 1 to 268435456 and the byte count from 4 to 1073741824. Excluding overflow cannot guarantee allocation success.
- Two pixels sum to 0 through 510. The integer addition is safe. Narrowing to `Pixel` can fail. No truncation, clamping or wrapping is implicit.

## Initial proof boundary

1. Start with signatures, explicit types and literals. Use mathematical integers for bounds at each step. Use corresponding endpoints for addition and subtraction and all four endpoint products for multiplication.
2. Remove `Overflow` only when every intermediate result is known to fit. Otherwise retain a failure or request validation.
3. Constant folding cannot narrow the public type of an ordinary `Int`. Separate local arithmetic proofs from declared-domain conversions and overload selection.
4. Optimizations, inlining and backend choice cannot change these rules. Check public functions against their full declared input domain.
5. Every write to refined storage must preserve its constraint. Derived bounds are compile-time facts with no required runtime representation.

A later extension could narrow a variable against a constant. For example, the false edge of `if n == Int.max` could prove `n + 1` safe. Writes, returned mutable borrows and control-flow joins must update or discard invalidated facts. Loop back edges should conservatively fall back to declared ranges.

The first version needs no relational proofs, loop invariants or reasoning about arbitrary functions. Simple interval analysis may infer 0 through 510 for `p + (255 - p)` even though the result is 255. A diagnostic should distinguish insufficient proof from a proven violation and show the derived and required ranges.

## Contract scope · Accepted

Panda defers `requires` and `ensures`. Types carry reusable value constraints, and ordinary functions can check relationships between inputs and report recoverable failures. [Property tests](../tooling/testing.md) can exercise relationships between inputs and outputs. Passing sampled cases supplies no static proof to the type checker.

## Open questions

Open questions include general value parameters and more precise proofs across loops. See [constructor errors](validation-errors.md).
