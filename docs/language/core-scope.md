# Panda language design

Panda is a statically typed, general-purpose language for people to read, agents to write and compilers to verify. A reader should be able to locate a call's inputs, mutation, failures and external effects without reading its implementation.

**Accepted** means a language decision. **Draft** marks a proposed rule or spelling. **Open** identifies a choice that still needs a decision. The [1.0 profile](../release-1.0.md) lists supported contracts and runnable tests. The [roadmap](../roadmap.md) defines the release gates. See the [1.0 design freeze](../freeze-1.0.md) for the implementation boundary. Examples may use target syntax before it ships. Statements shown without an enclosing function are function-body fragments.

## Where to find a rule

| Question | Design reference |
| --- | --- |
| How does a program start? | [Entry, scripts and standard library](programs.md) |
| How are values declared, changed and passed? | [Bindings, functions and calls](core.md) · [Ownership and failure atomicity](memory.md) |
| Who can construct, read or extend a type? | [Modules, visibility and construction](namespaces.md) |
| Which paths return a value? | [Control flow](control-flow.md) · [Recoverable failures](errors.md) |
| What does a conversion guarantee? | [Types](types.md) · [Conversions](numeric-conversions.md) · [Arithmetic](arithmetic.md) |
| What does a collection count and how are elements accessed? | [Collections and text](types.md#collections-and-text) |
| When are two types interchangeable? | [Identity](type-identity.md) · [Refinements](refinements.md) · [Validation](validation-errors.md) |
| How does a generic caller select behavior? | [Interfaces, type methods and associated declarations](interfaces.md) |
| Which implementations can be generated? | [Derivation](derivation.md) · [JSON](programs.md#json) |
| What can a callee require or promise? | [Function contracts](contracts.md) · [Capabilities](effects.md) |
| How do tools communicate and check intent? | [Style](style.md) · [Verification](../tooling/verification.md) · [Testing](../tooling/testing.md) |
| What can cross a module or host boundary? | [Module interfaces and execution contexts](../compiler/module-interfaces.md) |
| What must the compiler preserve across backends? | [Panda Intermediate Language](../compiler/pil.md) · [Self-hosting](../compiler/bootstrap.md) |

## Design principles

| Principle | Consequence |
| --- | --- |
| Optimize for reasoning, not typing. | Give agents explicit contracts and precise diagnostics. Readers can check the intent at the use site. |
| Every feature must earn its place. | Require a concrete use case, a checkable rule or a measurable benefit. |
| One concept, one idiom. One keyword, one responsibility. | The declaration selects the call form. Adding a shorthand also adds a permanent parsing and review decision. |
| Make computation visible, and side effects explicit. | Calls have parentheses. Field access reads data. Mutation and external calls have independent markers. |
| The view defines the unit. | The selected view determines which elements a traversal yields. Access uses methods, with no subscript syntax. |
| Length means the number of elements you iterate. | `length()` is O(1) and equals the number of elements in one complete traversal of the same unchanged value. Text requires an explicit view. |
| Collections report absence. Callers decide whether absence is failure. | A lookup with `get` returns an `Option`. Use `require` on that value to supply the error for a missing element. |
| Expressions by default. | A value-producing construct covers every normal exit. |
| Explicit contracts, local inference. | Infer local values inside the boundaries set by signatures. |
| Exact by default. Approximate by choice. | Integer and decimal arithmetic preserve exact results or report failure. Choose floor division, explicit rounding or floating-point arithmetic when appropriate. |
| Errors describe facts. Callers decide recovery. | Report the failed condition. Callers decide whether to propagate, translate or recover. |
| Separate what must be checked independently. | Give independently verifiable failures distinct type identities. Combine them in transparent error sets. |
| Names express intent. Types express guarantees. | A predicate name promises a Boolean success value. A command can also report a Boolean result. |
| Nothing important happens silently. | A discarded non-Unit result requires an explicit decision. |
| Safe defaults. Explicit expansion. | Bindings and fields start immutable. Visibility starts at the module. External effects start empty. |
| Make semantics explicit. Make costs observable. | Value independence survives optimization. Tools distinguish observed costs from static guarantees. |
| Optimize automatically. Guarantee explicitly. | A proof must hold before optional optimization. |
| Keep the language strict. Make the tools smart. | Diagnostics explain the mismatch. Repairs preserve contracts, permissions and evaluation order. |
| Correctness is mandatory. Quality is configurable. | Language errors block compilation. Projects can run quality checks separately. Lint itself has pass and fail outcomes. |
| One language, one style. One language, one project model. | A canonical formatter and package layout require no per-project dialect. |
| One source of truth, multiple representations. | Derive documentation, diagnostics, machine interfaces and reports from the same declarations. |
| One release, one verified ecosystem. | Verify the [compiler, documentation and editor bundles](../tooling/ecosystem.md) together at pinned revisions. |
| Generate what can be derived. Declare what cannot. | Extract mechanical facts and require explicit information where behavior is underdetermined. |
| Derive mechanics. Declare intent. | Only an explicit `derive` body requests a compiler-generated interface implementation. |
| One language, multiple execution contexts. | Reuse Panda syntax and types while enforcing the permissions of each execution stage. |
| Own the semantics. Reuse the machinery. | Panda defines the intermediate language and emits Wasm directly. LLVM is the long-term native code generator. |
| Every transformation must preserve meaning. | Check representation invariants and compare observable behavior across transformations and targets. |
| Panda should be good enough to build Panda. | A compiler written in Panda must eventually rebuild itself. |

## Migration from 0.4

| Earlier program | Supported spelling | Since |
| --- | --- | --- |
| Top-level script statements | Move execution into `fn main()`. Declare escaping failures and capabilities. | 0.5 |
| A new name on the left of `=` | Use `let n = 1`, `mut n = 1` or `const n = 1`. Bare assignment updates a writable binding. | 0.6 |
| Same-name rebinding | Choose a new name while the earlier binding remains visible. | 0.6 |
| Dropped non-Unit result | Consume the result or explicitly `discard` the value after handling failures. | 0.6 |
| `fn ready?() -> Bool` | Write `fn ready?()`. Other omitted success types mean `Unit`. | 0.6 |
| `fn scale(n: Int)` called as `scale(2)` | Call `scale(n: 2)`, or declare `fn scale(_ n: Int)` to keep the positional call. | 0.6 |
| `fn store(mut target: Int)` with positional calls | Use `store(target: mut x)` or declare `mut _ target: Int` to keep `store(mut x)`. | 0.6 |
| `Point(x, y)` | Spell `Point(x: x, y: y)` in declaration order. The formatter cannot infer fields or reorder calls. | 0.6 |
| Public records expose all fields and construction | Add `pub init` only for direct construction. Mark readable fields `pub` and writable fields `mut` independently. Use `pkg` for same-package access. | 0.6 |
| `src/math.panda` defines the `math` module | Move it to `src/math/square.panda` to preserve `use math.square`. All direct files in `src/` now share the root module. Imports remain file-local. | 0.6 |
| `demo.main.main` in a tool query | The root entry is `demo.main` in any direct file under `src/`. Imported declarations have stable directory-qualified names. | 0.6 |
| Final `_` in a closed enum match | Name every outer variant. Ignore individual payloads with `_`. | 0.6 |
| Test functions return `Bool` | Return `Unit` and use `assert(condition)`. Check every branch. A case without an executed assertion fails. | 0.6 |
| `match data.get(i)` with `Ok(x)` and `Err(_)` | Use `Some(x)` and `None`. The write operation `set!` still fails with `Bounds`. | 0.7 |
| `try data.get(i)` | Use `try data.get(i).require(Bounds)` to keep the old propagation policy. A caller may choose another error or locally handle absence. | 0.7 |
| A binding reuses a prelude function, primitive contract, type parameter or visible declaration | Choose a distinct name or qualify the imported member through its module. The same rule applies in scripts with and without imports. | 1.0 |

Refresh dependency locks with `panda pkg lock` after moving source files. Run `panda verify` on the library and each consumer. Review any change to evaluation order, failure sets or capability requirements. See the [cross-package example](../../examples/README.md#06-projects).

### Upgrade fixture

The [0.4 input](../../tests/fixtures/0.4) and the [current report](../../examples/0.4) have the same manifests. The [release check](../../tools/check-release.py) requires `E0205` at the old top-level `do` and `E0307` at the unlabeled calibration call. It applies the reviewed source changes above to a temporary copy, checks that the old lock is rejected without modification and runs `panda pkg lock` and `panda verify` in dependency order. The migrated program must produce the same lockfiles, Wasm bytes and observable results as a fresh copy. Repackage precompiled dependencies with the selected compiler and refresh downstream locks when moving across compiler versions.
