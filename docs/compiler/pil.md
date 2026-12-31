# Panda Intermediate Language

PIL is a typed compiler intermediate language with independent semantics, a readable deterministic form and a verifier. Compiler tests and migration tools can construct, parse and check versioned PIL. Applications use `.panda` source and [module interfaces](module-interfaces.md). A PIL dump has no public source or ABI compatibility promise. Instruction spelling, file extension and CLI options remain open.

## Compiler boundary

**Own the semantics. Reuse the machinery.** Panda owns language analysis, transformation and direct Wasm emission. LLVM is the long-term native code generator. The [checked expression tree](../../src/ir.rs) is shared by [ownership analysis](../../src/ownership.rs), the [Wasm emitter](../../src/wasm.rs) and the [Rust emitter](../../src/native.rs). Native builds currently invoke `rustc`. Direct LLVM integration and a complete IR rewrite are outside the prerequisites for [1.0](../roadmap.md#10--stable-supported-subset).

## Verification

**Every transformation must preserve meaning.** Preserve the order of observable operations, success values, escaping failures, permitted mutations, external requirements and explicit cost guarantees. Storage reuse and instruction selection can vary within those bounds.

- Retain typed values, resolved identities, source ranges, explicit control flow including failure exits, access modes, ownership, cleanup and write-back obligations. Keep the applicable contracts available when checking a call.
- Separate mandatory checks from optional optimization. Reject an invalid use after move even when optimization could eliminate that use. Verify that lowering preserves guarantees such as `forbids HeapAlloc`, including implicit operations.
- Check definitions, uses, branch arguments, exits and resource lifetimes. For ordinary mutable values, expose updates to the caller only on success. For an exclusive borrowed buffer, reject a possible in-place write followed by an escaping failure. See [failure atomicity](ownership.md#failure-atomicity).
- Preserve the source locations and witness path needed for [agent diagnostics](../tooling/agent-interface.md). A verifier failure caused by a compiler transformation is a compiler defect. Report the failing transformation separately from user errors.

The [verifier](../../src/pil.rs) runs after lowering, after ownership and before each backend. It validates field paths and access, calls and write-backs, branch coverage, numeric interval witnesses, effect and error bounds, public allocation guarantees and host imports. A borrowed operand can only flow into an operation that accepts a loan. After ownership the verifier also reconstructs the control-flow graph, checks [dominance of initializers](../../src/ownership/definitions.rs), repeats move, view and failure checks, and matches cleanup against owned storage. `E0703` reports the failed pass. Source-level errors keep their own codes.

[Corruption tests](../../tests/pil.rs) exercise deliberately invalid transformations. A verifier can accept a well-typed subtraction accidentally substituted for addition. Compare expected results, errors, mutations and effects across backends and optimization settings. During [self-hosting](bootstrap.md), compare normalized dumps only at equivalent stages with the same representation version. Retain the independent corpus and deterministic rebuild checks.

## Compiler snapshots

The experimental Rust API in [`panda_lang::pil`](../../src/pil/snapshot.rs) exposes version 1 JSON snapshots. `dump` verifies a checked module and emits UTF-8 with deterministic field and index order. A function index resolves to its contract, locals, owned storage, borrowed views and typed body. Decimal bits use 32 hexadecimal digits. Stack selection, pointer addresses and host file paths are absent.

`parse` reads the version and builds a borrowed index over the snapshot. `function(i)` returns the original JSON for one function. `verify_against` repeats validation of a trusted reference module and requires its complete canonical bytes, including the final newline. This catches a change from addition to subtraction even if both programs type-check. No executable code, native binding or grant can be loaded from a snapshot. Use the separate [portable library format](module-interfaces.md#portable-libraries) to link checked package implementations.

## Execution contexts

**Accepted scope.** Defer a standalone PIL interpreter beyond 1.0. Verifying an instruction does not require executing arbitrary user code.

Panda uses a small constant evaluator and the Wasm execution path.

| Context | Execution | Acceptance example |
| --- | --- | --- |
| Required constants | The compiler evaluates a documented subset of typed expressions with target semantics and bounded work. No ambient inputs or arbitrary calls. | Check signed floor division against runtime behavior. Reject an unhandled overflow at the expression. An optional fold must leave a runtime failure observable. |
| Unit, property and documentation tests | The runner selects tests, supplies cases, shrinks failures and reports locations. Wasm executes each case with fresh state. | Reproduce a failing input, keep assertion failures distinct from traps and run shared behavior fixtures on native where supported. |
| [Source generation](module-interfaces.md#bounded-source-generation) | A restricted Wasm instance consumes a declared input and returns staged source. The host checks grants, paths, resource budgets and results before applying changes. | Refuse undeclared reads, bound nontermination and output size, preserve old outputs on failure and reproduce bytes with the same inputs. |

The [test runner](../../src/project/test.rs) isolates Wasm instances. The [console host](../../src/host.rs) runs trusted applications without execution budgets. The [generator host](../../src/host/generate.rs) adds fuel, memory, host input and output limits. A dependency gains no authority from installation. General build plans and cross-compilation remain outside this profile.

Consider a dedicated interpreter if required compile-time programs outgrow the expression subset, if measurements justify another execution path, or if independent reference execution catches backend defects that are difficult to test otherwise.
