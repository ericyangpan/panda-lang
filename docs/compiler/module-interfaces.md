# Module interfaces, external libraries and execution contexts

**Accepted direction.** Generate what can be derived. Declare what cannot. The [project compiler](projects.md) checks source packages and a portable subset of precompiled libraries. Platform bindings and execution contexts have separate trust boundaries.

## One interface model

A checked module exposes a typed contract independent of the language implementing it. Derive each ordinary module interface from its checked `.panda` declarations. A public API listing, agent JSON, documentation and compiler metadata are views of that model. If a standalone interface file is emitted, its extension is `.pandai`. It is not an alternate source extension or a manually maintained companion to each source file.

| Implementation | Source of interface information |
| --- | --- |
| Panda source | Checked declarations, contracts and `##` documentation |
| Precompiled Panda package | Versioned interface from the producer, tied to the compatible artifact |
| C or Rust library | Extracted ABI, reviewed semantic mappings and an adapter |
| Wasm component | Component signatures, explicit semantic mappings and validated imports |
| Platform operations | Interfaces supplied by a trusted target SDK |

**Read contracts to use. Read implementations to change.** The public view identifies qualified names, visibility, construction rights, visible fields and defaults, type identities, refinements, parameter labels and order, label requirements, evaluated defaults, access modes, results, failures, effects, resource guarantees, generic constraints, implementations and associated bindings. Include the underlying capability bounds needed for [effect reporting](../language/effects.md#entry-points-and-reporting).

A downstream checker can validate calls without implementation source. Check visibility separately for the public and package views. Code generation can additionally require layout, destruction rules, validation entry points or generic bodies. Keep those separate from public member lookup. A private field can affect layout without becoming readable. A declaration alone cannot satisfy a missing implementation at link time.

For each explicit function or method parameter, `name` carries the external label, `labelRequired` records the `*` boundary and the optional `default` contains the folded constant in Panda syntax. The implicit receiver has neither a label requirement nor a default. Internal parameter names and references to private constants stay in the defining module.

Compare semantic contracts separately from documentation, code and ABI. A doc-only edit updates documentation. A changed external label, a moved `*` boundary or a different default changes the public contract. Renaming an internal binding or replacing a default with an equivalent constant preserves it. An implementation-only change can still invalidate inlining, specialization or the resolved host requirements.

## Portable libraries

`panda pkg pack` checks a self-contained library against its exact lock and writes a new directory. Start in a fresh working directory with the release CLI on `PATH`.

```sh
panda init numbers --lib
panda pkg pack numbers -o numbers-bin
panda init consumer
cd consumer
panda pkg add numbers --path ../numbers-bin --version '^0.1'
cat > src/main.panda <<'PANDA'
use numbers.math.square

fn main()
  fails Overflow
  uses Console

  do print(try square(12))
PANDA
panda verify
panda run --locked
panda inspect numbers.math.square --json --locked
```

The application prints `144`. Only the two files in `numbers-bin` need to accompany the consumer. A package directory cannot mix a precompiled pair with source. Installing an invalid dependency leaves the manifest and lock unchanged. A changed implementation requires a lock refresh, even with the same public signature.

| File | Contents and compatibility |
| --- | --- |
| `Panda.pandai` | Format 1 JSON. The package identity, SemVer, compiler version, portable target `panda-pil`, ABI `pil-values-1`, object digest and public symbols. Each symbol uses the same contract as `panda doc --json`. Optional documentation and underlying host effects accompany it. Public source locations in a consumer refer to the interface keys. |
| `Panda.pandao` | Compiler-private portable [PIL](pil.md) object. The contract digest binds identities, public contracts and host effects. Typed instructions refer to local slots, function indices, record layouts and field ordinals. Documentation changes leave the object untouched. |

The checker verifies both SHA-256 digests and requires the producer's exact compiler version, target and ABI. It resolves the portable operations in isolation, checks ordinary Panda rules and requires that the checked instruction tree reproduce the object. Linking relocates the operations into the consumer and rechecks contracts, access and ownership before either backend emits code. A digest identifies content. It cannot authenticate a publisher. Private labels and parameter bindings are erased. Shipped literals, layouts and algorithms remain inspectable.

The portable profile accepts self-contained modules, functions, instance and type-level methods, record layouts, scalar defaults, `Int`, `Float`, `Bool`, `String`, `Unit`, assignments, direct calls, conditionals, checked arithmetic, `try`, `fail`, built-in errors, plain closed enums, exhaustive matches on a single enum, `Console` printing and proven `HeapAlloc` restrictions. The object also carries explicit [JSON derivation](../language/derivation.md) requests for eligible records. Each direction is independently checked and regenerated when the object links. Wire fields and defaults remain in the public contract. Cross-module references in one package resolve through ordinary imports with the original access levels. The linker relocates enum cases by declaration and ordinal. Hidden member names stay out of the object. [Library fixtures](../../tests/projects/archives.rs) check the same calibration errors and account balances before and after removing the producer source. Tests remain with the producer. Use source dependencies for open generics, payload enums, third-party imports, conflicting short import names, loops, collection operations and unsupported call targets. Oversized or unsupported bodies fail packaging. Each file is limited to 16 MiB. A package can contain up to 256 modules with at most 64 directory levels and a combined interface mapping of 64 MiB.

The [archive tests](../../tests/projects/archives.rs) delete the producer before building, exercise private layout and failed write-back, compare with a clean source build and reject malformed operations, stale contracts and incompatible artifacts.

## Foreign function interfaces

**Describe relationships. Implement logic in code.** Applications use ordinary imports and calls. The initial language has no declaration keywords `effect`, `host` or `extern` and no general `unsafe` escape. Reuse Panda's module interface for the safe API. A binding package owns the mapping to native calls. No separate general-purpose interface language is required.

| Concern | Derived by tools | Explicit information or evidence |
| --- | --- | --- |
| ABI | Symbol declarations, parameter order, target widths, signedness, pointer levels, qualifiers, layout and calling convention where known | Target, library identity, compatible version and any unresolved ABI details |
| Memory | Declared parameter shapes | Buffer/length pairs, capacity, written length, retention, aliasing, ownership transfer and release |
| Failures | Names and values of available status constants | Success cases, error mapping, unknown codes and cleanup before a failure escapes |
| Effects and costs | Requirements visible in checked code and known imports | Reviewed bounds for opaque operations, provenance and enforcement mechanism |

A declaration cannot certify its own native implementation. Verify the resolved binding identity and version, ABI, effect and failure contract against an independently trusted source. Reject unresolved symbols, incompatible artifacts, absent evidence for a claimed guarantee and unknown effects treated as pure. A package cannot authorize itself by choosing a name or setting a metadata flag.

### General C bindings

[Value bindings](foreign-bindings.md) use a generated adapter and a separate process for each call. `panda pkg bind` creates an ordinary checked dependency. `uses Native` declares the requirement and `--allow-native` selects the trusted host executable.

### Native zlib

The [SDK package](../../sdk/zlib/Panda.pandai) exposes two functions. Add it with `panda pkg add zlib --path ../adapter` after copying the `sdk/zlib` directory next to the project as `adapter`. Commit the resulting lock with the manifest. A checkout already includes a [locked example](../../examples/0.9/compression/src/main.panda).

```panda
use zlib

fn main()
  fails zlib.CompressionError
  uses Console

  let data = try zlib.compress("Panda 🐼".bytes(), level: 6)
  let text = try zlib.decompress(data.view(), capacity: 10)
  do print(text.length())
```

Both calls accept `View[Byte]` and return an owned `Buffer[Byte]`. The second argument is a labeled `Int`. The stream uses the zlib wrapper. A successful decode must consume exactly one complete stream. The functions may allocate and have no external effects. The [plan](../../sdk/zlib/Panda.pandao) binds a borrowed, non-retained view for one call and private caller-owned output committed only on success.

| `CompressionError` variant | Meaning |
| --- | --- |
| `InvalidLevel` | The compression level falls outside −1 through 9. Use −1 for the library default. |
| `InvalidLength` | A negative capacity or an input, output capacity or worst-case compression bound above 16 MiB. |
| `OutputTooSmall` | The destination cannot hold the decoded bytes. A zero capacity admits an empty result. |
| `InvalidData` | Invalid or incomplete compressed data, including trailing bytes. |
| `LibraryFailure` | Incompatible runtime, invalid reported length, failed allocation within zlib or another unexpected status. |

On macOS and Linux, `panda build --target native` links the precompiled adapter against system `libz` from 1.2.9 through 1.x. Building the Panda compiler with zlib support requires compatible `zlib.h` headers. Applications use the [native build tools](../tooling/installation.md#native-build-requirements) and do not compile the adapter. Check the selected dependencies with `panda inspect main --json`. `hostRequirements.nativeLibraries` lists the adapter, target, platforms, compatible versions and reachable C symbols. Wasm execution, profiling, tests requiring Wasm and Wasm builds reject a checked call with `E0701`. An unused package alone imposes no link requirement.

The compiler pins the adapter identity, plan digest and contract independently of the project lock. Dependencies cannot select arbitrary compiler flags, source files or link targets. The embedded [C boundary](../../sdk/bridge/zlib.c) checks function signatures, type sizes, runtime version and compile flags. The [runtime wrapper](../../sdk/llvm/zlib.c) borrows the input for the call and owns private output storage. It checks the reported length and discards partial writes. Native code shares process memory. The host compiler, linker, headers and loaded system library must be trusted. ABI validation cannot enforce a hostile library's behavior.

[Integration tests](../../tests/projects/ffi.rs) cover tampered plans, cost enforcement, diagnostics and recovery. Run `python3 tools/check-zlib.py --panda target/release/panda` for two-way exchange with Python and hand-encoded DEFLATE stored blocks. Add `--bridge` to compile and run the separate reference bridge tests.

Use generated adapters for known patterns. Implement multi-step protocols, callbacks and complex lifetime management in reviewed code. Keep native pointers and allocator-specific cleanup behind that boundary. A signature cannot prevent an in-process library from corrupting memory or performing undeclared I/O. Where isolation is required, use a separate instance or process with controlled imports, memory and resource limits. Report the trust basis separately from the public API.

## One language, multiple execution contexts

Panda syntax, types and module interfaces can serve several stages. Each stage has its own allowed inputs, resource limits and authority. The current implementation supports constant folding, checked SDK bindings, explicit package generation and application execution. General build planning is a design candidate.

| Context | Product | Boundary to check |
| --- | --- | --- |
| Constant evaluation | A typed constant | Deterministic, bounded evaluation under target semantics. No ambient external input. |
| Declarative FFI | A typed description of relationships | Validate symbol references and ownership obligations before generating adapters. |
| Build planning | A plan of declared inputs, outputs and actions | Validate the plan before granting build-time operations. Installing a dependency grants no script permissions. |
| Code generation | Source or structured declarations | Track inputs, restrict output locations and run normal checks on generated code. |
| Application | Wasm module or native executable | Check language contracts and let the host enforce the actual grants. |

The package manifest carries package identity and dependencies. Installing, resolving, checking, testing or building a package never runs its generator.

### Bounded source generation

`panda pkg generate [<directory>] --input <filename> [--json]` runs a project's [generate.panda](../../examples/0.9/features/generate.panda) as a standalone Panda program. It requires an exact lock and only imports standard modules. The generator runs in a fresh embedded Wasm instance, including for applications that will eventually target native code.

```sh
panda pkg generate examples/0.9/features --input options.json --json
panda verify examples/0.9/features
panda run examples/0.9/features --locked
```

For the [sample input](../../examples/0.9/features/options.json) the program prints `logging enabled`. The generator decodes the JSON into a typed record and selects one of two fixed declarations. Treat the generator and its data as build inputs. Review generated code before running it. Type checking does not establish its intended behavior.

| Resource | Grant or bound |
| --- | --- |
| Generator and input | Two UTF-8 regular files of at most 1 MiB each. The input has a portable ASCII name in the package root. Paths, links, project metadata and Panda sources are excluded. |
| File reads | `try do fs.read("options.json")` and `try do fs.read_bytes("options.json")` read the same declared UTF-8 snapshot as text or bytes. Another spelling aborts generation even if the generator handles `fs.FileError`. |
| Console | `do print(...)` appends one line of source. Standard input, the process console, network, other capabilities and direct writes are unavailable. |
| Execution | 5,000,000 Wasm fuel units, 16 MiB linear memory, 8 MiB cumulative file and JSON input budget including one byte per operation. These are invocation limits. Host compilation and checking run separately. |
| Output | At most 256 KiB before formatting. The only destination is `src/generated.panda`. |

The CLI formats nonempty output, stamps it with the body digest and checks the full package including the proposed source. It rechecks the project, lock, script and data before installing the file. A trap, escaped failure, invalid declaration or concurrent edit cancels publication. Handwritten or edited output is protected. An unchanged result keeps its existing file. The marker detects edits and provides no authentication. Source under `src/` follows the ordinary module, visibility, lint, test and compilation rules.

The [generation tests](../../tests/projects/generation.rs) compare independently generated files and Wasm bytes, run the consumer on three hosts and exercise resource and publication failures.
