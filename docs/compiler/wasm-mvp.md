# Panda 0.1 · WebAssembly

## Commands

| Command | Observable behavior |
| --- | --- |
| `panda check file.panda` | Parse the entire file and check every function and the script without executing it. |
| `panda build file.panda [-o path] [--target wasm]` | Compile and validate the module. The default output is `target/standalone/wasm/file.wasm` relative to the source directory. |
| `panda run file.panda` | Compile and validate, then execute the entry point in the embedded Wasmi host. |

The commands exit with 0 on success, 1 on a source, file or runtime error, and 2 on a usage error. Only `run` writes program output. Diagnostics go to standard error with a filename, one-based line and column, source excerpt and a related location where applicable. A compilation failure cannot execute any part of the script or replace an existing module.

## Source language

- Files are UTF-8. LF and CRLF separate lines. Indentation uses spaces. Each dedent must return to an enclosing indentation level. Blank lines and `#` comments do not affect layout. Examples use two spaces. Names use Unicode identifier characters, may start with `_` and may end with `?`. The parser bounds block and expression nesting at 64 and allows 256 tokens per line.
- `Int` is a signed 64-bit integer. Decimal integer literals include the full negative range. `Int.min` and `Int.max` name its limits. A literal outside that range is a compile error. `Bool` has `true` and `false`. `()` is the single `Unit` value.
- Parentheses group expressions. Prefix `try` and negation bind more tightly than `*`, then `+` and `-`, then `<` and `>`, then `==`. Binary operators associate to the left. Comparisons are signed. Equality accepts two integers or two booleans.
- `name = value` introduces an immutable local when the name is fresh. `mut name = value` introduces a mutable one. Assignment to an existing name requires a mutable binding of the same type. An inner block can update an outer binding. Shadowing a visible binding is rejected. Parameters are immutable. A function has no access to the script's locals.
- `fn` declares a module function. Parameters and non-Unit results require explicit types. The body ends in a success expression, and omission of `-> T` means `Unit`. Signatures are collected before bodies, including for recursive and forward calls. Calls have fixed arity, parentheses and left-to-right argument evaluation.
- `if` and `while` require `Bool`. A value-producing `if` requires `else`. Branch results must agree on all paths that complete normally. `while` produces `Unit` and discards the value at the end of each iteration.
- `print(Int)` is a built-in function returning `Unit`. Functions that call it directly or indirectly must declare `uses Console`. The top-level script can use Console. Each effectful call requires `do`. A pure call rejects `do`.

## Recoverable arithmetic

Each integer addition, subtraction, multiplication and nonliteral negation can produce `Overflow`. The type is independent of the optimizer and the arguments used at particular call sites. Each operation must be handled with `match` or propagated with `try`. A propagating function declares `fails Overflow` before any `uses Console`. The same contract permits explicit `fail Overflow`. `try x -= y` has the effect of `x = try (x - y)`. It only writes on success.

A `match` in 0.1 handles an immediate fallible computation. It requires one `Ok(name)` or `Ok(_)` arm and one `Err(_)` arm, in either order. The success binding is local to its arm. Each arm can be a single line or an indented block. The script handles failures locally. See [arithmetic](../language/arithmetic.md) and [errors](../language/errors.md).

## Compiler and host

```text
.panda → layout tokens → syntax tree → checked IR → .wasm → host
```

The Rust compiler retains byte spans, resolves calls and local slots, and emits Wasm binary sections with `wasm-encoder`. Branches use typed Wasm `if` instructions. Loops use `block` and `loop`. There is no required heap, string runtime or package manager in the target.

The 0.1 module imports `panda.print(i64) -> ()` and exports `_start() -> ()`. The host calls `_start` after instantiation. The module has no automatic start section. `Int` maps to `i64` and `Bool` to `i32`. `Unit` takes no slot. A fallible function appends an `i32` status to its normal results. Zero means success and one means overflow. A failed payload is inaccessible to Panda code. The [independent host](../../tools/run-wasm.mjs) uses JavaScript BigInt for integer output.

## Acceptance

Run `cargo test --locked` with Node.js on PATH. The [CLI tests](../../tests/cli.rs) check exact output bytes, independently validate and execute generated modules, and exercise recompilation. [Wasm tests](../../tests/wasm.rs) compare signed boundaries against checked Rust arithmetic.

| Source or edit | Standard output, one number per line |
| --- | --- |
| [Square](../../examples/0.1/square.panda) | `144` |
| Replace 12 with 7 | `49` |
| Replace `x * x` with `x + x`, retaining 12 | `24` |
| Replace 12 with 50000 | `2500000000` |
| `do print(9007199254740993)` | `9007199254740993` |
| Square 3037000499 and 3037000500 in separate runs | `9223372030926249001` and the example's failure marker `-1` |
| [Fibonacci](../../examples/0.1/fibonacci.panda) | `0`, `1`, `55` |
| [Countdown](../../examples/0.1/countdown.panda) | `3`, `2`, `1` |

Each rejection case must fail before execution, produce no standard output and locate the problem.

| Invalid edit | Required diagnosis |
| --- | --- |
| `square()` or `square(1 < 2)` | Wrong arity or `Int` versus `Bool` |
| Remove `do` before `print` | Missing effect marker |
| Insert `do print(x)` before the multiplication | Missing `uses Console` on the named function |
| Add `do` before `square(12)` | A pure call rejects the marker |
| Delete `mut` from countdown | Point to the write and the immutable declaration |
| Change the first Fibonacci result to `n < 1` | Incompatible branch results |
| Remove `fails Overflow`, `try` or the error arm from square | Undeclared propagation, an unhandled failure or a non-exhaustive match |

General error types, user-defined values, methods, arrays, advanced ownership checks and machine-readable diagnostics are outside this milestone.
