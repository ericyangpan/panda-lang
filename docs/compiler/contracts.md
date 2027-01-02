# Panda 0.2 · Checkable function contracts

Panda 0.2 includes the [0.1 core and Wasm interface](wasm-mvp.md). The compiler checks single UTF-8 files. All seven [example programs](../../examples/README.md) run with the same two hosts.

```sh
panda check --json examples/design/transfer.panda
panda run examples/design/rectangle.panda
panda build examples/0.2/readings.panda -o target/readings.wasm
node tools/run-wasm.mjs target/readings.wasm
```

## Reading a signature

The [transfer program](../../examples/design/transfer.panda) takes two writable accounts. It computes both new balances before it changes either one.

```panda
fn transfer(*, mut from source: Account, mut to target: Account, amount: Int)
  fails TransferError, Overflow

  let debit = try source.after_debit(amount: amount)
  let credit = try target.after_credit(amount: amount)

  source.balance = debit
  target.balance = credit
```

- Success returns `Unit`, the default when there is no `-> T`.
- The caller writes `transfer(from: mut alice, to: mut bob, amount: 100)`. Both accounts must allow updates. The amount is an ordinary value.
- `fails` lists enum types. `try` propagates the original error. Each propagated type must occur in the enclosing function's failure set.
- A function with no `uses` declaration cannot call the console. Mutable arguments and recoverable failures alone require no external permission.

## Values and calls

Declare a record with `type` followed by one or more `name: Type` fields. Construct it with explicit labels in declaration order, for example `Point(x: 1, y: 2)`. Two separately declared records have distinct types even if their fields agree. Fields may contain integers, booleans, `Unit`, integer arrays, enums and other acyclic records.

An enum body instead contains one or more payload-free variant names on separate lines. Variants are values and their names must be unique across the file. The built-in `Overflow` is both an enum type and its only variant.

`extend Name` contains methods. `@` names the receiver, `@width` reads a field and `@area()` calls a method. A function or method whose name ends in `?` returns `Bool` on success. A method ending in `!` can change its receiver. The receiver must be a mutable binding or a field of one.

Copies are logically independent. Write permissions on ordinary parameters require `mut` in both the declaration and the call. Overlapping writable arguments, including a receiver and its own field, are rejected. Separate scalar fields of one record can be updated together. A failed call leaves the caller's writable inputs unchanged. Console output already performed remains visible.

## Branches and loops

`if`, `match`, `loop`, `for` and `while` may appear on their own line or on the right of an assignment. A function can use them as its final expression. Branches that finish normally must agree on the result type. `fail`, `break` and `continue` terminate the current path. Code immediately following an unconditional exit in the same block is rejected.

`Array[Int]` supports integer literals, including `[]`, negative values and `Int.min` or `Int.max`. `for item in values` evaluates its input once and binds each item immutably. The array data is immutable. Reassigning a mutable binding to another array leaves an in-progress iteration unchanged.

| Expression | Natural completion | Explicit exit |
| --- | --- | --- |
| `loop` | None | `break` yields `Unit` or `break value` yields the supplied value |
| `for` | Exhaustion, including empty input | `break` skips the `else` branch |
| `while` | False condition, including the first check | `break` skips the `else` branch |

The `else` branch aligns with `for` or `while`. Without it, natural completion yields `Unit`. All exits producing a value must agree. `continue` targets the innermost running loop. See [first positive](../../examples/design/first_positive.panda).

Integer comparisons also support `<=` and `>=`. The checked updates `try x += y`, `try x -= y` and `try x *= y` accept a writable local or field. Each operation follows the [recoverable overflow rule](../language/arithmetic.md).

## Handling results

A fallible operation produces a completed `Result[T, E]`. A local can retain it, a function can accept or return it, and `try` or `match` handles one layer at a time. Multiple failure types use commas in `fails` and a vertical bar inside `Result[T, E1 | E2]`. Duplicate types and order have no effect on set identity.

```panda
fn square(n: Int) -> Result[Int, Overflow]
  n * n

fn main()
  uses Console

  let saved = square(3037000500)
  match saved
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)
```

