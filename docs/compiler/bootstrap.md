# Self-hosting Panda

**Accepted goal.** A future Panda compiler must be able to compile its own Panda sources. The schedule and first target below are proposed. A fixed point on one supported target is the initial milestone. Full replacement of the runtime, linker, editor tools and package registry is outside that definition.

## Compiler boundary

The 0.4 compiler is written in Rust. It lowers source to [checked IR](../../src/ir.rs). The [Wasm backend](../../src/wasm.rs) emits WebAssembly directly. The [native backend](../../src/native.rs) emits Rust and the [driver](../../src/main.rs) invokes `rustc`, normally using LLVM. A future direct LLVM backend can share Panda's semantic checks. No direct LLVM dependency is required for the initial bootstrap.

The proposed first target is deterministic Wasm. A documented external host may provide file access, memory, process arguments and output. The Panda implementation must perform parsing, module resolution, checking, IR construction and code generation for the language subset it uses. Delegating those stages to the seed compiler does not qualify. A build that shells out to the Rust Panda compiler also fails the gate.

## Preparation through 1.0

| Stage | Evidence of readiness |
| --- | --- |
| 0.5 | Preserve UTF-8 source bytes through I/O. Locate malformed inputs by byte offset. |
| 0.6 | Split a compiler component across files. Check visibility and stable qualified names. |
| 0.7 | Represent tokens, trees, diagnostics and symbol tables with collections and typed results. Round-trip binary bytes including NUL. |
| 0.8 | Read source modules and write artifacts with explicit capabilities. Test malformed inputs without terminating the runner. |
| 0.9 | Load versioned interfaces. Reject incompatible inputs. Demonstrate a deterministic build plan with declared dependencies. |
| 1.0 | Preserve a reproducible seed build and a conformance corpus. Document the compiler's required language subset and any missing host operations. |

Before the full port, a Panda lexer or parser can run against the Rust implementation's fixtures. Compare tokens, spans and rejection cases, including NFC-equivalent identifiers. This is a component milestone. Self-hosting still requires the complete build below.

## Post-1.0 acceptance

Pin the source revision `S`, target, flags, dependencies, SDK, host ABI and source ordering. Record the seed's provenance, build instructions and artifact digest. Retain a documented way to rebuild the seed from source.

| Build | Inputs | Output | Required check |
| --- | --- | --- | --- |
| Stage 0 | Known-good Rust implementation and its locked toolchain | `C0` | Builds from a clean checkout and passes the baseline corpus |
| Stage 1 | `C0` compiling `S` | `C1.wasm` | A compiler written in Panda that compiles an independent sample |
| Stage 2 | `C1` compiling the same `S` | `C2.wasm` | Build succeeds without access to `C0` or its frontend libraries |
| Stage 3 | `C2` compiling the same `S` in another clean directory | `C3.wasm` | Byte-identical to `C2.wasm` with the pinned deterministic settings |

Run stages 2 and 3 without cached compiler objects or an installed fallback compiler. Compare the accepted and rejected corpus under `C1` and `C2` with the seed's expected behavior, including execution, failure paths, diagnostics and exported contracts. Test a changed source fixture to rule out replaying cached outputs. Keep stage logs, binary digests and the first differing output on failure. A reproducible artifact alone cannot establish compiler correctness.

A bootstrap release needs both the fixed point and the semantic checks. Continue distributing a known-good seed until a clean rebuild and rollback have been exercised on the supported host.
