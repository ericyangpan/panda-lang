# Recoverable failures

## Contracts · Accepted

A function declares its success result with `-> T`, its recoverable errors with `fails` and its external capabilities with `uses`, in that order. Normal completion yields a success value without an explicit `Ok`. `fail error` exits the current function. `try` extracts success or returns the failure to the caller. The enclosing contract must cover every propagated error. No exception stack unwinding is required.

The [0.1 subset](../compiler/wasm-mvp.md) implements `Overflow`, `fail Overflow`, `try` and exhaustive immediate result matching. [0.2](../compiler/contracts.md) adds user-defined error enums, unions and stored results. Strings, generic declarations and payload-bearing user variants below illustrate the broader design.

```panda
fn parse_age(text: String) -> Int
  fails ParseError, InvalidAge

  age = try parse_int(text)
  if age < 0 or age > 150
    fail InvalidAge(age)
  age
```

`InvalidAge` is a domain error. The [validation proposal](validation-errors.md) describes `Invalid[T]` for constrained constructors. A trailing `?` is reserved for predicate names.

| Call | Example |
| --- | --- |
| Pure | `amount = total(items)` |
| Pure and fallible | `age = try parse_age(text)` |
| External | `now = do clock.now()` |
| External and fallible | `text = try do file.read_text(path)` |

## Local handling

```panda
port = match parse_int(text)
  Ok(n)  -> n
  Err(_) -> 8080
```

An exhaustive match can supply a fallback, log an error or translate it. A handled failure adds no propagation requirement. External effects remain visible.

```panda
config = match do load_config(path)
  Ok(value)  -> value
  Err(error) ->
    do log.warn(error)
    Config.default()
```

## Results as values · Implemented subset

`Result[T, E]` holds a completed success or failure. The built-in result type supports immutable local bindings, parameters and returns. [Readings](../../examples/0.2/readings.panda) demonstrates recovery from two failure types. The following generic declarations are draft notation. `Option[T]` represents absence.

```panda
type Option[T]
  Some(value)
  None

type Result[T, E]
  Ok(value: T)
  Err(error: E)
```

For `parse_int` returning `Int` and declaring `fails ParseError`, `r = parse_int(text)` would retain `Result[Int, ParseError]`. A later match could inspect it. `n = try parse_int(text)` instead binds an `Int` or exits.

```panda
fn load_previous_result(id: JobId) -> Result[Report, JobError]
  fails DatabaseError
  uses Database.Read

  try do database.read_result(id)
```

Here `try` handles the current read. A stored job result remains a separate value. Two layers of failure must remain distinguishable.

## Composition and diagnostics · Draft

A [transparent alias](type-identity.md) such as `alias ConfigError = FileError | ParseError` names an error set. A subset can propagate directly. Translating between abstract error types requires an explicit mapping. Expanding a public contract should reveal affected callers and newly incomplete matches.

Checks should cover dropped results and results bound but never inspected. Open questions include explicit dismissal, option unwrapping, error union identity, cleanup, panics and bounds failures. See [failure atomicity](memory.md) for mutable inputs.