Here `square` returns an ordinary result value. Calling it completes successfully even when its stored result holds `Overflow`. A declaration with both `-> Result[T, E]` and `fails F` has two distinct layers. Only failure of the outer call prevents write-back.

- A result match needs exactly one `Ok` and one `Err` arm. Bind the payload to a name scoped to the arm or use `_`. A nested result still requires handling.
- A single error type binds its enum. An error union can be propagated with `fail error` or matched by variant. Enum matches require every variant or a final `_` covering the remaining cases.
- The checker rejects directly discarded results and result bindings with no use anywhere in scope. It does not prove that every execution path reads each binding.
- Stored results are immutable. Result fields, mutable result parameters, explicit `Ok` or `Err` constructors and payload-bearing user variants are outside 0.2.

## Effects and diagnostics

`effects Report = Console` defines an alias. `uses Report` declares a requirement. Aliases can refer to other aliases regardless of declaration order. Expansion removes duplicates and rejects cycles and unknown names. The checker recognizes `Console`, `Clock`, `FileSystem.Read`, `FileSystem.Write` and `Network`. Only `Console` has a host operation. In 0.5, [`main`](first-programs.md) declares its own effects and may propagate failures.

Prefix an effectful call with `do`. Use `try do operation()` to propagate a failure from an effectful call. When an effectful call supplies a receiver, parentheses delimit the call, as in `(do read()).field`.

`panda check --json file.panda` writes one [versioned report](../tooling/agent-interface.md) to standard output. The report contains the first diagnostic or an empty list. The standard checker remains silent on success. Both modes check the entire program before any execution.

## Wasm representation and limits

The module still imports only `panda.print(i64)` and exports `_start()`. Records flatten into scalars in field order. `Unit` occupies no slot. Enum tags and array addresses use `i32`. An array literal occupies a length and packed `i64` elements in private, fixed-size linear memory.

A stored result contains its payload followed by an `i32` status. A function returns its success payload, updated mutable arguments in parameter order and, for a `fails` contract, the outer status. Zero indicates success, one indicates overflow and other tags distinguish user variants within the module. Only success commits the updated inputs. The internal tag numbers for user-defined cases are private to the module.

A user record contains at most 128 scalars, including the tags of any optional fields. Wrapping a value in `Option[T]` adds a tag outside the payload budget, so a lookup can return a full-width record. Each source-level wrapper counts toward the 64-level nesting limit. An internal read can use one temporary tag so operations such as `rotate!` still accept elements at that limit. A public `get` returning a 65th layer is rejected. Effect alias chains also have a 64-level limit. Wasm signatures support up to 1,000 scalar parameters and 1,000 scalar results after flattening. The embedded host limits a function to 32,766 local slots including parameters and compiler temporaries. Execution also depends on available stack and host resources.

## Acceptance

Run `cargo test --locked` with Node.js on PATH. [CLI tests](../../tests/cli.rs) compare the two hosts' output byte for byte. [Checker tests](../../tests/check.rs) cover permissions, type mismatches, error propagation, incomplete matches and diagnostic edits. [Robustness tests](../../tests/robustness.rs) compile single-character edits of all examples without executing them.

| Program | Expected lines | Additional cases |
| --- | --- | --- |
| [Rectangle](../../examples/design/rectangle.panda) | `12`, `48` | Original value unchanged, predicates and mutable receivers |
| [First positive](../../examples/design/first_positive.panda) | `4`, `7`, `7` | First match, no match and empty array |
| [Transfer](../../examples/design/transfer.panda) | `0`, `1000`, `500` | Successful updates, invalid amount, insufficient funds, frozen account and overflow |
| [Readings](../../examples/0.2/readings.panda) | `42`, `-1`, `-2`, `1` | Continue after both a domain failure and overflow |

The [0.1 acceptance matrix](wasm-mvp.md) remains part of this suite. Ownership analysis and general static checks for failure atomicity belong to the [next milestone](../roadmap.md).
