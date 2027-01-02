# Property and documentation tests

## Properties

**Specify properties. Discover counterexamples.** Property testing belongs in Panda's official test tooling. A property states a relationship that must hold across inputs. A failing run should return a concrete, replayable counterexample.

## Test files and discovery

Keep module tests beside the implementation in `src/<name>_test.panda`, for example [events_test.panda](../../sdk/gui/src/events_test.panda) beside [events.panda](../../sdk/gui/src/events.panda). Sibling files share private declarations and have separate imports. This filename is an organization convention. The test runner discovers free functions named `test_*` in every source file of the root package. It does not scan a package-level `tests/` directory. A directory under `src/` defines another module with its own visibility boundary.

Reserve `test_` for test entries, including in files that contain production code. A free function named `test_connection` is discovered even when declared `pub`. If its result is `Int`, `panda test` and `panda verify` reject its signature with `E1001`. A compatible entry that never asserts is reported as `unchecked`. Methods do not participate in this naming rule. Use a name such as `check_connection` for an ordinary operation.

## Test entry contract

Every test entry returns `Unit`, written by omitting the result type. A case passes only when it completes normally and at least one assertion ran, directly or in a helper. Each generated input starts with a fresh assertion count. Predicates can return `Bool` for reuse in assertions. The runner never interprets a predicate's return value as a test verdict.

