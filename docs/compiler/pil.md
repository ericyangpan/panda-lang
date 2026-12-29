# Panda Intermediate Language

**Accepted direction.** PIL is a typed compiler intermediate language with independent semantics, a readable deterministic form and a verifier. Compiler tests and migration tools can construct, parse and check versioned PIL. Applications use `.pnd` source and [module interfaces](module-interfaces.md). A PIL dump has no public source or ABI compatibility promise. Instruction spelling, file extension and CLI options remain open.

## Compiler boundary

**Own the semantics. Reuse the machinery.** Panda owns language analysis, transformation and direct Wasm emission. LLVM is the long-term native code generator. The 0.4 [checked expression tree](../../src/ir.rs), [ownership analysis](../../src/ownership.rs), [Wasm emitter](../../src/wasm.rs) and [Rust emitter](../../src/native.rs) are the starting point. Native builds currently invoke `rustc`. Direct LLVM integration and a complete IR rewrite are outside the prerequisites for [1.0](../roadmap.md#10--stable-supported-subset).

## Verification

**Every transformation must preserve meaning.** Preserve the order of observable operations, success values, escaping failures, permitted mutations, external requirements and explicit cost guarantees. Storage reuse and instruction selection can vary within those bounds.

- Retain typed values, resolved identities, source ranges, explicit control flow including failure exits, access modes, ownership, cleanup and write-back obligations. Keep the applicable contracts available when checking a call.
- Separate mandatory checks from optional optimization. Reject an invalid use after move even when optimization could eliminate that use. Verify that lowering preserves guarantees such as `forbids HeapAlloc`, including implicit operations.
- Check definitions, uses, branch arguments, exits and resource lifetimes. For ordinary mutable values, expose updates to the caller only on success. For an exclusive borrowed buffer, reject a possible in-place write followed by an escaping failure. See [failure atomicity](ownership.md#failure-atomicity).
- Preserve the source locations and witness path needed for [agent diagnostics](../tooling/agent-interface.md). A verifier failure caused by a compiler transformation is a compiler defect. Report the failing transformation separately from user errors.

Test valid and deliberately invalid PIL. A verifier can accept a well-typed subtraction accidentally substituted for addition. Compare expected results, errors, mutations and effects across backends and optimization settings. During [self-hosting](bootstrap.md), compare normalized dumps only at equivalent stages with the same representation version. Retain the independent corpus and deterministic rebuild checks.

## Execution contexts

**Accepted scope.** Defer a standalone PIL interpreter beyond 1.0. Verifying an instruction does not require executing arbitrary user code.

**Draft.** The proposed 1.0 design uses a small constant evaluator and the existing Wasm execution path.

| Context | Execution | Acceptance example |
| --- | --- | --- |
| Required constants | The compiler evaluates a documented subset of typed expressions with target semantics and bounded work. No ambient inputs or arbitrary calls. | Check signed floor division against runtime behavior. Reject an unhandled overflow at the expression. An optional fold must leave a runtime failure observable. |
| Unit, property and documentation tests | The runner selects tests, supplies cases, shrinks failures and reports locations. Wasm executes each case with fresh state. | Reproduce a failing input, keep assertion failures distinct from traps and run shared behavior fixtures on native where supported. |
| Build planning and generation | A restricted Wasm instance consumes declared inputs and returns a plan or staged outputs. The host checks grants, paths, resource budgets and results before applying changes. | Refuse undeclared reads, bound nontermination and output size, preserve old outputs on failure and reproduce bytes with the same inputs. |

The [0.4 test runner](../../src/project/test.rs) already isolates Wasm instances. The [console host](../../src/host.rs) has unbounded resource use. A build host must define its own imports, memory and work budgets, limits on host operations and output policy. A dependency gains no authority from installation. Cross-compilation uses the declared target for target-dependent facts.

Consider a dedicated interpreter if required compile-time programs outgrow the expression subset, if measurements justify another execution path, or if independent reference execution catches backend defects that are difficult to test otherwise.
