# Programs, standard library and JSON

The [0.5 project guide](../compiler/projects.md) describes the executable compiler. This page defines the target for implementation and distinguishes working defaults from confirmed rules. Examples use post-migration syntax.

## Entry and scripts

**Accepted design.** Use one explicit `fn main()` for executable source. A single file needs no manifest. A package uses its root module, conventionally `src/main.pnd`. The 0.5 package entry lives in `src/main.pnd`. In the 0.6 directory model the root module owns the declaration, so moving it between sibling source files preserves its identity. An imported module cannot supply an implicit entry.

```panda
fn main()
  uses Console

  do print("Hello, Panda!")
```

- The entry returns `Unit` on success and can declare `fails` and `uses`. The 1.0 implementation profile uses a private, zero-argument, non-generic function. A program needs exactly one entry. Reject unsupported signatures, duplicate roots, executable statements outside functions and runtime global `let` or `mut` bindings. Permit imports, declarations and compile-time `const` values at module level.
- A library can be checked, documented, tested and consumed without an entry. Trying to run a library must diagnose a missing entry. Checking, importing, deriving, generating documentation and running tests never start the application. A test entry is selected only by the test runner.
- Apply the same `fails`, `uses`, `forbids`, `try` and `do` rules as for ordinary functions. [Entry requirements](effects.md#entry-points-and-reporting) are explicit. There is no `within` on `main` and no permission list in `Panda.toml`. A visible name grants no authority.
- The 0.5 CLI returns zero on success and nonzero on an escaping declared failure. Keep application stdout intact. Report a safe error identity on stderr without automatically printing payloads. A handled failure can end normally. Host reports distinguish an escaping error, a denied operation and a runtime trap. A backend must never silently convert them into a successful empty run.
- The [0.5 reference program](../compiler/first-programs.md) handles its own input failures. Other entries can propagate declared failures. Migrate earlier scripts, templates and generated source with the removal of top-level execution.

## Standard library

**Working defaults.** Resolve `std` through the toolchain using the ordinary [module and import rules](namespaces.md). The initial implementation can supply intrinsics through checked platform interfaces. Keep package-specific additions explicit. No project can redefine the prelude or shadow a preloaded binding.

| Surface | Target responsibility |
| --- | --- |
| `std.core`, `std.collections` | Value types, `Option`, `Result`, collection types and common failures |
| `std.text`, `std.math` | Explicit text views, normalization and numeric helpers |
| `std.io`, `std.fs`, `std.path` | Standard streams, file access and pure path operations |
| `std.process`, `std.time` | Host arguments, environment and clock through explicit capabilities |
| `std.json` | Pure typed codecs and a candidate dynamic value model |
| `std.testing` | Assertions, properties and replay support |
| `std.effects`, `std.restrictions` | Trusted primitive identities and resource restrictions |

Start with core types and variants, common collection types, `Overflow`, `Bounds`, `Console` and `print` in the prelude. Make `assert` available in test contexts. Use explicit imports for additional modules and capabilities. The 0.5 example's `read_stdin()` is a provisional API. Expose one canonical spelling per operation at stabilization. Agree on an exact tested export list before marking the prelude stable. Module names do not imply a complete library in 1.0.

### Host-backed standard modules

Import `std.fs` or `std.net` in the source file that uses it. Grouped imports of individual members also work. A standalone file may import standard modules. The namespace `std` is reserved for the toolchain. These operations require `do`, a covering `uses` declaration and ordinary failure handling.

| Operation | Success | Failure | Requirement |
| --- | --- | --- | --- |
| `fs.read("config.json")` | Exact UTF-8 text | `fs.FileError` | `FileSystem.Read` |
| `fs.create("artifact.bin", data: bytes.view())` | `Unit` | `fs.FileError` | `FileSystem.Write` |
| `net.request("sample-order")` | Host-supplied text | `net.NetworkError` | `Network` |

The embedded runner, [Node host](../../tools/run-wasm.mjs) and native executable accept the same per-run options. With no grant, the operation fails. `--allow-read config.json` permits that exact spelling relative to the host working directory. `./config.json` is a different request. Supply one ordinary file. A final symlink, directory, invalid UTF-8, excess over 16 MiB or read error yields `FileError`. The host chooses the path. Use trusted input directories. This check does not isolate the executable from the operating system or protect against a hostile filesystem.

`--allow-create artifact.bin` authorizes one exact output spelling in an existing, trusted directory. `fs.create` accepts a read-only `View[Byte]` of at most 16 MiB. Pass `text.bytes()` to preserve the complete UTF-8 encoding. The host stages and flushes a sibling file before publishing with a hard link. Existing entries, including symlinks, fail unchanged. Concurrent creators have at most one winner. A missing grant or directory, unsupported link operation or I/O failure returns `FileError`. Creation grants no read access. The [generator](../compiler/module-interfaces.md#bounded-source-generation) has no creation grant. A later failure in the program cannot roll back an external file creation.

`--mock-network receipt` supplies the same local response to every request for that invocation. The host has no live transport. The [payment example](../../examples/0.8/mock_payment/src/main.pnd) exposes `Payment` to callers and `Network` to its implementation. The [host tests](../../tests/console.rs) run each artifact both with and without explicit grants. Library embedders can pass `Grants` to `execute_with_grants`. The default execution functions grant no file or network access.

## JSON

**Accepted direction.** Encoding and decoding are independent interface implementations. Use [explicit derivation](derivation.md) or ordinary handwritten bodies. Reading a file or stream from the host requires the corresponding external capability. Parsing an in-memory value is pure. Respect [construction permissions](namespaces.md#construction) and [refinement validation](validation-errors.md#constructor-contracts).

**Accepted derivation boundary.** Both directions require records with all fields declared `pub`, even inside the defining module. Derived decoding also requires `pub init`. Reject the whole derivation if any field is unsupported. Use a dedicated transfer type or a manual implementation for special mappings. A manual decoder must still respect the type’s construction and validation rules.

`json.decode[T](text)` checks the type-level decoding contract and returns `T` on success. `json.encode(value)` checks the instance encoding contract and returns UTF-8 text on success. Handle `json.DecodeError` or `json.EncodeError` respectively. In an `Err(e)` arm, `e.path()` returns the location as text. An unhandled entry failure reports the same path, for example `main failed: std.json.DecodeError at $.server.port`. A stored result retains its own error identity and path.

```panda
use std.json

fn read_config(_ text: String) -> Config
  fails json.DecodeError

  try json.decode[Config](text)
```

The [Config declaration](derivation.md) and the [three-host matrix](../../tests/console.rs) use the following wire contract.

| Input or change | Expected behavior under the working defaults |
| --- | --- |
| `{"host":"local"}` | Construct `Config(host: "local", port: 8080)`. |
| `{"port":9000,"host":"local"}` | Decode by key, then construct in field declaration order. |
| `{}` or `{"host":null}` | Report a required or non-nullable field failure at `host`. |
| `{"host":"a","host":"b"}` | Reject duplicate keys before materializing a map. |
| `{"host":"a","extra":1}` | Reject the unknown key `extra`. |
| `{"host":"a","port":null}` | Reject null at `port` even though the field has a default. |
| `{"host":"a","port":9007199254740993}` | Preserve the exact integer, including when re-encoding. A domain-specific port bound requires a refined type. |
| Replace `port` with a refined field and supply an invalid value | Fail validation at the field path. Never bypass its constructor. |
| Add a private field or remove `pub init` | Reject automatic decoding. Check encoding independently. |

For a missing field use its declared default first, then `None` for an optional field without a default. Explicit JSON null maps to `None` only for an optional field. Never use a missing-field default for a present invalid value. Decode numbers directly into the selected representation. Reject overflow, unrequested loss of precision for exact types and nonfinite output. The example uses an unconstrained `Int` to test numeric transport.

### Wire policy

- The standard module supplies `Int`, `Float`, `Decimal`, `String`, `Bool`, `Array[Int]` and `Array[String]` implementations. Array elements retain their order and use the same scalar conversions as individual values. Record fields can also use an explicitly supported nested record, a single optional layer, an integer interval or a nominal integer or string domain. Decode the base value and check the declared constructor. A failed validation identifies the field. An absent optional and explicit `null` both become `None`. Encoding `None` emits the key with `null`. This mapping cannot represent partial updates.
- Read numbers from their original tokens. Accept integral exponent and fraction forms such as `1.25e2` for `Int`. The value must be an exact signed 64-bit integer. `Decimal` must fit the [decimal limits](types.md#decimals) without rounding. `Float` uses binary64 rounding. Reject nonfinite inputs and outputs. Emit locale-independent numbers without quotes.
- Require a single UTF-8 JSON value. Reject unpaired surrogate escapes, invalid control characters, duplicate decoded keys at any depth and trailing non-whitespace. Compare keys exactly. No case conversion or Unicode normalization occurs. Derived records reject unknown fields and emit compact objects in declaration order. Handwritten decoders receive validated JSON text and choose their own representation. Validate a manual encoder's output before returning it.
- Report `$` at the root, `.name` for a simple field, a quoted bracket segment for other keys and `[i]` for an array index during syntax and value validation. Keys longer than 128 UTF-8 bytes use `[…]`. Error text excludes field values. The codec limits a document to 16 MiB, 65,536 values including the root and 64 nesting steps from the root. The path pool belongs to one execution. It abbreviates new paths after 8,388,607 distinct entries.
- Derivation does not support arbitrary enums, maps, nested optionals or implicit codecs. Dynamic `json.parse` and `json.Value` are outside this profile.

See [the configuration reader](../../examples/0.8/config/src/main.pnd) for memory and file sources using one generic decoder. The [codec tests](../../tests/console.rs) cover scalar values, arrays, explicit implementations, paths preserved through multiple failures and invocation under different grants.
