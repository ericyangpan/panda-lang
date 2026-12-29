# Panda language design

Panda is a statically typed, general-purpose language for people to read, agents to write and compilers to verify. A reader should be able to locate a call's inputs, mutation, failures and external effects without reading its implementation.

**Accepted** means a language decision. **Draft** marks a proposed rule or spelling. **Open** identifies a choice that still needs a decision. The [versioned compiler guides](../compiler/projects.md) describe runnable subsets. The [roadmap](../roadmap.md) assigns acceptance tests to future releases. See the [1.0 design freeze](../freeze-1.0.md) for the implementation boundary. Examples may use target syntax before it ships. Statements shown without an enclosing function are function-body fragments.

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
| Generate what can be derived. Declare what cannot. | Extract mechanical facts and require explicit information where behavior is underdetermined. |
| Derive mechanics. Declare intent. | Only an explicit `derive` body requests a compiler-generated interface implementation. |
| One language, multiple execution contexts. | Reuse Panda syntax and types while enforcing the permissions of each execution stage. |
| Own the semantics. Reuse the machinery. | Panda defines the intermediate language and emits Wasm directly. LLVM is the long-term native code generator. |
| Every transformation must preserve meaning. | Check representation invariants and compare observable behavior across transformations and targets. |
| Panda should be good enough to build Panda. | A compiler written in Panda must eventually rebuild itself. |

## Migration from 0.4

| 0.4 behavior | Accepted target or planned change |
| --- | --- |
| A new name on the left of `=` introduces a binding. | Require `let` or `mut`. An unknown assignment target is an error. |
| A predicate explicitly declares `-> Bool`. | The `?` suffix supplies the Boolean success contract. |
| Functions and record construction take positional arguments. | Functions follow declared labels. Record construction always uses full labels in declaration order. |
| Direct source files under `src/` are modules. | Each source directory is one module. Files share the module's private declarations. |
| Public records expose their fields and construction. | Type, constructor and field visibility are independent. Fields also carry write permission. |
| `data.get(i)` returns `Result[Int, Bounds]`. | Use `data.get(i)` for optional access and `try data.get(i).require(Bounds)` to preserve bounds propagation. See [collection access](types.md#collection-access). |
| Top-level script code is the entry. | Require an explicit `fn main()` for scripts and applications. Declare any escaping failures and external requirements. |
| Ordinary enum matches can end in `_`. | Name every outer variant of a closed enum. Payload wildcards remain legal. |
| Tests return `Bool`. | Migrate the runner, templates and cases together to `Unit` and `assert`. |
| The checker knows a fixed set of effect names. | Resolve platform identities and distinguish abstract calls from underlying requirements. |

When migrating a program, update its declarations, callers, fixtures, documentation examples and machine contracts together. Treat a change to an effect bound or evaluation order as a semantic change.
