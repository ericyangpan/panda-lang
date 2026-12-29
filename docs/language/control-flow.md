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

```panda
let label = match status
  Pending -> "Waiting"
  Paid    -> "Paid"
  Failed  -> "Failed"
```

Adding `Cancelled` would expose a missing branch. A catch-all is appropriate when all remaining cases really share one behavior.

## Loop results · Accepted design

| Loop | Explicit exit | Natural exit |
| --- | --- | --- |
| `loop` | `break value` yields a value. Bare `break` yields `Unit`. | None |
| `for` | Same | Iteration completes, including an empty input |
| `while` | Same | The condition is false, including the first check |

Ordinary `for` and `while` produce `Unit`. To produce a value through `break` they also need `else` to cover natural completion. `break` skips `else`. `continue` starts the next iteration. `return` and propagated failure exit the function.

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
fn last_positive(values: Array[Int], fallback: Int) -> Int
  fails Overflow

  mut i = values.length()

  while i > 0
    try i -= 1
    if values[i] > 0
      break values[i]
  else
    fallback
```

Here the example assumes integer lengths and in-bounds indexing. Align `else` with the loop header. The last expression in an iteration supplies no implicit loop result or collection. Changing the break value to a string should locate both incompatible result positions.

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
