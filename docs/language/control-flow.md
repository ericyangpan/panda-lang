# Expressions and control flow

## Value-producing paths · Accepted

Indentation delimits blocks. A function body can yield its success result through the last expression. The broader design includes explicit `return` for early exits. `do` marks [external calls](effects.md) and never introduces a loop body.

```panda
fn absolute(x: Int) -> Int
  fails Overflow

  if x < 0
    try (0 - x)
  else
    x
```

An `if` that produces a value covers the false case. `match` covers every case of the matched type. Every normally completing branch must produce a compatible result.

`and` and `or` require `Bool` operands. Evaluate the left operand once. `and` skips the right operand when the left is false. `or` skips it when the left is true. Both operands must type-check and satisfy the enclosing contracts. Comparisons bind more tightly than `and`, which binds more tightly than `or`. A pipeline binds more loosely than either.

For values that support equality, write `(a == b) == false` to test for inequality. The checker reports `!=`, `&&` and `||` as unsupported operators and shows the corresponding Panda form.

```panda
let label = match status
  Pending -> "Waiting"
  Paid    -> "Paid"
  Failed  -> "Failed"
```

Adding `Cancelled` exposes a missing branch.

## Enum patterns

Construction and matching use the same external labels. A single payload follows the [ordinary parameter rule](core.md#signatures-and-calls). For `Some(value: T)`, both `Some(user)` and `Some(value: user)` are valid. `Ok` uses `value` and `Err` uses `error`. Declaring `Circle(*, radius: Int)` requires `radius:` in both calls and patterns. Multiple payloads require explicit labels in declaration order and omit the separator. Payload declarations cannot have defaults. See [Option and Result](errors.md#results-as-values--implemented-subset).

For a closed enum, name every outer variant. Reject a top-level `_` fallback even when all remaining variants would share a branch. A payload wildcard such as `Err(_)` ignores the payload of a named variant. When [migrating older code](core-scope.md#migration-from-04), replace the final catch-all arm of an ordinary enum with explicit cases.

```panda
let label = match outcome
  Ok(Some(user)) -> user.name
  Ok(None) -> "Missing"
  Err(_) -> "Unavailable"
```

For `Result[Option[User], DatabaseError]`, omitting the second arm leaves `Ok(None)` uncovered. A diagnostic should identify the missing pattern without choosing its business behavior.

## Loop results · Accepted design

| Loop | Explicit exit | Natural exit |
| --- | --- | --- |
| `loop` | `break value` yields a value. Bare `break` yields `Unit`. | None |
| `for` | Same | Iteration completes, including an empty input |
| `while` | Same | The condition is false, including the first check |

Ordinary `for` and `while` produce `Unit`. To produce a value through `break` they also need `else` to cover natural completion. `break` skips `else`. `continue` starts the next iteration. An escaping failure exits the function. A normal result comes from the final expression.

An expected loop result type applies to each `break` value and the final expression of `else`. For example, `break None` can use the enclosing function's `Option[Int]` return type when the loop supplies the return value. With no expected type, the first typed exit guides later exits. An untyped first `None` still needs context. A `break` inside `else` targets the surrounding loop.

```panda
fn first_positive(values: Array[Int], fallback: Int) -> Int
  for value in values
    if value > 0
      break value
  else
    fallback
```

With fallback 7, `[0, 4, 9]` yields 4. Both `[-1, 0]` and `[]` yield 7. The first positive exits immediately.

```panda
fn find_slot(limit: Int, *, fallback: Int) -> Int
  fails Overflow

  mut i = limit

  while i > 0
    try i -= 1
    if available?(i)
      break i
  else
    fallback
```

Assume a pure predicate `available?(slot: Int)`. The loop checks slots in descending order and yields the fallback if none qualify. Align `else` with the loop header. The last expression in an iteration supplies no implicit loop result or collection. Changing the break value to a string should locate both incompatible result positions.

```panda
let answer = loop
  let candidate = do read_input()
  if candidate.valid?()
    break candidate
```

## Typing and iteration · Draft

- `Unit` represents normal completion with no information. An omitted named result means `Unit` except for a predicate, whose `?` supplies `Bool`. An `if` without `else` can perform actions.
- `Never` marks a position that cannot complete normally, such as `fail`, `return`, `continue` or `break`. A `break x` supplies `x` at the loop exit.
- Conditions require `Bool`. Assignment produces no right-hand value. Chained assignment is invalid.
- Ordinary iteration reads values. Candidate forms `for mut item in items` and `for item in take items` would grant exclusive element access and consumption respectively. Structural mutation requires separate rules.
- Candidate ranges use `0..10` and `0..=10`. Indexing, slicing and iteration should agree on boundaries.

Labels, standalone block expressions, iteration protocols and destructuring remain open. See [0.2 contracts](../compiler/contracts.md) for loops and matches. [0.3 ownership](../compiler/ownership.md) adds buffer and view iteration, checked reads with `get` and half-open view ranges.
