# Property and documentation tests

## Design direction · Accepted

**Specify properties. Discover counterexamples.** Property testing belongs in Panda's official test tooling. A property states a relationship that must hold across inputs. A failing run should return a concrete, replayable counterexample.

## Test entry contract

Every test entry returns `Unit`, written by omitting the result type. A case passes only when it completes normally and at least one assertion ran, directly or in a helper. Each generated input starts with a fresh assertion count. Predicates can return `Bool` for reuse in assertions. The runner never interprets a predicate's return value as a test verdict.

[Panda projects](../compiler/projects.md#tests-and-documentation) use zero-argument `test_` functions for fixed cases. Test discovery rejects legacy `-> Bool` entries with `E1001` at the result type. Preserve each branch when migrating to assertions. Neither `fmt` nor `fix` rewrites a verdict.

| Status | Condition | Evidence |
| --- | --- | --- |
| `passed` | Normal completion after checks | A positive `assertions` count |
| `assertionFailed` | A check evaluated to false | `failureLocation` and `expression` identify the full assertion in its defining file |
| `unchecked` | Normal completion without a check | Zero assertions |
| `trap` | Unexpected runtime termination, including exhausted test fuel | The runtime error and number of checks already executed |

Every result carries `name`, `kind`, `passed`, `location`, `status` and `assertions`. Failure results include `error`. Test discovery errors precede execution and use the diagnostic envelope. [Runner tests](../../tests/projects/verification.rs) check helper locations, isolation, legacy signatures and production reachability.

## One runner, two independent choices · Draft

| Question | Choices |
| --- | --- |
| Where does the test live? | A source module or an executable example in declaration documentation |
| Who supplies its inputs? | The author supplies fixed cases or the runner generates cases for a property |

A unit test isolates a unit of behavior. Both fixed cases and generated cases can test that unit. A documentation test keeps a published example executable. Start with self-contained fixed examples in docs and generated cases in source modules.

- Fixed tests take no parameters. A parameterized `test_` function opts into generation in this proposal. Start with `Bool` and `Int`. Reject unsupported parameter types during test discovery. Never silently skip a property.
- Preserve the current effect and failure rules. A property may inspect a failed operation with `match`. An unexpected trap fails that case. Generation and replay belong to the runner, so a property can remain a pure function.
- Discover executable Panda blocks in `##` documentation. Check them against the public API and report errors at the original source lines. Only an explicit test invocation runs examples. Generating or reading documentation never executes them.
- Use one result format and one test command. Identify the source location, test kind and case count. Keep existing tests reproducible and isolate generated cases from each other.

## Assertions

`assert(_ condition: Bool)` is a test function returning `Unit`. A call evaluates its argument once. The compiler checks calls through helpers and closures. The runner records the site, including the source file and original UTF-8 byte range. Code reachable from a production entry, a public or package-visible API, or a separate production helper cannot depend on an assertion.

For a square operation that can fail with `Overflow`, the test can match the failure before checking the verdict.

```panda
fn test_square_overflow()
  let overflowed = match square(Int.max)
    Ok(_)  -> false
    Err(_) -> true

  assert(overflowed)
```

The [batch rollback test](../../examples/0.4/report/src/batch/batch.pnd) has three distinct failure sites. The runner can distinguish unexpected success, a changed reading and a failed inspection. The test uses a local mutable value, so it needs no external capability.

```panda
fn test_rollback()
  mut data = [7, Int.max]

  match normalize(readings: mut data)
    Ok(_) -> assert(false)
    Err(_) ->
      match data.get(0)
        Some(n) -> assert(n == 7)
        None -> assert(false)
```

- An expected recoverable failure is ordinary data for `match`. A false assertion ends the current case immediately. It cannot become `Err`, be caught by a caller's `match` or enter a function's `fails` set.
- A case that completes normally without executing an assertion is reported as unchecked and fails the run.
- Distinguish a false assertion, an unchecked case and an unexpected runtime trap. Record the failed expression and source location. Evaluate operands once and preserve short-circuit behavior. Shrinking must reproduce the same failed check, including its location, rather than accepting an unrelated trap.
- The runner can continue in a fresh instance. Discarding a failed instance does not imply a rollback guarantee for assertions or undo external effects.

Production assertions and [termination semantics](../language/errors.md#runtime-faults--draft) remain open. Recoverable input errors continue to use [typed failures](../language/errors.md).

## Example · Floor division · Draft

The [integer division design](../language/arithmetic.md) specifies floor rounding. A public example can show how a coordinate of −1 belongs to tile −1, at offset 1, for tiles of width 2. Fixed regression cases should include both divisor signs, exact multiples, zero divisors and the separate failure behavior of `Int.min // -1` and `Int.min % -1`.

This proposed test uses future modulo syntax. Every generated signed integer should give remainder 0 or 1 for divisor 2.

```panda
fn test_mod_two(a: Int)
  match (a % 2)
    Ok(r)  -> assert(r == 0 or r == 1)
    Err(_) -> assert(false)
```

For the full quotient and remainder pair, test reconstruction and the signed remainder bounds together. A truncating implementation can satisfy reconstruction for every input. The pair `(-1, 2)` distinguishes it from floor division.

Use a wider, independent arithmetic reference for the full-domain reconstruction check. For `Int.min // 3`, the product of the quotient and 3 falls one below `Int.min`, even though the final sum fits. An ordinary checked `Int` assertion would fail inside the test itself. Check exceptional inputs separately against their declared outcomes.

## Counterexamples and replay · Draft

1. Exercise boundary values and sign combinations deliberately, then generate additional cases from a reproducible seed. Report exhausted generation budgets separately from passing tests.
2. On failure, reduce the input while preserving its domain and the failing condition. Keep the original and reduced cases. A reduced case need not be globally minimal.
3. Include the property name, exact inputs, seed, generator version, source location and observed failure in machine-readable results. Support replay from the concrete input even if generation changes.
4. Allow a reviewed counterexample to become a fixed regression test. Never rewrite the property, discard failing inputs or change expected results automatically.

A passing run covers the cases exercised. Only an exhaustive run over a stated finite domain establishes coverage of that entire domain. Test results never grant the compiler permission to remove failure handling.
