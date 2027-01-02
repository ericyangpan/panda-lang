# Panda 1.0 design freeze

**Scope.** The 1.0 design fixes the observable rules below. The [0.4 compiler](compiler/projects.md) is the implementation baseline. The [roadmap](roadmap.md) defines release evidence. A rule can be accepted before it ships.

**1.0 is a promise of stability, not completeness.** Stable behavior needs a specified contract and executable evidence. An example using future syntax is not evidence of support. Versioned 0.1–0.4 guides describe their own releases. For target behavior use the linked language rules and the resolutions here. Keep draft syntax, library names and suggested implementation techniques out of compatibility claims until tested and documented.

## Frozen rules and acceptance

| Area | Contract to preserve | First acceptance evidence |
| --- | --- | --- |
| [Entry](language/programs.md#entry-and-scripts) | Single-file scripts and applications require explicit `fn main()`, `Unit` success, optional `fails` and `uses`. No top-level execution. Imports never initialize applications. | 0.5 runs both forms once. Reject missing entry on run, mixed forms and undeclared propagation. Test an escaping error and a library with no entry. |
| [Bindings and calls](language/core.md) | Immutable `let`, writable `mut`, compile-time `const`, no live shadowing, parentheses, ordered arguments, required labels after `*`, constant parameter defaults, `@`, `!`, predicate `?`, named closure parameters, value capture, `=>`, one `$` per pipeline stage. | 0.6 checks all call sites and templates. Verify evaluation order, no double evaluation, invalid labels, receiver writes and non-`Unit` consumption. |
| [Modules and construction](language/namespaces.md) | One directory per module. Resolve names before checking contracts. Module-private by default, independent `pkg` and `pub` access, field mutability, constructor visibility and constant defaults. No shorthand. | 0.6 exercises sibling files, a submodule and an external package. Reject stale constructors and inaccessible fields. |
| [Expressions and matches](language/control-flow.md) | Cover normal exits. `loop` can yield a value, `for` and `while` need `else` for value-producing natural exits. Name each outer variant of a closed enum. A single payload takes an optional label unless declared after `*`. Multiple payloads require ordered labels. | 0.6 checks control flow and closed matches. 0.7 checks generic payloads, nested coverage and `Ok(None)` as a missing case. |
| [Failures](language/errors.md) and [memory](language/memory.md) | `fails` governs escaping failures. Ordinary return of a stored `Err` commits ordinary mutable inputs. `try` propagates one layer. Preserve value independence and failure atomicity. No implicit heap exhaustion in `fails` or public `panic`. | Preserve 0.4 rollback, move, view and storage cases throughout. 0.7 compares failing exit with successful return of a failed result and verifies `forbids HeapAlloc` before optional optimizations. |
| [Collections and text](language/types.md#collections-and-text) | Valid UTF-8. Explicit counting units. No `String.length()` or subscripts. `length()` is O(1). `get` returns `Option` and `require` supplies a caller-selected error. | 0.5 checks text I/O. 0.7 migrates lookup and verifies traversal, boundary positions, nested absence and explicit propagation. |
| [Numbers](language/arithmetic.md) and [refinements](language/validation-errors.md) | Signed 64-bit `Int`, binary64 `Float`, 128-bit `Decimal` with 34 significant digits. Lossless implicit conversions, exact integer and decimal division, floor `//`, separate `InexactDivision` and `PrecisionLoss`. Nominal `type`, transparent `alias`, `Invalid[T]`. | 0.7 exercises conversions, literal versus bound values, negative operands, ties, overflow and validation. |
| [Contracts](language/contracts.md) and [authority](language/effects.md) | Pure by default. `do` marks an external call. `errors`, `effects` and `restrictions` are transparent sets. `within` bounds implementations and associated effects. No permission duplication in `main` or `Panda.toml`. | 0.7 checks cost evidence. 0.8 distinguishes possession, declared requirements and host grants. Trace `Payment` to `Network` without granting direct access. |
| [Interfaces](language/interfaces.md) and [derive](language/derivation.md) | Explicit `extend … as …`, type-level behavior, `Self`, interface values and constrained generics. An explicit `derive` body requests synthesis. JSON derivation requires every field to be `pub`. Derived decoding also requires `pub init`. | 0.8 checks separate codec directions, invalid requests, field paths and public visibility. 0.9 compares exported representation changes. |
| [Testing](tooling/testing.md) and [agent tools](tooling/verification.md) | `Unit` and executed assertions, reproducible counterexamples, executable documentation, separate lint, canonical formatting, read-only verification and contract-preserving repairs. | 0.6 migrates test discovery and all templates. 0.7 exercises properties and docs. Keep diagnostic codes, locations and schemas consistent at every stage. |
| [PIL](compiler/pil.md), [interfaces and FFI](compiler/module-interfaces.md) | Typed, readable and verifiable compiler IR. Direct Wasm and a native path. Generate module views from checked source. Validate external evidence and isolate build authority. | Preserve backend parity throughout. 0.9 checks precompiled consumers, trust failures and bounded generation. 1.0 checks clean rebuilds and the [bootstrap seed](compiler/bootstrap.md). |

## Cross-cutting decisions

| Potential conflict | Resolution for implementation |
| --- | --- |
| A file is a script in 0.4 but becomes part of a package later | Change packaging without changing the entry. Migrate legacy execution in 0.5. The 0.6 root directory owns the entry regardless of which sibling file declares it. |
| `main` can fail but tests must finish with `Unit` | The application host handles a declared escaping error. Tests handle expected failures in the test and assert their outcome. Neither the test runner nor imports invoke `main`. |
| `get` changes after assertion tests migrate | In 0.6 keep matching the installed `Result` lookup. In 0.7 migrate the caller and signature together. Use `require(Bounds)` only where the old failure was intended. |
| A public type has private state or a private constructor | `pub type` never grants construction. No automatic JSON direction with hidden fields. A publicly readable record without `pub init` can derive only encoding. |
| JSON keys arrive out of order | Validate keys and values, then construct in declaration order. Unknown data never grants access or bypasses a refinement. |
| A body changed but the signature looks unchanged | Compare effective failure sets, capability paths, cost guarantees and derived wire shape. Keep artifact ABI compatibility separate from source compatibility. |
| Debug and release produce different proofs | Base language acceptance on mandatory checks. A proof from optional optimization cannot legalize a rejected program. Compare observable results and failures across builds. |

## Decisions with working defaults

These are implementation choices for the continuous task. They are **not frozen language guarantees**. Use them to unblock dependent work. Test and identify each public choice in the supported subset before stabilization. If changing a default alters source compatibility, authority or wire behavior, report that difference explicitly.

| Area | Working default | Required check |
| --- | --- | --- |
| Entry and library surface | Use [the program profile](language/programs.md). Keep the first prelude small and fixed. Select one public spelling for each standard operation. | No implicit effects. Verify single-file and package behavior, exit status, stderr and stdout separately. |
| Module imports and implementations | File-local imports, module-wide declarations. Keep new interface implementations in the type's defining module until cross-module ownership is specified. | Importing a helper in one file does not silently introduce names in its siblings. |
| Errors and assertions | Disallow discarding an unhandled `Result`. Allow explicit discard of a successful payload after propagation. Start with test-only assertions. | Exercise unused results, failed assertions, no executed assertions and unexpected traps separately. |
| Numeric representation | Start with the [candidate decimal scale](language/types.md#decimals), explicit half-even rounding for a requested scale and the [floating-point candidate cases](language/arithmetic.md#numeric-error-identities). Keep `Float` nonfinite conversions separate from precision loss. | Publish exact scale bounds, rounding modes, failure identities and conversion cases. No implied cross-version bit layout. |
| JSON data policy | Use the [typed JSON cases](language/programs.md#json). Keep missing keys, explicit null, defaults, duplicate keys and invalid supplied values distinct in the decoder. | Document the optional-field encoding and unknown-key policy. Test exact integers above 2⁵³. |
| Toolchain formats | Use one versioned checked module model and a documented target adapter. Keep PIL private to compiler tools. | Reject stale metadata, wrong target, incompatible ABI, unauthorized host requests and malformed IR. |

## Outside the freeze

Leave unresolved extensions outside the stable subset unless separately specified and verified. These include custom derivation, field configuration, arbitrary macros, a general PIL interpreter, custom resource restrictions, unbounded compile-time execution, arbitrary FFI, public registry distribution and concurrency. Operator overloading remains constrained to pure computation if implemented. General operator declaration syntax, additional capture modes, dynamic JSON APIs and extra derivable interfaces are open.

[Self-hosting](compiler/bootstrap.md) is a long-term goal. 1.0 supplies a reproducible seed, fixtures and the list of missing host or language capabilities. A complete port does not block 1.0. The [native code generator](compiler/llvm.md) is an implementation detail.
