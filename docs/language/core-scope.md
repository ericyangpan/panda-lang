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

**Maximize end-to-end development efficiency.** Panda aims to reduce the total effort needed to turn intent into working software and keep it correct as requirements change. Every design must preserve correctness, safety and published guarantees.

Humans define intent. Agents implement. Compilers verify. The compiler checks declared contracts. Review and tests check whether those contracts and the resulting behavior match the intended outcome.

Compare alternatives on the same task and a follow-up change, using the same acceptance criteria. Account for human review time, agent token use and repair attempts, build and verification time, and the work of deploying changes and migrating callers.

Check for mistakes that still compile, such as two arguments of the same type silently changing roles after an API edit. The [agent benchmark](../tooling/agent-benchmark.md#successive-edits) illustrates how to check earlier behavior after each change.

The six principles below guide those decisions. The [compiler profile](../release-1.0.md) records which guarantees each version implements.

| Core principle | Design test |
| --- | --- |
| A small language with powerful composition. | Build new behavior from ordinary types, functions and libraries. Introduce complexity only where a program needs the extra control. Check each abstraction in isolation, in a container and across a module boundary. |
| Optimize for reasoning, not typing. | A reader should be able to identify each declaration and understand a call from its signature and use. Diagnostics should tell an agent which obligation failed and where it came from. |
| Explicit contracts, local inference. | Authors declare public requirements and implementation intent. The compiler infers local types and checks the obligations of each body against its declaration. A caller should be able to determine eligibility from the published contract. |
| Value semantics by default. | Ordinary values are independent. Mutation requires permission along the whole access path. Borrowing, transfer and exclusive storage give programs finer control when they need it. |
| Make computation visible, and side effects explicit. | Field reads access data. Calls have parentheses. Mark writes, recoverable failure propagation and external interaction independently. Environments grant authority. |
| Every transformation must preserve meaning. | Derivation, specialization, optimization and code generation must preserve selected implementations, results, evaluation order, failure and commit behavior, effects and promised cost bounds. |

### Applying the principles

- **Every feature must earn its place.** Prefer composition. A new rule needs a concrete use case and a guarantee or measurable benefit that existing mechanisms cannot reliably deliver. [Standard library authors](../roadmap.md#development-versions) should be able to express the same public contracts as other library authors.
- **One concept, one idiom. One keyword, one responsibility.** **One binding model for all calls.** The [declaration](core.md#signatures-and-calls) determines where labels are required and which arguments can be omitted. Labels may skip defaults in declaration order. The same role can occur in several positions. For example, `mut` grants write access on a binding, a field or a parameter. Preserve a distinction if it changes evaluation order, as a [pipeline snapshot](core.md#expressions-closures-and-pipelines) can.
- **Names express intent. Types express guarantees.** Resolve a name within its scope and explicit view before checking a use. A predicate promises Boolean success. A command can also report a Boolean result. See [calls](core.md#signatures-and-calls) and [names](namespaces.md#name-resolution).
- **Safe defaults. Explicit expansion.** Bindings and fields start immutable. Visibility starts at the module. External requirements start empty. The absence of a cost restriction gives no cost guarantee.
- **Expressions by default.** A value-producing construct covers every normal exit. [Control flow](control-flow.md) defines which results must agree.
- **Nothing important happens silently.** Callers decide how to handle [absence and failures](errors.md). Track independently checkable failures separately. Make discards explicit and preserve pending result obligations. [Exact arithmetic](arithmetic.md) reports loss of precision. A [collection view](types.md#collections-and-text) determines its counting unit.
- **Declare the contract. Infer the obligations.** Keep constraints close to what they constrain. Require explicit [implementation intent](interfaces.md). [Derivation](derivation.md) supplies mechanics and checks every field under the same contracts.
- **Make semantics explicit. Make costs observable.** Distinguish measured cost from an explicit [resource guarantee](memory.md#storage-cost-contracts). Prove a declared guarantee before optional optimization.

### Tooling and release criteria

- **Keep the language strict. Make the tools smart.** Language errors block compilation. Projects can run quality checks separately. The [verification commands](../tooling/verification.md) apply fixed rules to each selected stage. Safe repairs preserve contracts, permissions and evaluation order.
- **One language, one style. One language, one project model.** The [formatter](style.md) and [project layout](../compiler/projects.md) have canonical rules.
- **One source of truth, multiple representations.** Generate documentation, diagnostics and machine-readable views from checked declarations. Each [execution context](../compiler/module-interfaces.md#one-language-multiple-execution-contexts) has its own authority.
- **One release, one verified ecosystem.** Verify the [compiler, documentation and editor bundles](../tooling/ecosystem.md) together at pinned revisions. Check behavior against independent expectations.
- **Own the semantics. Reuse the machinery.** Panda defines [PIL](../compiler/pil.md) and emits Wasm or [LLVM IR](../compiler/llvm.md) directly. [Self-hosting](../compiler/bootstrap.md) is a separate goal.

## Migration from 0.4

| Earlier program | Supported spelling | Since |
| --- | --- | --- |
| Top-level script statements | Move execution into `fn main()`. Declare escaping failures and capabilities. | 0.5 |
| A new name on the left of `=` | Use `let n = 1`, `mut n = 1` or `const n = 1`. Bare assignment updates a writable binding. | 0.6 |
| Same-name rebinding | Choose a new name while the earlier binding remains visible. | 0.6 |
| Dropped non-Unit result | Consume the result or explicitly `discard` the value after handling failures. | 0.6 |
| `fn ready?() -> Bool` | Write `fn ready?()`. Other omitted success types mean `Unit`. | 0.6 |
| `fn scale(_ n: Int)` | Declare `fn scale(n: Int)`. Both `scale(2)` and `scale(n: 2)` bind the same input. | Current |
| A required label on `fn store(mut target: Int)` | Declare `fn store(*, mut target: Int)` to require `store(target: mut x)`. Without `*`, `store(mut x)` also works. | Current |
| A placeholder for a default argument | Omit the argument and label the next supplied value, as in `connect(host, timeout: 60)`. | Current |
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

The [0.4 input](../../tests/fixtures/0.4) and the [current report](../../examples/0.4) have the same manifests. The [release check](../../tools/check-release.py) requires `E0205` at the old top-level `do` and `E1001` at the old calibration test’s `Bool` result. It applies the reviewed source changes above to a temporary copy, checks that the old lock is rejected without modification and runs `panda pkg lock` and `panda verify` in dependency order. The migrated program must produce the same lockfiles, Wasm bytes and observable results as a fresh copy. Repackage precompiled dependencies with the selected compiler and refresh downstream locks when moving across compiler versions.
