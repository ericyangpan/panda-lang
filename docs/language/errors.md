# Recoverable failures

## Contracts · Accepted

A function declares its success result with `-> T`, its recoverable errors with `fails` and its external capabilities with `uses`, in that order. Normal completion yields a success value without an explicit `Ok`. `fail error` exits the current function. `try` extracts success or returns the failure to the caller. The enclosing contract must cover every propagated error. No exception stack unwinding is required.

The [0.1 subset](../compiler/wasm-mvp.md) implements `Overflow`, `fail Overflow`, `try` and exhaustive immediate result matching. [0.2](../compiler/contracts.md) adds user-defined error enums, unions and stored results. Strings, generic declarations and payload-bearing user variants below illustrate the broader design.

```panda
fn parse_age(_ text: String) -> Int
  fails ParseError, InvalidAge

  let age = try parse_int(text)
  if age < 0 or age > 150
    fail InvalidAge(age)
  age
```

`InvalidAge` is a domain error. The [validation rule](validation-errors.md) describes `Invalid[T]` for constrained constructors. A trailing `?` is reserved for predicate names.

| Call | Example |
| --- | --- |
| Pure | `let amount = total(items)` |
| Pure and fallible | `let age = try parse_age(text)` |
| External | `let now = do clock.now()` |
| External and fallible | `let text = try do file.read_text(path)` |

## Local handling

```panda
let port = match parse_int(text)
  Ok(n)  -> n
  Err(_) -> 8080
```

An exhaustive match can supply a fallback, log an error or translate it. A handled failure adds no propagation requirement. External effects remain visible.

```panda
let config = match do load_config(path)
  Ok(value)  -> value
  Err(error) ->
    do log.warn(error)
    Config.default()
```

## Results as values · Implemented subset

**Absence is a value. Failure is a contract. Results are data.** A successful lookup may yield `None`. A failed lookup exits through its declared `fails` contract. A `Result[T, E]` retains a completed success or failure. The built-in result type supports immutable local bindings, parameters and returns. [Readings](../../examples/0.2/readings.pnd) demonstrates recovery from two failure types.

The target declarations illustrate the [single-payload label rule](control-flow.md#enum-patterns). The 0.4 compiler does not yet support user-defined variants with payloads.

```panda
type Option[T]
  Some(_ value: T)
  None

type Result[T, E]
  Ok(_ value: T)
  Err(_ error: E)
```

For `parse_int` returning `Int` and declaring `fails ParseError`, `let r = parse_int(text)` would retain `Result[Int, ParseError]`. A later match could inspect it. `let n = try parse_int(text)` instead binds an `Int` or exits.

```panda
fn load_previous_result(id: JobId) -> Result[Report, JobError]
  fails DatabaseError
  uses Database.Read

  try do database.read_result(id)
```

Here `try` handles the current read. A stored job result remains a separate value. Two layers of failure must remain distinguishable. A normal return carrying `Err(job_error)` commits ordinary mutable arguments. An escaping `DatabaseError` prevents that commit. Applying `try` later to a stored result cannot undo an earlier completed call.

## Composition and diagnostics

**Errors describe facts. Callers decide recovery.** An error identifies the failed condition. The caller chooses whether to propagate, translate, retry or use a fallback. Diagnostics may explain alternatives. A repair must preserve the caller's recovery policy.

**Separate what must be checked independently.** A `fails` clause tracks error types. Distinct variants of a single type can be matched separately, but declaring that type admits every variant. Use separate types when the compiler must verify their propagation independently. Use variants and payloads for distinctions within one contract, and diagnostic details for information only the tooling needs. See [numeric errors](arithmetic.md#numeric-error-identities).

A [transparent error set](contracts.md#aliases) such as `errors ConfigError = FileError, ParseError` names an error set. A subset can propagate directly. Translating between abstract error types requires an explicit mapping. Expanding a public contract should reveal affected callers and newly incomplete matches.

Reject implicit discard of non-`Unit` values. `discard try parse_int(text)` propagates failure and drops the success value. The policy for an explicitly discarded, unhandled `Result` and for bound but unused results remains open. See [failure atomicity](memory.md) for mutable inputs and [checked array access](../compiler/ownership.md) for `Bounds`.

## Runtime faults · Draft

**Recover from expected failures. Expose broken assumptions.** The accepted core omits a public `panic` operation and a matching catch mechanism. A caller can reason about recoverable outcomes from the signature. A function with no `fails` clause can still diverge or encounter a host fault.

| Event | Boundary | Observable outcome |
| --- | --- | --- |
| An operation reports `Overflow` or `Bounds` | Panda call | A declared failure the caller can match or propagate |
| A [test assertion](../tooling/testing.md) evaluates to false | Isolated test case | The runner reports the failed check and stops that case |
| A backend invariant breaks or a host traps | Execution instance | The host stops the affected execution and reports a fault when possible |

An unproved assumption must retain a checked path. A compiled exhaustive match needs no user-written fallback. A missing case is a compile error. Test-only assertions cannot justify eliminating production checks.

An explicit [`main`](programs.md#entry-and-scripts) can handle a failure locally or propagate it under its own `fails` declaration. The host maps the final outcome to its exit protocol. A library cannot silently turn that failure into termination. An interrupted execution carries no general guarantee of stack unwinding, cleanup or rollback. An embedding host should discard affected state before serving another request. External effects may already have occurred.
