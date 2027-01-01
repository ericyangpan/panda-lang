# Recoverable failures

## Contracts · Accepted

A function declares its success result with `-> T`, its recoverable errors with `fails`, its external capabilities with `uses` and its resource restrictions with `forbids`, in that order. Normal completion yields a success value without an explicit `Ok`. `fail error` exits the current function. `try` extracts success or returns the failure to the caller. The enclosing contract must cover every propagated error. No exception stack unwinding is required.

The 1.0 profile accepts built-in failures, [`Invalid[T]`](validation-errors.md) and user-defined error enums with named, payload-free variants. Use an ordinary payload enum for domain data that must carry more information. A trailing `?` on a function name promises a Boolean success value.

```panda
use std.json

type AgeError
  BelowMinimum
  AboveMaximum

fn parse_age(_ text: String) -> Int
  fails json.DecodeError, AgeError

  let age = try json.decode[Int](text)
  if age < 0
    fail BelowMinimum
  if age > 150
    fail AboveMaximum
  age
```

| Call | Example |
| --- | --- |
| Pure | `let count = text.bytes().length()` |
| Pure and fallible | `let age = try parse_age(text)` |
| External | `do print(age)` |
| External and fallible | `let text = try do read_stdin()` |

## Local handling

An exhaustive match can supply a fallback, report an error or translate it. A handled failure adds no propagation requirement. External effects remain visible.

```panda
fn main()
  uses Console

  match do read_stdin()
    Ok(text) -> do print(text)
    Err(_) -> do print("Invalid input")
```

## Results as values · Implemented subset

**Absence is a value. Failure is a contract. Results are data.** A successful lookup may yield `None`. A `Result[T, E]` retains a completed success or failure. Use `Some(value)` and `None` for `Option[T]` and match `Ok(value)` and `Err(error)` for `Result[T, E]`. Both types are built in. The [single-payload label rule](control-flow.md#enum-patterns) also applies to user-defined enums.

Match arms must be disjoint. Both `Err(_)` and `Err(error)` match every failure, even when an earlier arm names one case. For `Result[Int, Bounds | Overflow]`, use separate `Err(Bounds)` and `Err(Overflow)` arms for different handling, or one `Err(error)` arm for shared handling. For overlapping top-level `Err` arms, `check --json` reports `failureTypes`. When the remaining patterns can be spelled unambiguously, `remainingCases` lists the cases left after the explicit arms. An empty list means all cases already have explicit arms.

The built-in result type supports immutable local bindings, parameters and returns. Each outstanding result still requires handling. `discard` alone cannot settle that obligation. [Readings](../../examples/0.2/readings.panda) demonstrates recovery from two failure types. A normal return can itself carry a failed result.

```panda
type ReadError
  Unavailable

fn read(_ ready: Bool, _ n: Int) -> Result[Int, Overflow]
  fails ReadError

  if ready
    n + 1
  else
    fail Unavailable

fn forward(_ ready: Bool, _ n: Int) -> Result[Int, Overflow]
  fails ReadError

  try read(ready, n)

fn show(_ ready: Bool, _ n: Int)
  uses Console

  match forward(ready, n)
    Err(_) -> do print("Unavailable")
    Ok(stored) ->
      match stored
        Ok(value) -> do print(value)
        Err(_) -> do print("Overflow")

fn main()
  uses Console

  do show(false, 1)
  do show(true, Int.max)
  do show(true, 41)
```

Here `try` in `forward` propagates only `ReadError`. The output is `Unavailable`, `Overflow` and `42` on three lines. A normal return carrying an inner `Err` commits ordinary mutable arguments. An escaping failure prevents that commit. Applying `try` later to a stored result cannot undo the earlier completed call.

[`item.ok?()` and `item.err?()`](standard-library.md#result-status) handle a result like a match with `Ok(_)` and `Err(_)` arms. Both require the success payload to be safe to ignore. In the example above, `stored.err?()` checks for overflow. Calling `forward(ready, n).err?()` would leave the nested result unhandled and is rejected.

A record field, an enum payload or a collection slot cannot hold an outstanding obligation. Match the result before storing the value. For example, `Map[String, Array[Result[Int, Overflow]]]` produces `E0301` on `Result` with `constraint = storableValue`, `container = Array` and `position = element`. These fields describe the innermost unsupported use.

## Composition and diagnostics

**Errors describe facts. Callers decide recovery.** An error identifies the failed condition. The caller chooses whether to propagate, translate, retry or use a fallback. Diagnostics may explain alternatives. A repair must preserve the caller's recovery policy.

**Separate what must be checked independently.** A `fails` clause tracks error types. Distinct variants of a single type can be matched separately, but declaring that type admits every variant. Use separate types when the compiler must verify their propagation independently. Use variants for distinctions within one contract, and diagnostic details for information only the tooling needs. See [numeric errors](arithmetic.md#numeric-error-identities).

A [transparent error set](contracts.md#aliases) such as `errors ConfigError = FileError, ParseError` names an error set. A subset can propagate directly. Translating between abstract error types requires an explicit mapping. Expanding a public contract should reveal affected callers and newly incomplete matches.

Reject implicit discard of non-`Unit` values. `discard try parse_age(text)` propagates failure and drops the success value. An unhandled `Result` cannot be discarded. Handle, pass on or return each stored result on every path that completes normally. A use inside a conditional, the right operand of `and` or `or`, or a loop that may execute zero times cannot by itself discharge that obligation. A local result must be consumed before the next iteration binds it again. A failure that escapes the invocation ends the path. Interface signatures declare parameters, and the compiler checks usage in each implementation. See [failure atomicity](memory.md) for mutable inputs and [checked array access](../compiler/ownership.md) for `Bounds`.

## Runtime faults

**Recover from expected failures. Expose broken assumptions.** The accepted core omits a public `panic` operation and a matching catch mechanism. A caller can reason about recoverable outcomes from the signature. A function with no `fails` clause can still diverge or encounter a host fault.

| Event | Boundary | Observable outcome |
| --- | --- | --- |
| An operation reports `Overflow` or `Bounds` | Panda call | A declared failure the caller can match or propagate |
| A [test assertion](../tooling/testing.md) evaluates to false | Isolated test case | The runner reports the failed check and stops that case |
| A backend invariant breaks or a host traps | Execution instance | The host stops the affected execution and reports a fault when possible |

An unproved assumption must retain a checked path. A compiled exhaustive match needs no user-written fallback. A missing case is a compile error. Test-only assertions cannot justify eliminating production checks.

An explicit [`main`](programs.md#entry-and-scripts) can handle a failure locally or propagate it under its own `fails` declaration. The host maps the final outcome to its exit protocol. A library cannot silently turn that failure into termination. An interrupted execution carries no general guarantee of stack unwinding, cleanup or rollback. An embedding host should discard affected state before serving another request. External effects may already have occurred.
