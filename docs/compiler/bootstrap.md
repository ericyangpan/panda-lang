# Self-hosting Panda

**Accepted goal.** A future Panda compiler must be able to compile its own Panda sources. The schedule and first target below are proposed. A fixed point on one supported target is the initial milestone. Full replacement of the runtime, linker, editor tools and package registry is outside that definition.

## Compiler boundary

The Rust seed lowers source to [checked PIL](pil.md). The [Wasm backend](../../src/wasm.rs) emits WebAssembly directly. The [native backend](llvm.md) emits LLVM IR directly from the same checked program. The seed build precompiles the SDK and embeds it in the compiler. An installed compiler can build Panda applications without Rust, Cargo or a C compiler. Rebuilding the seed itself requires the [source build tools](../tooling/installation.md#build-paths).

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

The [Panda component](../../examples/README.md#10-layout-scanner) splits one UTF-8 input into layout records. Its [line reader](../../examples/1.0/layout_scan/src/layout/line.panda) tracks quotes, escapes and comments. Its [scanner](../../examples/1.0/layout_scan/src/layout/scan.panda) keeps a stack of indentation widths and emits one token per call. Positions count source bytes. A line ending counts toward the next offset. A newline token points just after the last code byte. A dedent at EOF has an empty span.

Run `cargo test --locked --lib panda_layout_scanner`. The [comparison](../../src/lexer/layout_tests.rs) compiles the component, feeds it its own source and other fixtures, and compares the binary records with the [Rust lexer](../../src/lexer.rs). It covers CRLF, final lines without terminators, composed and decomposed Unicode spellings, comments inside strings, nested dedents, mismatched margins, invalid UTF-8 and limits. The [release corpus](../../tools/check-release.py) checks the same sample bytes and denied access on all three runners.

Only layout is recognized. The scanner assumes valid token spellings, leaves identifiers untouched and carries no symbol table. It accepts 65 nested indentation levels. It collects tokens in `Array[layout.Token]`, then allocates a byte buffer of exactly nine bytes per token including EOF. The comparison includes 8,192 input lines. A deeper block fails with `TooDeep`, inconsistent indentation with `BadIndent` and an out-of-range output size with `Bounds`. Each failure leaves the output absent.

### Panda front end

The [0.18 example](../../examples/README.md#018-panda-front-end) runs as a native program or a Wasm module. Its [lexer](../../examples/0.18/frontend/src/scan.panda) handles the tokens used in its own source, including continued strings and multiline argument lists. JSON literals are outside this example's grammar. Tokens refer to the original UTF-8 byte ranges, including escapes, suffixes and layout. Input goes through `read_stdin()`. Invalid UTF-8 and inputs exceeding 16 MiB fail with `InputError` before lexical analysis. The lexer enforces 65 indentation levels and 256 code tokens per logical line, excluding optional trailing commas. Each physical line has a separate token array so an error on a later line requires no rollback copy of the earlier lines.

[Identifier classification](../../examples/0.18/frontend/src/identifier.panda) uses a checked-in table of non-ASCII ranges derived from the locked Unicode properties. The table contains data only. Execution uses Panda for scalar decoding and lookup. Changing the pinned dependencies requires checking the table. To regenerate it, run `PANDA_UPDATE_UNICODE=1 cargo test --locked --lib panda_frontend_unicode_ranges`. The ordinary test compares each transition without writing to the checkout.

The [parser](../../examples/0.18/frontend/src/module.panda) accepts a sequence of top-level `const name = expression` declarations. Names consist of lower-case ASCII letters, digits and underscores, excluding reserved words and initial digits. This subset avoids Unicode normalization. The [expression parser](../../examples/0.18/frontend/src/expression.panda) builds a postorder tree for signed decimal integers, references, parentheses, unary minus, `+`, `-`, `*`, `/`, `//` and `%`. Its recursion limit is 64. The [resolver](../../examples/0.18/frontend/src/constants.panda) orders evaluation by dependencies and preserves declaration order in the output. Duplicate declarations, unknown names, cycles, overflow, zero divisors and inexact division carry byte spans. No binding or file is published for an invalid module.

The [Wasm writer](../../examples/0.18/frontend/src/wasm.panda) emits global and export sections using signed and unsigned LEB128. These modules have no imports or entry point. The writer packs a checked byte buffer and creates the requested file with an exact grant. The front end itself still depends on the Rust seed for compilation and a matching host for I/O. Its input language cannot express the front end's own functions, types or effects.

Run `cargo test --locked --lib panda_frontend`. The [seed comparisons](../../src/frontend_tests.rs) cover the front end's own source, valid and malformed token ranges, constant values and diagnostic spans, and byte equality with an independent Wasm encoder. The [release corpus](../../tools/check-release.py) runs the program on all three execution hosts and instantiates its output with Node.

The [file driver](../../examples/0.18/frontend/src/main.panda) accepts an ordered list of sources in either constant mode. An empty list selects stdin. Each file has its own lexer state, EOF token and byte offsets. The files share a declaration table and a dependency graph. A file diagnostic identifies its source, and Wasm export order follows the input list and declaration order. Read grants have no effect on that order. An omitted grant or invalid declaration prevents artifact creation.

### Requirements for a full compiler port

| Compiler work | Available to the component | Remaining needs |
| --- | --- | --- |
| Source and diagnostics | UTF-8 byte views, `text.from_utf8`, checked offsets, Unicode identifier classification and token spans | Raw binary input for malformed source diagnostics and identifier normalization |
| Parser and checker | Lexical analysis, integer constant expressions, dependency resolution and checked evaluation | Remaining grammar, project resolution and type checking written in Panda |
| Project driver | Multi-file constant modules, arguments, exact file reads, directory listing, one exact create grant, bounded generators and locked dependencies | Module discovery, relocatable paths, atomic updates and diagnostic output streams |
| Wasm writer | Checked byte buffers, views, exclusive creation and exported constant modules | Function bodies, complete encoding and validation, and deterministic linking of the seed's own modules |

The complete port must supply parsing, resolution, typing, lowering and code generation in Panda. Current compiler internals, the checked IR snapshot format and the sample front end and layout records have no public ABI guarantee.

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
