# Language core and simplifications

**Design notes · Draft.** The [principles](../../README.md) favor a small core. The subject guides identify accepted guarantees.

## Binding syntax

The current spelling is `name = value` for immutable bindings and `mut name = value` for mutable bindings. Reassignment also uses `=`.

```panda
mut total = 0
if ready
  totla = amount
total
```

An unknown target introduces a binding, so the typo is legal. An unused-binding check can catch the example, but a later read of `totla` would defeat that check. Moving code inside a scope with an existing mutable binding can also turn a declaration into a write.

One candidate uses explicit `let` for immutable declarations, keeps `mut` for mutable declarations and reserves bare assignment for existing mutable bindings.

```panda
let initial = 0
mut total = initial
if ready
  total = amount
total
```

This costs one word per immutable declaration and makes the target category syntactically visible. Shadowing remains a separate decision. Diagnostics may suggest similar names. They must never silently redirect a write.

## Loop results

The [loop design](control-flow.md) allows `break value`. A `for` or `while` also covers natural completion with `else`. Restricting those loops to `Unit` would still permit this alternative when a hit should exit the entire function.

```panda
fn first_positive(values: Array[Int], fallback: Int) -> Int
  for value in values
    if value > 0
      return value
  fallback
```

Code that continues after either outcome would need a helper or a mutable temporary. Keeping loop results lets one rule cover all normal exits, including natural completion.

## Shared checks

| Feature | Common rule | Distinction |
| --- | --- | --- |
| [Methods and functions](core.md) | Treat `@` as a receiver parameter. Share write checks for `!` and `mut`. | Authorize each argument separately. Preserve one call form. |
| [Effects](effects.md) and [failures](errors.md) | Expand aliases, deduplicate and check set inclusion. | `do` marks interaction. `try` propagates failure. Local handling preserves effect requirements. |
| [Aliases](type-identity.md) | Expand transparent aliases up to the first nominal declaration. | `type` introduces identity. Apply this inside generic errors too. |
| [Operators](core.md) | Reuse parameter, result, purity and failure checks. | Fix precedence and the operator set. Forbid writes and external effects. |
| [Conversions](numeric-conversions.md) | Check the entire source domain for values, returns and branch joins. | Literals may take a contextual type. Mutable storage must support write-back. |
| [Values](memory.md) | Preserve every other observable value after a write. | Sharing and copying are implementation choices. Check explicit cost promises separately. |

Separate `type` and `extend` declarations, mandatory call parentheses and direct field access keep operations visible.

## Candidate simplifications

- [Validation](validation-errors.md) can use one generic `Invalid[T]`. Ordinary functions supply domain categories and distinguish fields with the same type.
- [Local recovery](errors.md) can use `try` for propagation and `match` for handling. A fallback then spells out both branches. Loop `else` keeps its own meaning.
- [Interval proofs](refinements.md) can start with declared domains, literals and bounded interval operations. Predicate validation need not prove arbitrary properties. Optimization levels cannot affect types.
- [Failure atomicity](memory.md) can start with checking all new values before writing. Explicit temporaries avoid implicit snapshots and cannot undo external operations.

## Arithmetic boundaries

In [0.1](../compiler/wasm-mvp.md) every potentially failing operation follows the call rule.

```panda
product = try (x * y)
try (product + z)
```

A competing draft would treat `try (x * y + z)` as one propagation boundary. Extracting the multiplication would then yield a result value that cannot directly participate in addition. Replacing the multiplication with a fallible call would also change propagation. The per-operation rule costs additional markers, with the benefit that extraction preserves the contract. [Square](../../examples/0.1/square.panda) covers the entire input domain even when the script passes only 12.
