# Programs, standard library and JSON

The [project guide](../compiler/projects.md) covers layout, dependencies and builds. This page defines the entry and library surface targeted for Panda 1.0.

## Entry and scripts

Use one explicit `fn main()` for executable source. A single file needs no manifest. In a package, the root module owns the entry, conventionally in `src/main.panda`. Moving it between direct sibling files preserves its identity. An imported module cannot supply an implicit entry.

```panda
fn main()
  uses Console

  do print("Hello, Panda!")
```

- The entry returns `Unit` on success and can declare `fails`, `uses` and `forbids`. The 1.0 implementation profile uses a private, zero-argument, non-generic function. A program needs exactly one entry. Reject unsupported signatures, duplicate roots, executable statements outside functions and runtime global `let` or `mut` bindings. Permit imports, declarations and compile-time `const` values at module level.
- Top-level `pub` and `pkg` declarations require a package. In a single-file script they produce `E0100` at the modifier. A visible `main` is an invalid entry in either form and produces `E0205` at `main`. Fields and constructor access keep the [ordinary visibility rules](namespaces.md#visibility-and-fields).
- A library can be checked, documented, tested and consumed without an entry. Trying to run a library must diagnose a missing entry. Checking, importing, deriving, generating documentation and running tests never start the application. A test entry is selected only by the test runner.
- Apply the same `fails`, `uses`, `forbids`, `try` and `do` rules as for ordinary functions. [Entry requirements](effects.md#entry-points-and-reporting) are explicit. There is no `within` on `main` and no permission list in `Panda.toml`. A visible name grants no authority.
- The CLI returns zero on success and 1 on an escaping declared failure. Keep application stdout intact. Report a safe error identity on stderr without automatically printing payloads. A handled failure can end normally. A denied file read and an authorized read of a missing file both yield `std.fs.FileError`. The default error output cannot distinguish these causes. A runtime trap is separate from a recoverable failure. A backend must never silently convert an unhandled failure or trap into a successful empty run.
- The [0.5 reference program](../compiler/first-programs.md) handles its own input failures. Other entries can propagate declared failures. See the [migration table](core-scope.md#migration-from-04) for older scripts.

## Standard library

The prelude is fixed for every package and script. It supplies the following names without a `use` declaration. A visible name does not grant permission to perform an operation.

| Prelude | Supported names and operations |
| --- | --- |
| Values | `Unit`, `Bool`, `true`, `false`, `String`, `Int`, `Float`, `Decimal`, `Int.min` and `Int.max` |
| Numbers | [Conversions](numeric-conversions.md) via `Int(…)`, `Float(…)` and `Decimal(…)`. Explicit rounding uses `HalfEven`. [Decimal division](arithmetic.md) supports `divide(…, scale: …, rounding: HalfEven)`. |
| Absence and errors | `Option`, `Some`, `None`, `require` on an option, `Result`, `Ok`, `Err` and `Invalid[T]` for a refinement |
| Failure identities | `Bounds`, `InputError`, `Overflow`, `DivisionByZero`, `InexactDivision`, `PrecisionLoss`, `NonFinite`, `NativeError` |
| Storage | `Array`, `Map`, `Buffer`, `View` and the byte element marker `Byte`. The [collection table](types.md#collections-and-text) gives the supported combinations. The [storage guide](../compiler/ownership.md) covers integer initialization, `fill!` and explicit transfer. |
| Text | `contains?`, `bytes`, `scalars`, `graphemes` and `words`. See [counting and iteration](types.md#collections-and-text). |
| Contracts | `Console`, `FileSystem.Read`, `FileSystem.Write`, `Network`, `Clock`, `Arguments`, `Environment`, `Native`, `Http` and the cost `HeapAlloc`. |
| Console | `do print(value)` prints one `Int`, `Float`, `Decimal`, `Bool` or `String` followed by LF. Booleans print as `true` or `false`. `do read_stdin()` reads the remaining input as a UTF-8 `String` of up to 16 MiB or fails with `InputError`. Both require `uses Console`. For streams see [line input](standard-library.md#line-input). |
| Tests | [`assert(condition)`](../tooling/testing.md) is available in test contexts. It records an assertion and reports a broken assumption separately from `fails`. |

### Importable modules

The toolchain reserves `std`. These are the complete importable modules and members in this profile. Module imports and grouped member imports are [file-local](namespaces.md#name-resolution).

| Module | Members |
| --- | --- |
| `std.collections` | `Ordered`, `difference`, `disjoint?`, `duplicates`, `frequencies`, `intersection`, `lower_bound`, `max_index`, `merge_sorted`, `min_index`, `sorted`, `sorted?`, `subset?`, `symmetric_difference`, `union`, `unique`, `unique?`, `upper_bound` |
| `std.env` | `EnvError`, `args`, `value` |
| `std.fs` | `FileError`, `create`, `list`, `read`, `read_bytes`, `size` |
| `std.http` | `HttpError`, `body`, `method`, `respond`, `target` |
| `std.io` | `read_line` |
| `std.json` | `Decodable`, `DecodeError`, `Encodable`, `EncodeError`, `decode`, `encode`, `validate` |
| `std.math` | `abs`, `ceil_div`, `clamp`, `even?`, `gcd`, `lcm`, `max`, `maximum`, `midpoint`, `min`, `minimum`, `odd?`, `pow`, `product`, `round_div_even`, `sign`, `sqrt`, `sum` |
| `std.net` | `NetworkError`, `request` |
| `std.path` | `PathError`, `absolute?`, `extension`, `join`, `name`, `normalize`, `parent`, `stem`, `with_extension`, `with_name`, `with_stem` |
| `std.text` | `TextError`, `ascii?`, `ascii_alphanumeric?`, `ascii_digits?`, `ascii_letters?`, `blank?`, `compare`, `concat`, `count`, `ends_with?`, `from_decimal`, `from_float`, `from_int`, `from_int_radix`, `from_utf8`, `join`, `lines`, `lower_ascii`, `parse_decimal`, `parse_float`, `parse_int`, `parse_int_radix`, `remove_prefix`, `remove_suffix`, `repeat`, `replace`, `replace_first`, `replace_last`, `split`, `starts_with?`, `trim`, `trim_end`, `trim_start`, `upper_ascii` |
| `std.time` | `ClockError`, `add_days`, `day`, `days_in_month`, `from_date`, `from_unix_days`, `leap_year?`, `millis_of_day`, `month`, `parse_utc`, `unix_days`, `unix_millis`, `utc`, `weekday`, `year` |

See [the standard library reference](standard-library.md) for calls and host grants. The [zlib adapter](../compiler/module-interfaces.md#native-zlib) is a separately declared dependency.

### Host-backed standard modules

Import `std.fs` or `std.net` in the source file that uses it. Grouped imports of individual members also work. A standalone file may import standard modules. The namespace `std` is reserved for the toolchain. These operations require `do`, a covering `uses` declaration and ordinary failure handling.

| Operation | Success | Failure | Requirement |
| --- | --- | --- | --- |
| `fs.read("config.json")` | Exact UTF-8 text | `fs.FileError` | `FileSystem.Read` |
| `fs.read_bytes("input.bin")` | Owned `Buffer[Byte]` | `fs.FileError` | `FileSystem.Read` |
| `fs.create("artifact.bin", data: bytes.view())` | `Unit` | `fs.FileError` | `FileSystem.Write` |
| `net.request("sample-order")` | Host-supplied text | `net.NetworkError` | `Network` |

The embedded runner, [Node host](../../tools/run-wasm.mjs) and native executable accept the same per-run options. With no grant, the operation fails. `--allow-read config.json` permits that exact spelling relative to the host working directory. `./config.json` is a different request. A final symlink, directory, excess over 16 MiB or read error yields `FileError` for both readers. `fs.read` also rejects invalid UTF-8. [`fs.read_bytes`](standard-library.md#binary-files) preserves every byte. The host chooses the path. Use trusted input directories. This check does not isolate the executable from the operating system or protect against a hostile filesystem.

Use `--allow-read orders.csv --allow-read prices.csv` to grant two ordinary files to the same invocation. The host checks `fs.read`, `fs.read_bytes` and `fs.size` against that set. Repeating the same spelling is a usage error. Values after `--` are program arguments and grant no access. Rust embedders of 0.18 supply `Grants::allow_read` as a `BTreeSet<String>`. A single-file initializer is `allow_read: ["config.json".to_owned()].into()`.

`--allow-create artifact.bin` authorizes one exact output spelling in an existing, trusted directory. `fs.create` accepts a read-only `View[Byte]` of at most 16 MiB. Pass `text.bytes()` to preserve the complete UTF-8 encoding. The host stages and flushes a sibling file before publishing with a hard link. Existing entries, including symlinks, fail unchanged. Concurrent creators have at most one winner. A missing grant or directory, unsupported link operation or I/O failure returns `FileError`. Creation grants no read access. The [generator](../compiler/module-interfaces.md#bounded-source-generation) has no creation grant. A later failure in the program cannot roll back an external file creation.

`--allow-http <url>` grants `net.request(url)` an HTTP or HTTPS GET for one exact URL. Use an ASCII URL up to 8 KiB without credentials, fragments, spaces or backslashes. Query strings are part of the grant. The host invokes the system `curl` (`/usr/bin/curl` on macOS and Linux, `System32/curl.exe` on Windows) with no inherited proxy, user configuration, cookies, redirects or glob expansion. The connection limit is four seconds and the transfer limit is ten seconds. Only 2xx responses with a UTF-8 body of at most 16 MiB succeed. Other responses, missing transport and missing permission produce `net.NetworkError`. The grant covers the URL, including host name resolution. Use trusted endpoints. Keep secrets out of command lines.

The [status application](../../examples/0.14/fetch/src/main.panda) accepts its URL as an argument. For a service at `http://127.0.0.1:8080/status` returning `{"message":"online"}` use the following command.

```sh
panda run examples/0.14/fetch --allow-http http://127.0.0.1:8080/status -- http://127.0.0.1:8080/status
```

`--mock-network receipt` supplies the same local response to every request for that invocation. Choose one of `--allow-http` and `--mock-network`. The [payment example](../../examples/0.8/mock_payment/src/main.panda) exposes `Payment` to callers and `Network` to its implementation. The [host tests](../../tests/console.rs) run each artifact both with and without explicit grants. Library embedders can pass `Grants` to `execute_with_grants`. The default execution functions grant no file or network access.

## JSON literals

Use `json { ... }` for an object or `json [ ... ]` for an array. Leave a space between `json` and the opening bracket. Each literal is a `String` containing compact JSON. No import is required to construct one. Import `std.json` to decode it into a Panda type.

```panda
fn main()
  uses Console

  let event = json {"scheme": "https", "host": "chat.example.org", "port": 443}
  do print(event)
  do print(json [true, null, {"name": "熊猫"}])
```

The compiler validates JSON syntax and rejects duplicate keys, including equivalent escaped spellings. The source follows JSON escape rules. Keys are quoted, comments and trailing commas are invalid, and values are literal data. The compiler removes whitespace outside strings and preserves member order, numeric spelling, string content and escape spelling. Use ordinary strings for malformed input tests or when exact whitespace outside strings matters. Use `json.encode` to serialize runtime values.

A literal does not validate an application schema. `json.decode[T]` checks required fields, field types and application constraints. See the [GUI event test](../../sdk/gui/src/events_test.panda) for a complete example.

The [JSON literal guide](json-literals.md) covers constants, string equality, double encoding, the syntax for generic calls and the size and depth limits.

## JSON

Encoding and decoding are independent interface implementations. Use [explicit derivation](derivation.md) or ordinary handwritten bodies. Reading a file or stream from the host requires the corresponding external capability. Parsing an in-memory value is pure. Respect [construction permissions](namespaces.md#construction) and [refinement validation](validation-errors.md#constructor-contracts).

Both directions require records with all fields declared `pub`, even inside the defining module. Derived decoding also requires `pub init`. Reject the whole derivation if any field is unsupported. Use a dedicated transfer type or a manual implementation for special mappings. A manual decoder must still respect the type’s construction and validation rules.

Use `try json.validate(text)` to check one document without selecting a target type. It returns `Unit` or fails with `json.DecodeError`. It checks the [wire policy](#wire-policy), including duplicate keys, Unicode escapes and document budgets. It accepts syntactically valid numbers such as `1e400` even if they cannot be represented as a finite `Float`. For a typed value, call `json.decode[T]` directly. It already runs the same wire checks.

To forward a document with its original spacing, escapes and number spellings, validate the input and print the same string. `print` appends a newline. Invalid input fails at the first bad path, for example `$.orders[1].amount`, before any output is written.

```panda
use std.json

fn main()
  fails InputError, json.DecodeError
  uses Console

  let text = try do read_stdin()
  try json.validate(text)
  do print(text)
```

`json.decode[T](text)` checks the type-level decoding contract and returns `T` on success. `json.encode(value)` checks the instance encoding contract and returns UTF-8 text on success. Handle `json.DecodeError` or `json.EncodeError` respectively. In an `Err(e)` arm, `e.path()` returns the location as text. An unhandled entry failure reports the same path, for example `main failed: std.json.DecodeError at $.server.port`. A stored result retains its own error identity and path.

```panda
use std.json

type Config
  pub init
  pub host: String
  pub port: Int = 8080

extend Config as json.Encodable
  derive

extend type Config as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let config = try json.decode[Config](try do read_stdin())
  do print(try json.encode(config))
```

The [Config declaration](derivation.md) and the [three-host matrix](../../tests/console.rs) use the following wire contract.

| Input or change | Supported behavior |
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

- The standard module supplies `Int`, `Float`, `Decimal`, `String` and `Bool` implementations. The [collection codecs](../../sdk/std/json.panda) support `Array[T]`, `Map[String, T]` and `Option[T]` when `T` implements the requested direction. For example `try json.decode[Array[Order]](wire)` uses `Order`'s explicit decoder. A map preserves object member order and rejects duplicate keys. Arrays preserve element order. A failure in a nested value keeps the full path, such as `$[0].groups["bad.key"][1].amount`. Two consecutive optional layers are ambiguous and are rejected.
- Record fields can also use an explicitly supported nested record, a single optional layer, an integer interval or a nominal integer or string domain. Use the [declared codec](derivation.md#field-codec-selection) for each direction where one exists. For a scalar field with no declared decoder, decode the base value and check the declared constructor. A failed validation identifies the field. An absent optional and explicit `null` both become `None`. Encoding `None` emits the key with `null`. This mapping cannot represent partial updates.
- Read numbers from their original tokens. Accept integral exponent and fraction forms such as `1.25e2` for `Int`. The value must be an exact signed 64-bit integer. `Decimal` must fit the [decimal limits](types.md#decimals) without rounding. A zero coefficient remains zero for any valid exponent. `Float` uses binary64 rounding and preserves the sign of zero. Reject nonfinite inputs and outputs. Emit locale-independent numbers without quotes.
- Require a single UTF-8 JSON value. Reject unpaired surrogate escapes, invalid control characters, duplicate decoded keys at any depth and trailing non-whitespace. Compare keys exactly. No case conversion or Unicode normalization occurs. Derived records reject unknown fields and emit compact objects in declaration order. A zero-field record accepts only `{}`. An empty string is a valid key in `Map[String, T]`. Handwritten decoders receive validated JSON text and choose their own representation. Validate a manual encoder's output before returning it.
- Report `$` at the root, `.name` for a simple field, a quoted bracket segment for other keys and `[i]` for an array index during syntax and value validation. Keys longer than 128 UTF-8 bytes use `[…]`. Error text excludes field values. The codec limits a document to 16 MiB, 65,536 values including the root and 64 nesting steps from the root. The path pool belongs to one execution. It abbreviates new paths after 8,388,607 distinct entries.
- Derivation excludes arbitrary enums, maps with non-string keys, nested optionals and implicit codecs. Dynamic `json.parse` and `json.Value` are outside this profile.

The [collection codecs](../../sdk/std/json.panda) check the minimum number of values before reserving output fragments. They account for separators, keys and the UTF-8 size of each encoded fragment while building a container. If the next fragment would exceed the document limit, encoding fails at that container. The host validates assembled fragments, including the output of manual codecs. The [native backend](../compiler/performance.md#native-json) can check these limits while writing a derived value directly into the output.

See [the configuration reader](../../examples/0.8/config/src/main.panda) for memory and file sources using one generic decoder. The [codec tests](../../tests/console.rs) cover scalar values, arrays, explicit implementations, paths preserved through multiple failures and invocation under different grants.
