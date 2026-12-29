# Module interfaces, external libraries and execution contexts

**Accepted direction.** Generate what can be derived. Declare what cannot. The [0.4 project compiler](projects.md) checks source packages. The architecture below specifies future boundaries. The artifact encoding, binding format and build APIs remain open.

## One interface model

A checked module exposes a typed contract independent of the language implementing it. Derive each ordinary module interface from its checked `.pnd` declarations. A public API listing, agent JSON, documentation and compiler metadata are views of that model. If a standalone interface file is emitted, its extension is `.pndi`. It is not an alternate source extension or a manually maintained companion to each source file.

| Implementation | Source of interface information |
| --- | --- |
| Panda source | Checked declarations, contracts and `##` documentation |
| Precompiled Panda package | Versioned interface from the producer, tied to the compatible artifact |
| C or Rust library | Extracted ABI, reviewed semantic mappings and an adapter |
| Wasm component | Component signatures, explicit semantic mappings and validated imports |
| Platform operations | Interfaces supplied by a trusted target SDK |

**Read contracts to use. Read implementations to change.** The public view identifies qualified names, visibility, construction rights, visible fields and defaults, type identities, refinements, parameter labels and order, access modes, results, failures, effects, resource guarantees, generic constraints, implementations and associated bindings. Include the underlying capability bounds needed for [effect reporting](../language/effects.md#entry-points-and-reporting).

A downstream checker can validate calls without implementation source. Check visibility separately for the public and package views. Code generation can additionally require layout, destruction rules, validation entry points or generic bodies. Keep those separate from public member lookup. A private field can affect layout without becoming readable. A declaration alone cannot satisfy a missing implementation at link time.

Compare semantic contracts separately from documentation, code and ABI. A doc-only edit updates documentation. A new public label invalidates affected calls. An implementation-only change can still invalidate inlining, specialization or the resolved host requirements.

## Foreign function interfaces

**Describe relationships. Implement logic in code.** Applications use ordinary imports and calls. The initial language has no declaration keywords `effect`, `host` or `extern` and no general `unsafe` escape. Reuse Panda's module interface for the safe API. A binding package owns the mapping to native calls. No separate general-purpose interface language is required.

| Concern | Derived by tools | Explicit information or evidence |
| --- | --- | --- |
| ABI | Symbol declarations, parameter order, target widths, signedness, pointer levels, qualifiers, layout and calling convention where known | Target, library identity, compatible version and any unresolved ABI details |
| Memory | Declared parameter shapes | Buffer/length pairs, capacity, written length, retention, aliasing, ownership transfer and release |
| Failures | Names and values of available status constants | Success cases, error mapping, unknown codes and cleanup before a failure escapes |
| Effects and costs | Requirements visible in checked code and known imports | Reviewed bounds for opaque operations, provenance and enforcement mechanism |

A declaration cannot certify its own native implementation. Verify the resolved binding identity and version, ABI, effect and failure contract against an independently trusted source. Reject unresolved symbols, incompatible artifacts, absent evidence for a claimed guarantee and unknown effects treated as pure. A package cannot authorize itself by choosing a name or setting a metadata flag.

**Example target.** A safe zlib adapter can expose `compress(_ data: View[Byte]) -> Buffer[Byte]` with `fails CompressionError`. For `compress2`, derive the input byte count, check conversions and the output bound for the target, then supply private destination storage and its capacity. Treat the reported length as untrusted. On success transfer only initialized bytes. On error release the private output and translate the status. A partial write never escapes through a caller's mutable buffer. A no-retention claim needs evidence before borrowing across the boundary. A library that allocates cannot promise `forbids HeapAlloc`.

Use generated adapters for known patterns. Implement multi-step protocols, callbacks and complex lifetime management in reviewed code. Keep native pointers and allocator-specific cleanup behind that boundary. A signature cannot prevent an in-process library from corrupting memory or performing undeclared I/O. Where isolation is required, use a separate instance or process with controlled imports, memory and resource limits. Report the trust basis separately from the public API.

## One language, multiple execution contexts

Panda syntax, types and module interfaces can serve several stages. Each stage has its own allowed inputs, resource limits and authority. The following execution mechanisms are design candidates.

| Context | Product | Boundary to check |
| --- | --- | --- |
| Constant evaluation | A typed constant | Deterministic, bounded evaluation under target semantics. No ambient external input. |
| Declarative FFI | A typed description of relationships | Validate symbol references and ownership obligations before generating adapters. |
| Build planning | A plan of declared inputs, outputs and actions | Validate the plan before granting build-time operations. Installing a dependency grants no script permissions. |
| Code generation | Source or structured declarations | Track inputs, restrict output locations and run normal checks on generated code. |
| Application | Wasm module or native executable | Check language contracts and let the host enforce the actual grants. |

The package manifest continues to carry package identity and dependencies. A Panda build API may produce declarative plans. The filename, API and execution engine remain open. Neither arbitrary macros nor unrestricted build-time I/O are prerequisites for the first usable release.