[Panda projects](../compiler/projects.md#tests-and-documentation) use zero-argument `test_` functions for fixed cases. Test discovery rejects legacy `-> Bool` entries with `E1001` at the result type. Preserve each branch when migrating to assertions. Neither `fmt` nor `fix` rewrites a verdict.

| Status | Condition | Evidence |
| --- | --- | --- |
| `passed` | Normal completion after checks | A positive `assertions` count |
| `assertionFailed` | A check evaluated to false | `failureLocation` and `expression` identify the full assertion in its defining file |
| `unchecked` | Normal completion without a check | Zero assertions |
| `trap` | Unexpected runtime termination, including exhausted test fuel | The runtime error and number of checks already executed |

Every result carries `name`, `kind`, `passed`, `location`, `caseCount`, `status` and `assertions`. Failure results include `error`. Test discovery errors precede execution and use the diagnostic envelope. [Runner tests](../../tests/projects/verification.rs) check helper locations, isolation, legacy signatures and production reachability.

## One runner, two independent choices

| Question | Choices |
| --- | --- |
| Where does the test live? | A source module or an executable example in declaration documentation |
| Who supplies its inputs? | The author supplies fixed cases or the runner generates cases for a property |

A unit test isolates a unit of behavior. Both fixed cases and generated cases can test that unit. A documentation test keeps a published example executable. Use self-contained fixed examples in docs and generated cases in source modules.

- Fixed tests take no parameters. A parameterized `test_` function opts into generation. Parameters must be immutable `Bool` or `Int` values. Unsupported signatures fail discovery with `E1001`.
- Preserve the current effect and failure rules. A property may inspect a failed operation with `match`. An unexpected trap fails that case. Generation and replay belong to the runner, so a property can remain a pure function.
- Discover executable Panda blocks in `##` documentation. Check them against the public API and report errors at the original source lines. Only an explicit test invocation runs examples. Generating or reading documentation never executes them.
- Use one result format and one test command. Identify the source location, test kind and case count. Keep existing tests reproducible and isolate generated cases from each other.

## Executable examples

Use a fenced block marked `panda` in an attached `##` comment. The block contains statements, without a function header or entry. Each block gets a fresh scope with the public names of the documented module. It cannot see private or `pkg` declarations, imports from the surrounding file or the locals of a previous example. Ordinary constructor, field and method visibility rules apply.

See the [word counter](../../examples/0.7/word_count/src/main.panda). `panda test` and `panda verify` run examples attached to public declarations in the root package, including public members. A documentation result uses `kind: "documentation"` and a name such as `word_count.frequencies#1`. Numbering starts at one per declaration. A compile error in an example produces `E1003` at its source range and includes the underlying diagnostic identity. An unclosed Panda fence is an error. Other fenced languages are ignored.

Examples follow the same purity, assertion and failure rules as fixed tests. `panda doc` renders source comments without executing or compiling their code blocks. Examples never change the production API, imports, dependencies or entry.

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

The [batch rollback test](../../examples/0.4/report/src/batch/batch.panda) has three distinct failure sites. The runner can distinguish unexpected success, a changed reading and a failed inspection. The test uses a local mutable value, so it needs no external capability.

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

Production assertions and [termination semantics](../language/errors.md#runtime-faults) remain open. Recoverable input errors continue to use [typed failures](../language/errors.md).

## Example · Floor division

The [integer division design](../language/arithmetic.md) specifies floor rounding. A public example can show how a coordinate of −1 belongs to tile −1, at offset 1, for tiles of width 2. Fixed regression cases should include both divisor signs, exact multiples, zero divisors and the separate failure behavior of `Int.min // -1` and `Int.min % -1`.

The [calculator](../../examples/0.7/calculator/src/main.panda) checks that every generated signed integer gives remainder 0 or 1 for divisor 2.

```panda
fn test_mod_two(a: Int)
  match (a % 2)
    Ok(r) -> assert(r == 0 or r == 1)
    Err(_) -> assert(false)
```

For the full quotient and remainder pair, test reconstruction and the signed remainder bounds together. A truncating implementation can satisfy reconstruction for every input. The pair `(-1, 2)` distinguishes it from floor division.

Use a wider, independent arithmetic reference for the full-domain reconstruction check. For `Int.min // 3`, the product of the quotient and 3 falls one below `Int.min`, even though the final sum fits. An ordinary checked `Int` assertion would fail inside the test itself. Check exceptional inputs separately against their declared outcomes.

## Example · Integer extrema

For `math.min(a, b)`, check that the result is one of the inputs and that it is at most both inputs. A constant `Int.min` passes the second condition alone. Always returning the first argument passes the first condition alone. Two calls with a zero second argument can exercise both branches of a comparison while missing a mistaken comparison against zero. The [standard library properties](../../tests/fixtures/standard_properties.panda) check both obligations with generated inputs and also cover maxima, signed midpoints and magnitudes.

## Counterexamples and replay

`panda test --seed 42 --json` selects a 64-bit unsigned seed. The default for `test` and `verify` is 0. Generator version 1 exhausts Boolean tuples up to seven arguments. Other properties run 128 cases, starting with integer extrema, zero, both signs and mixed positions, then using SplitMix64. Each property starts from the same seed and is independent of test order. A failing case ends that property. Other tests still run.

For a passing property `assertions` counts all checks. For a failure it counts the checks executed by the reported case. `caseCount` counts the original cases up to and including any failure. Each case and each reduction runs with fresh Wasm memory, fuel and assertion state.

```panda
fn test_sign(x: Int, enabled: Bool)
  if x > 9
    assert(x < 10)
  else
    assert(true)
```

In a package named `demo`, this intentionally false property fails first at `Int.max`. The result includes `originalInput`, the reduced `counterexample` and a `replay` argument. Values and the seed are decimal or Boolean strings so JSON consumers retain all 64 bits.

```sh
panda test --replay demo.test_sign=10,false --json
```

Replay selects one property and exactly one input, even after the generator changes. It checks arity, parameter types and integer bounds. `--replay` and `--seed` are mutually exclusive. Copy the replay argument into the project containing the test.

Reduction tries zero and smaller magnitudes, with at most 256 additional executions. It must preserve the same failing assertion range or an unchecked completion. A trap has no reliable assertion site, so the exact original case is retained. A reduced case need not be globally minimal.

Keep reviewed counterexamples as fixed regression tests. The runner never rewrites a property or its expected result.

A passing run covers the cases exercised. Only an exhaustive run over a stated finite domain establishes coverage of that entire domain. Test results never grant the compiler permission to remove failure handling.

The [SDK audit](sdk-audit.md) measures source lines and branch outcomes and replays targeted mutations against the same corpus.
