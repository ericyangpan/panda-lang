# Self-hosting Panda

**Accepted goal.** A future Panda compiler must be able to compile its own Panda sources. The schedule and first target below are proposed. A fixed point on one supported target is the initial milestone. Full replacement of the runtime, linker, editor tools and package registry is outside that definition.

## Compiler boundary

The Rust seed lowers source to [checked PIL](pil.md). The [Wasm backend](../../src/wasm.rs) emits WebAssembly directly. The [native backend](../../src/native.rs) emits Rust and the [driver](../../src/main.rs) invokes `rustc`, normally using LLVM. A future direct LLVM backend can share Panda's semantic checks. No direct LLVM dependency is required for the initial bootstrap.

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

### Layout scanner

The [Panda component](../../examples/README.md#10-layout-scanner) splits one UTF-8 input into layout records. Its [line reader](../../examples/1.0/layout_scan/src/layout/line.pnd) tracks quotes, escapes and comments. Its [scanner](../../examples/1.0/layout_scan/src/layout/scan.pnd) keeps a stack of indentation widths and emits one token per call. Positions count source bytes. A line ending counts toward the next offset. A newline token points just after the last code byte. A dedent at EOF has an empty span.

Run `cargo test --locked --lib panda_layout_scanner`. The [comparison](../../src/lexer/layout_tests.rs) compiles the component, feeds it its own source and other fixtures, and compares the binary records with the [Rust lexer](../../src/lexer.rs). It covers CRLF, final lines without terminators, composed and decomposed Unicode spellings, comments inside strings, nested dedents, mismatched margins, invalid UTF-8 and limits. The [release corpus](../../tools/check-release.py) checks the same sample bytes and denied access on all three runners.

Only layout is recognized. The scanner assumes valid token spellings, leaves identifiers untouched and carries no symbol table. It accepts 65 nested indentation levels. It collects tokens in `Array[layout.Token]`, then allocates a byte buffer of exactly nine bytes per token including EOF. The comparison includes 8,192 input lines. A deeper block fails with `TooDeep`, inconsistent indentation with `BadIndent` and an out-of-range output size with `Bounds`. Each failure leaves the output absent.

### Requirements for a full compiler port

| Compiler work | Available to the component | Remaining needs |
| --- | --- | --- |
| Source and diagnostics | Strings, byte views, checked offsets, integer arrays, records, enums, `fails` and explicit errors | Raw binary input for malformed source diagnostics, Unicode identifier classification and normalization |
| Parser and checker | Methods across files, package access, generic data, pattern matching, growable token arrays and ordered maps | Full token classification, a parser and type checking written in Panda |
| Project driver | Exact read and create grants for one file each, bounded generators, locked dependencies | Arguments, multiple declared inputs, directory enumeration, relocatable paths, atomic updates and diagnostic output streams |
| Wasm writer | Checked byte buffers, views and exclusive binary creation | Growable binary sinks, complete encoding and validation, and deterministic linking of the seed's own modules |

The complete port must supply parsing, resolution, typing, lowering and code generation in Panda. Current compiler internals, the checked IR snapshot format and the sample layout records have no public ABI guarantee.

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
