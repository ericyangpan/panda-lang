# Target profile for Panda 1.0

Panda is in 0.x development. The compiler version comes from [Cargo.toml](../Cargo.toml) and is reported by `panda --version`. The compatibility commitments below take effect with the first public 1.0 release. The [language guides](language/core-scope.md) also contain proposals, fragments and historical examples. The planned 1.x guarantee covers only the subset below and the linked executable contracts. The [release checks](roadmap.md#shared-release-checks) apply to each candidate revision.

## Build and run

Use stable Rust 1.88 or newer, Cargo and the platform linker. The [distribution builder](tooling/installation.md#build-paths) also requires Python 3.9+. For a pinned rebuild use the [seed recipe](#rebuild-the-seed). A native build also needs `rustc` on PATH when the Panda CLI runs. Wasm emission and embedded execution work without a separate Wasm toolchain. Run trusted programs only.

```sh
python3 tools/distribute.py build --install "$PWD/target/install"
export PATH="$PWD/target/install/bin:$PATH"
panda --version
panda init target/hello
panda verify target/hello --json
panda run target/hello --locked
```

Use a new directory for `init`. The example prints `144`. To package a library and consume its compiled form from a second project, follow the [portable library example](compiler/module-interfaces.md#portable-libraries). To read external input try the [configuration reader](../examples/0.8/config/src/main.panda).

```sh
(cd examples/0.8/config && panda run --locked --allow-read config.json)
```

The output is `{"host":"local","port":8080,"enabled":true}`. Running from the package root without the grant produces `.: main failed: std.fs.FileError` on stderr and exit status 1.

## Targets

| Target | Requirements | Boundary |
| --- | --- | --- |
| `panda run` | Embedded Wasm engine in the CLI | Always runs the emitted Wasm module. No automatic switch to native. |
| `panda build --target wasm` | Direct Wasm emission. Use [the supplied host](../tools/run-wasm.mjs) with Node.js 22 or newer. | A Panda module needs matching imports. A browser or a generic WASI runner alone does not supply them. |
| `panda build --target native` | Host Rust compiler and linker on macOS, Linux or Windows | Emits a local executable through Rust. Cross-compiling the CLI does not add a cross-target flag to Panda. |
| Native zlib | macOS or Linux, C11 `cc`, `zlib.h`, system zlib 1.2.9 through 1.x | The [adapter](compiler/module-interfaces.md#native-zlib) is rejected on Wasm and Windows. No implicit substitution. |
| `panda pkg generate` | Locked project, explicit generator input, bounded embedded Wasm | The [generation profile](compiler/module-interfaces.md#bounded-source-generation) restricts imports, input, execution and output. Builds do not run generators. |

[CI](../.github/workflows/ci.yml) runs the same [corpus](../tools/check-release.py) on macOS, Linux and Windows. All three reports must agree on the compiler version, host run count and SHA-256 digests of each Wasm module, `.pandai` interface and `.pandao` object. The native compiler binaries and zlib support vary by host. The report also counts path scans of the two compilers, native executables, Wasm builds and library artifacts.

The Windows checks require a real directory junction. A compatibility layer or a cross-build alone cannot validate native filesystem behavior. For `std.fs.create`, use a trusted directory on a volume supporting hard links. The three application hosts share [input limits, per-run grants and failure behavior](language/programs.md#host-backed-standard-modules). `Network` accepts a host-supplied mock response or one exact HTTP(S) URL. Live GET requires system `curl`.

## Conformance index

Each test link names a Cargo filter. Run `cargo test --locked labels_are_checked` to check the argument label rule, or use another filter from the tables. The links open the corresponding test source. The [examples](../examples/README.md) provide complete applications.

### Programs, expressions and values

| Area | Supported contract | Test filters |
| --- | --- | --- |
| [Entry](language/programs.md#entry-and-scripts) | A private, zero-argument `fn main()` returns `Unit`. It may declare `fails` and `uses`. Libraries have no entry requirement. Imports and tests never execute an application. | [`entry_contract`](../tests/entry.rs), [`packages_run`](../tests/entry.rs), [`explicit_entry`](../tests/console.rs) |
| [Names](language/namespaces.md#name-resolution) | Source is UTF-8. Identifiers use NFC identity. Imports apply per file. A visible binding, prelude operation or primitive contract cannot be shadowed. | [`canonical_symbol`](../tests/projects/names.rs), [`prelude_and_source`](../tests/check.rs), [`visible_imports`](../tests/projects/modules.rs) |
| [Bindings](language/core.md) | Use immutable `let`, writable `mut` and compile-time `const`. Bare assignment requires a writable place. `discard` consumes a value after failure handling. | [`declarations_bind`](../tests/check.rs), [`constants_require`](../tests/check.rs), [`discard_cannot`](../tests/check.rs) |
| [Signatures](language/core.md#signatures-and-calls) | Use `fn`, parentheses and explicit labels in declaration order. `_ name` is positional and `label name` separates the external and local names. Named returns default to `Unit`. `?` promises `Bool` on success. | [`labels_are_checked`](../tests/check.rs), [`labelled_arguments`](../tests/cli.rs), [`predicates`](../tests/check.rs) |
| [Expression bodies](language/core.md#expressions-closures-and-pipelines) | `=>` introduces one expression. A block yields its final expression. Immutable local closures capture referenced ordinary values by value. Escaping closures and arbitrary function values are outside this subset. | [`closures_check`](../tests/check.rs), [`referenced_snapshots`](../tests/cli.rs) |
| Pipelines | Each `\|>` stage consumes one `$`. The input is evaluated once before the other arguments. Labels and propagation markers remain explicit. | [`pipeline_placeholders`](../tests/check.rs), [`pipeline_snapshots`](../tests/cli.rs) |
| [Control flow](language/control-flow.md) | `if` and exhaustive `match` join normal exits. `loop` may yield a break value. Value-producing `while` and `for` require `else` for natural exits. `and` and `or` short-circuit. | [`loop_exits`](../tests/check.rs), [`values_from_match`](../tests/wasm.rs), [`logical_operators`](../tests/cli.rs) |
| [Closed enums](language/control-flow.md#enum-patterns) | Use explicit outer cases with positional single or labeled multiple payloads. Nested matches must cover all paths. `_` may ignore a payload. | [`nested_coverage`](../tests/check.rs), [`payload_layouts`](../tests/cli.rs), [`active_fields`](../tests/cli.rs) |
| [Records](language/namespaces.md#construction) | `type` owns data, `extend` owns instance behavior and `extend type` owns factories. Use ordered fields, explicit labels, constant defaults and separate constructor access. No field shorthand. | [`record_defaults`](../tests/check.rs), [`defaulted_record`](../tests/cli.rs), [`construction_checks`](../tests/projects/modules.rs) |
| [Mutation](language/core.md) | `@` selects the receiver. `!` grants receiver mutation. Other writable arguments need explicit `mut`. Every field on the write path must be writable. Overlapping access is rejected. | [`overlapping_write`](../tests/check.rs), [`every_field`](../tests/check.rs), [`mutable_parameters`](../tests/cli.rs) |
| [Failure](language/errors.md) | `fails` bounds escaping errors. `fail` exits and `try` propagates one layer. Store a fallible call as an immutable `Result` and handle or forward it on every normal path. Custom error enums have payload-free variants. Returning a stored `Err` normally commits ordinary updates. | [`stored_results_`](../tests/check.rs), [`unhandled_result_paths`](../tests/projects/queries.rs), [`nested_results`](../tests/cli.rs), [`stored_error`](../tests/ownership.rs) |
| [Refinements](language/validation-errors.md) | `type` introduces identity. `alias` preserves it. Integer intervals and pure `where` predicates constrain construction. Failed runtime validation uses `Invalid[T]`. | [`aliases_preserve`](../tests/check.rs), [`validation_rejects`](../tests/check.rs), [`refined_values`](../tests/cli.rs) |

### Data and storage

| Area | Supported contract | Test filters |
| --- | --- | --- |
| [Text](language/types.md#collections-and-text) | String equality and substring search use exact UTF-8. Count bytes with `bytes().length()` or count scalars and graphemes with `count()`. No `String.length()` or subscripts. | [`string_literals`](../tests/cli.rs), [`utf8_views`](../tests/cli.rs), [`grapheme_boundaries`](../src/unicode.rs) |
| [Collections](language/types.md#collections-and-text) | The supported arrays, maps, buffers and views have constant-time `length()`. `get` yields `Option` and `require` selects failure. Map iteration preserves first insertion order, including across replacement. | [`optional_lookup`](../tests/check.rs), [`maps_distinguish`](../tests/cli.rs), [`maps_rehash`](../tests/cli.rs) |
| [Numbers](language/arithmetic.md) | Signed 64-bit `Int`, binary64 `Float` and a 128-bit `Decimal` with 34 digits and scale 0–34. Integer and decimal division are exact. `//` floors and `%` follows the divisor. Overflow, division by zero and an inexact quotient are separate failures. | [`integer_operators`](../tests/check.rs), [`division_matches`](../tests/cli.rs), [`decimal_arithmetic`](../tests/cli.rs) |
| [Conversions](language/numeric-conversions.md) | Implicit conversions are lossless. Inexact conversions require an explicit rounding policy or fail with `PrecisionLoss`. `NonFinite` covers nonfinite conversion inputs. | [`binary64_context`](../tests/check.rs), [`binary64_conversions`](../tests/cli.rs), [`decimal_conversion`](../tests/cli.rs) |
| [Value storage](language/memory.md) | Ordinary values retain independent snapshots. The implementation may share storage, detach on mutation or transfer on last use. Unhandled host resource exhaustion stays outside `fails`. | [`sparse_write`](../tests/storage.rs), [`failed_mutations`](../tests/storage.rs), [`last_use_transfers`](../tests/storage.rs) |
| [Exclusive storage](compiler/ownership.md) | `take` transfers ownership. Exclusive buffers cannot be duplicated. A view borrows through its last read. Reject an escaping failure after a write to an exclusive borrowed buffer. | [`take_requires`](../tests/ownership.rs), [`in_place_write`](../tests/ownership.rs), [`view_lifetimes`](../tests/ownership.rs) |
| [Cost guarantees](language/contracts.md) | `restrictions` names a group. `forbids HeapAlloc` requires a proof on all paths before optional optimization. Memory profiles measure individual executions. | [`allocation_contract`](../tests/check.rs), [`allocation_guarantees`](../tests/storage.rs), [`static_storage`](../tests/projects/queries.rs) |
| [Standard library](language/programs.md#standard-library) | The [inventory](language/programs.md#importable-modules) lists importable modules. Standard input preserves validated UTF-8 including NUL. The limit is 16 MiB per whole-stream read or per line with `std.io.read_line`. | [`program_and_import`](../tests/documentation.rs), [`stdin_preserves`](../tests/console.rs), [`bounded_input`](../tests/console.rs) |

### Modules, interfaces and external operations

| Area | Supported contract | Test filters |
| --- | --- | --- |
| [Directory modules](language/namespaces.md) | Files in one directory share declarations and private access. `pkg` widens to the package and `pub` to importers. Extension blocks belong with the type's module. | [`entry_and_private`](../tests/projects/modules.rs), [`package_symbols`](../tests/projects/modules.rs), [`visibility_checks`](../tests/projects.rs) |
| [Generic calls](language/interfaces.md) | Type arguments and `T: Interface` preserve the concrete type. There is no structural conformance. A generic body must satisfy its declared bound. | [`generic_contracts`](../tests/check.rs), [`explicit_implementation`](../tests/check.rs), [`parametric_calls`](../tests/cli.rs) |
| [Interface views](language/interfaces.md#instance-behavior) | `extend T as I` declares implementation. Ordinary interface values support dynamic dispatch. Select competing methods with `as`. `interface type`, `Self` and generic calls support static factories. | [`instance_interfaces`](../tests/check.rs), [`interface_values`](../tests/cli.rs), [`constrained_calls`](../tests/cli.rs) |
| [Associated contracts](language/interfaces.md#associated-declarations) | Associated `alias`, `errors` and bounded `effects` are resolved through constrained parameters. An implementation supplies each binding once. Associated restrictions and erased projections are outside the profile. | [`associated_identities`](../tests/check.rs), [`factory_errors`](../tests/cli.rs), [`bounded_associated`](../tests/cli.rs) |
| [Requirements](language/effects.md) | Functions start pure. `do` marks an external call. `uses` declares requirements. `errors` and `effects` are transparent sets. `within` bounds implementations and associated effects. | [`external_effects`](../tests/check.rs), [`capability_sets`](../tests/check.rs), [`named_error_sets`](../tests/check.rs), [`associated_ceiling`](../tests/check.rs) |
| [Authority](language/effects.md#entry-points-and-reporting) | Holding a capability value grants no authority. Host requirements follow the implementation graph. `Payment` cannot authorize a direct `Network` call. The environment grants access per invocation. | [`authority_is_limited`](../tests/check.rs), [`mock_payment`](../tests/console.rs), [`host_effect_paths`](../tests/projects/queries.rs) |
| [File operations](language/programs.md#host-backed-standard-modules) | Read and create grants are separate and exact. Creation writes bytes into a new file and preserves existing targets. The generator cannot inherit file creation authority. | [`file_and_fake`](../tests/console.rs), [`racing_hosts`](../tests/console.rs), [`generator_cannot`](../tests/projects/generation.rs) |
| [JSON](language/programs.md#json) | `derive` applies independently to each direction. Every field must be `pub`. Decoding also requires `pub init`. Missing fields, explicit null, duplicate keys, invalid supplied values and exact numbers follow the wire policy. | [`derived_json`](../tests/console.rs), [`json_nested`](../tests/console.rs), [`json_codecs`](../tests/console.rs), [`json_derivation`](../tests/console.rs) |

### Tools and distribution

| Area | Supported contract | Test filters |
| --- | --- | --- |
| [Verification](tooling/verification.md) | `panda verify` is read-only and checks the locked package. Language errors and lint findings are separate. `fmt` gives one layout. `fix` preserves contracts and evaluation order. | [`verify_shares`](../tests/projects/verification.rs), [`lint_and_check`](../tests/projects/verification.rs), [`formatting_is`](../tests/projects.rs), [`repairs_never`](../tests/projects.rs) |
| [Tests](tooling/testing.md) | A unit test, property case or documentation example must execute an assertion and finish with `Unit`. The runner supports seeded generation, shrinking and replay. | [`assertion_outcomes`](../tests/projects/verification.rs), [`test_properties_generate`](../tests/projects/verification.rs), [`executable_documentation`](../tests/projects/verification.rs) |
| [Agent interface](tooling/agent-interface.md) | Versioned JSON exposes error codes, UTF-8 byte spans, declarations, scoped edits, references, effects and impact. Published APIs omit private implementation details. | [`json_reports`](../tests/cli.rs), [`declaration_docs`](../tests/projects/queries.rs), [`variant_references`](../tests/projects/queries.rs), [`schemas_reject`](../tests/projects/schemas.rs) |
| [Projects](compiler/projects.md) | `Panda.toml` describes local and pinned Git dependencies. `Panda.lock` pins dependency content. Locked checks and rejected builds preserve the original files. | [`lock_is_relocatable`](../tests/projects.rs), [`transactional`](../tests/projects.rs), [`invalid_source_preserves`](../tests/cli.rs) |
| [Portable packages](compiler/module-interfaces.md#portable-libraries) | The checked package pair can replace producer sources for the documented portable subset. The consumer rejects mismatched contracts or objects. Public labels, wire fields and indirect effects are observable changes. | [`precompiled_library`](../tests/projects/archives.rs), [`precompiled_resolution`](../tests/projects/archives.rs), [`portable_derivation`](../tests/projects/archives.rs), [`library_upgrade`](../tests/projects/archives.rs) |
| [Native binding](compiler/module-interfaces.md#native-zlib) | The pinned in-process zlib adapter and explicitly granted [C value bindings](compiler/foreign-bindings.md) have separate trust boundaries. The project lock pins binding declarations. The host selects trusted native code. | [`native_binding`](../tests/projects/ffi.rs), [`foreign_dependencies`](../tests/projects/ffi.rs), [`native_zlib`](../tests/projects/ffi.rs) |
| [Generation](compiler/module-interfaces.md#bounded-source-generation) | Declared inputs and explicit invocation produce reproducible, checked source. Refused input, traps and invalid output preserve the previous file. | [`generation_is_explicit`](../tests/projects/generation.rs), [`bounded_generation`](../tests/projects/generation.rs), [`generation_protects`](../tests/projects/generation.rs) |
| [Compiler checks](compiler/pil.md) | PIL verification guards lowering, ownership transformations and emission. Wasm is emitted directly. Native compilation uses `rustc`. Equivalent locked inputs rebuild to identical Wasm bytes under the same toolchain. | [`definitions_must`](../tests/pil.rs), [`check_ownership`](../tests/pil.rs), [`host_calls`](../tests/pil.rs), [`two_clean_projects`](../tests/projects.rs) |
| [Bootstrap preparation](compiler/bootstrap.md#layout-scanner) | A Panda scanner emits layout tokens and UTF-8 byte spans for comparison with the Rust seed. The rest of the compiler is written in Rust. | [`panda_layout_scanner`](../src/lexer/layout_tests.rs) |

### Development coverage through 0.25

These checks cover the 0.x development toolchain. The stable public profile remains a separate release decision.

| Area | Supported contract | Test filters |
| --- | --- | --- |
| [Generic records](language/types.md#generic-records) | Record parameters survive nesting, aliases, field inference, extensions, package boundaries and failed mutations. | [`generic_record_layouts`](../tests/cli.rs), [`generic_record_methods`](../tests/cli.rs), [`generic_extensions_have_distinct`](../tests/projects/modules.rs) |
| [Collection storage](language/memory.md#storage-roles) | Growable typed arrays and ordered maps preserve snapshots through growth, bulk writes and rehashing. | [`growth_moves`](../tests/storage.rs), [`bulk_append`](../tests/storage.rs), [`nested_maps`](../tests/storage.rs), [`varying_capacities`](../tests/storage.rs) |
| [Read-only calls](compiler/ownership.md#storage-and-measurement) | Simple lookups borrow storage. Later arguments and early exits preserve snapshots. | [`repeated_map_lookups`](../tests/storage.rs), [`read_only_calls`](../tests/console.rs), [`a_shared_input`](../tests/pil.rs) |
| [Integer map keys](compiler/performance.md#integer-map-keys) | Lookups preserve insertion order for dense and sparse integer keys, including aligned offsets. | [`aligned_integer_keys`](../tests/workers.rs), [`sparse_map_keys`](../tests/console.rs) |
| [Rollback](compiler/ownership.md) | A caller can transfer a local into a propagating batch. Caught failures preserve the old value. | [`propagating_batch`](../tests/storage.rs), [`only_propagating_calls`](../tests/cli.rs), [`locally_handled_failure`](../tests/pil.rs) |
| [Buffers and views](compiler/ownership.md) | Generic views and fixed-size buffers share array element types. Slices preserve their original loans. Transfers preserve nested values. | [`typed_buffers`](../tests/cli.rs), [`typed_views_and_buffers`](../tests/ownership.rs), [`fixed_storage_moves`](../tests/storage.rs) |
| [Standard library](language/standard-library.md) | Arguments, file grants, stable ordering and nested typed JSON work with user values. | [`program_arguments`](../tests/console.rs), [`stable_sort`](../tests/console.rs), [`json_collections`](../tests/console.rs) |
| [Streaming input](language/standard-library.md#line-input) | Read validated lines incrementally and distinguish empty, invalid and absent values. Match exact UTF-8 literals. | [`streaming_input`](../tests/console.rs), [`literal_search`](../tests/console.rs), [`overlapping_text_search`](../tests/workers.rs) |
| [Optional values](language/standard-library.md#optional-values) | Predicates inspect the outer variant. `value_or` evaluates its fallback once and preserves snapshots of either value. | [`option_queries_inspect`](../tests/console/option_sdk.rs), [`option_defaults_share`](../tests/console/option_sdk.rs), [`option_reads_keep`](../tests/console/option_sdk.rs) |
| [Word scans](compiler/memory-report.md) | Immediate loops and counts consume word spans. Saved words and the original input retain value semantics. | [`word_and_scalar_scans`](../tests/console.rs), [`word_loops_hold`](../tests/console.rs), [`direct_word_loops`](../tests/storage.rs) |
| [Editor and agent queries](tooling/editor.md) | Independent diagnostics are bounded. Queries and editor operations share names, locations and checked contracts. | [`diagnostics_are_bounded`](../tests/projects/verification.rs), [`capability_inventory`](../tests/projects/schemas.rs), [`unsaved_unicode`](../tests/projects/editor.rs) |
| [External operations](compiler/foreign-bindings.md) | HTTP and native adapter calls require separate explicit grants and reject unavailable results. | [`http_grants`](../tests/console.rs), [`c_value_adapter`](../tests/projects/ffi.rs) |
| [Isolated workers](language/concurrency.md) | Batch results retain input order. A failed request discards its pending response. | [`concurrent_results`](../tests/workers.rs), [`worker_contract`](../tests/workers.rs), [`http_response`](../tests/workers.rs) |
| [Source distribution](compiler/projects.md#source-packages) | Pinned sources and exported packages support locked offline builds after relocation. | [`git_pins_are`](../tests/projects/git.rs), [`source_pack_moves`](../tests/projects/archives.rs) |
| [Reliability](compiler/performance.md) | Seeded source edits preserve verified compilation or yield UTF-8 diagnostics. | [`seeded_source_edits`](../tests/projects/fuzz.rs) |
| [Panda front end](compiler/bootstrap.md#panda-front-end) | Lexer ranges agree with the seed. Constant modules preserve file locations and produce independently verified Wasm bytes. | [`panda_frontend`](../src/frontend_tests.rs) |
| [Typed JSON](compiler/performance.md#native-json) | String-keyed maps maintain identity, ordering and snapshots. The worker codec preserves byte limits and error paths. | [`json_map_streams`](../tests/console.rs), [`json_map_requires`](../tests/pil.rs), [`json_record_joins`](../tests/console.rs), [`nested_json_round_trips`](../tests/workers.rs) |
| [Worker checks](tooling/verification.md#aggregate-verification) | A locked check for `serve` or `batch` validates the selected entry and target without invoking `main`. | [`verify_checks_the_requested`](../tests/projects/verification.rs) |
| [File and byte input](language/programs.md#host-backed-standard-modules) | Read grants select exact file names. Converting a byte view to text validates UTF-8 and preserves the input's owner. | [`repeated_read_grants`](../tests/console.rs), [`utf8_from_a_byte_view`](../tests/console.rs) |
| [Array search](language/standard-library.md#searching-arrays) | Membership, first index and counts require equality on the concrete element type. Searches borrow the receiver. | [`search_specializes`](../tests/console/array_sdk.rs), [`integer_scans_borrow`](../tests/console/array_sdk.rs), [`unsupported_equality`](../tests/console/array_sdk.rs) |
| [Map snapshots](language/standard-library.md#map-snapshots) | Keys and values retain insertion order. Mutating either the map or a returned array preserves existing snapshots. | [`map_queries_preserve`](../tests/console/map_sdk.rs), [`map_column_queries`](../tests/console/map_sdk.rs) |
| [Collection algorithms](language/standard-library.md#ordering-and-deduplication) | First-seen counts and ordered comparisons work across packages. Integer folds propagate the first overflow. | [`frequencies_and_ordering`](../tests/console/collections_sdk.rs), [`deduplication_reuses`](../tests/console/collections_sdk.rs), [`ordered_reductions`](../tests/console/math_sdk.rs) |
| [Text and numbers](language/programs.md) | Text transfers enforce UTF-8 output limits. JSON numbers round at binary64 boundaries and accept exact zeros with large exponents. Boolean output evaluates its argument once. | [`text_transfer_limits`](../tests/console/text_sdk.rs), [`host_text_rejects`](../tests/wasm.rs), [`a_distant_nonzero_digit`](../src/json.rs), [`boolean_output_evaluates`](../tests/console.rs) |
| [Built-in methods](tooling/editor.md) | Inspection and editor queries use the receiver type to locate the built-in contract. | [`inspect_exposes_checked`](../tests/projects/schemas.rs), [`collections_hover`](../tests/projects/editor.rs) |
| [Array edits](language/standard-library.md#inserting-and-removing-array-elements) | Insertion accepts the end position. Indexed edits preserve order and check bounds before writing. An empty pop returns `None`. | [`popping_unique_rows`](../tests/storage.rs), [`trim_last_requires`](../tests/pil.rs) |
| [Map deletion](language/standard-library.md#removing-map-entries) | Removing a key preserves iteration order and lookups through collisions. A missing key leaves storage shared. | [`map_remove_matches`](../tests/console/map_sdk.rs), [`map_remove_detaches`](../tests/storage.rs) |
| [Array search and reordering](language/standard-library.md#reordering-arrays) | Prefix, suffix and last-index queries borrow the array. In-place reorderings validate positions first and detach at most once. | [`search_specializes_across_packages`](../tests/console/array_sdk.rs), [`reorder_detaches_once`](../tests/storage.rs) |
| [Map updates](language/standard-library.md#updating-maps) | An existing key keeps its value on get-or-insert and keeps its position on merge. | [`map_hits_and_empty_merges`](../tests/console/map_sdk.rs), [`map_updates_evaluate_defaults`](../tests/console/map_sdk.rs) |
| [Set operations](language/standard-library.md#set-operations) | The array results contain distinct keys in first occurrence order. Inputs retain their value semantics. | [`set_operations_match_first_occurrence`](../tests/console/collections_sdk.rs), [`set_predicates_only_allocate`](../tests/console/collections_sdk.rs), [`symmetric_difference_reuses`](../tests/console/collections_sdk.rs) |
| [Text and UTC](language/standard-library.md#pure-operations) | Unicode whitespace, exact prefix and suffix removal, nonoverlapping matches, byte-bounded repetition and UTC conversion agree across execution engines. | [`text_classification_and_one_sided_trim`](../tests/console/text_sdk.rs), [`literal_counts_and_bounded`](../tests/console/text_sdk.rs), [`text_removes_one_exact`](../tests/console/text_sdk.rs), [`parse_utc_accepts_only`](../tests/console/time_sdk.rs) |
| [UTC dates and weekdays](language/standard-library.md#utc-dates-and-weekdays) | Unix days round down and ISO weekdays run from Monday (1) through Sunday (7) across the entire signed millisecond range. | [`utc_day_contracts`](../tests/console/time_sdk.rs), [`utc_days_and_iso_weekdays`](../tests/console/time_sdk.rs) |
| [Lexical paths](language/standard-library.md#lexical-paths) | Stems and extensions use the final component. Extension edits preserve mixed separators and enforce a 16 MiB UTF-8 result limit. | [`path_stems_and_extensions`](../tests/console/path_sdk.rs), [`path_extension_limits`](../tests/console/path_sdk.rs), [`path_hover_and_completion`](../tests/projects/editor.rs) |
| [Integer functions](language/standard-library.md#integer-signs-parity-and-common-factors) | Parity, sign and common factors work across the signed range. Only an unrepresentable result fails. | [`scalar_integer_edges`](../tests/console/math_sdk.rs), [`scalar_integer_contracts`](../tests/console/math_sdk.rs) |
| [Shortening arrays](language/standard-library.md#inserting-and-removing-array-elements) | `truncate!` checks bounds before writing. Shared arrays copy only retained rows. | [`shortening_preserves_snapshots`](../tests/console/array_sdk.rs), [`shortening_a_shared_array`](../tests/storage.rs), [`array_shortening_reports`](../tests/projects/queries.rs) |
| [Clearing maps](language/standard-library.md#removing-map-entries) | A clear preserves saved keys and values and resets insertion order. An empty table needs no write. | [`map_clear_preserves_active`](../tests/console/map_sdk.rs), [`map_clear_detaches_only`](../tests/storage.rs) |
| [Integer powers](language/standard-library.md#integer-powers) | `math.pow` checks exact reciprocals for negative exponents and reports overflow when the final integer will not fit. | [`integer_powers_example`](../tests/documentation.rs), [`scalar_integer_edges`](../tests/console/math_sdk.rs) |
| [Standard function and method contracts](tooling/agent-interface.md) | Calls derived from each published signature check arity, argument labels, types, receiver mutation, error and effect sets, and allocation restrictions. | [`standard_function_catalog_calls`](../tests/catalog.rs), [`instance_method_catalog_calls`](../tests/catalog.rs), [`collection_catalog_exposes`](../tests/projects/schemas.rs) |
| [JSON shapes](language/programs.md#json) | A record rejects unknown names, including an empty name. A string-keyed map accepts empty keys. Nested edits preserve the source value and report precise paths on failure. | [`empty_json_records`](../tests/console/json_sdk.rs), [`nested_json_edits`](../tests/console/json_sdk.rs) |
| [Project resolution](tooling/editor.md) | Each resolution sees new entries. Unsaved edits to files with the same name in different packages stay distinct. | [`package_layout_shares`](../src/project/tests.rs), [`open_dependency_overlays`](../tests/projects/editor.rs) |
| [Generic source packages](compiler/projects.md#source-packages) | The consumer specializes library functions against its own types. Private helpers and identically named array and map methods retain their original contracts. | [`exported_generics_keep_private`](../tests/projects/modules.rs), [`exported_generics_resolve_both`](../tests/projects/modules.rs) |
| [Value composition](language/types.md) | Loop exits inherit contextual types. Unsupported result storage identifies the innermost container. | [`loop_exit_hints`](../tests/console.rs), [`result_storage_names`](../tests/check.rs) |
| [Array slices and rotations](language/standard-library.md#slicing-arrays) | Half-open slices check both bounds and preserve snapshots. A rotation accepts any signed distance and writes each moved row once. | [`slice_checks_half_open`](../tests/console/array_sdk.rs), [`rotate_handles_signed_distances`](../tests/console/array_sdk.rs), [`rotate_skips_full_turns`](../tests/storage.rs) |
| [Map positions](language/standard-library.md#reading-a-map-by-position) | Position reads agree with iteration order and preserve nested options, including for records at the width limit. | [`map_positions_read_aligned_rows`](../tests/console/map_sdk.rs), [`map_position_reads_never`](../tests/console/map_sdk.rs), [`optional_lookups_keep_full_width`](../tests/console/array_sdk.rs), [`private_collection_reads`](../tests/console/array_sdk.rs) |
| [Result status](language/standard-library.md#result-status) | Predicates evaluate their receiver once, preserve rollback and enforce ownership of exclusive buffers. | [`result_queries_evaluate_the_receiver`](../tests/console/result_sdk.rs), [`result_queries_observe_slice`](../tests/console/result_sdk.rs), [`result_completion_requires`](../tests/projects/editor.rs) |
| [Ordered search](language/standard-library.md#searching-sorted-arrays) | Lower and upper bounds find the first and last insertion positions with logarithmic comparisons, including for custom orderings. | [`search_bounds_match_linear`](../tests/console/collections_sdk.rs), [`search_bounds_only_charge`](../tests/console/collections_sdk.rs), [`source_pack_keeps_ordered_search`](../tests/projects/modules.rs) |
| [Repeated keys](language/standard-library.md#ordering-and-deduplication) | The uniqueness predicate stops at the first repeated key. Duplicate keys appear once in first-occurrence order. | [`unique_predicate_stops_early`](../tests/console/collections_sdk.rs), [`frequencies_and_ordering_match`](../tests/console/collections_sdk.rs) |
| [Integer midpoints and bounds](language/standard-library.md#integer-midpoints-and-bounds) | Midpoints round down across the signed range. Clamping to a reversed interval fails with `Bounds`. | [`midpoint_and_clamp`](../tests/console/math_sdk.rs), [`integer_midpoints_and_bounds_example`](../tests/documentation.rs) |
| [Text and integer conversions](language/standard-library.md#pure-operations) | ASCII predicates read the full string without allocating. Explicit bases from 2 through 36 support signed limits. Literal replacement selects the first or last match, including overlaps. | [`ascii_classes_require`](../tests/console/text_sdk.rs), [`ascii_classes_scan`](../tests/console/text_sdk.rs), [`text_int_radix_keeps`](../tests/console/text_sdk.rs), [`text_replace_first_and_last`](../tests/console/text_sdk.rs) |
| [File names](language/standard-library.md#lexical-paths) | Replacing a name or stem preserves the directory prefix byte for byte. | [`path_renames_only_replace`](../tests/console/path_sdk.rs) |
| [JSON derivation](language/derivation.md) | A static encoder uses its own concrete record layout. Dynamic encoder values retain dispatch and combined layout checks. | [`json_static_encoders`](../tests/console/json_sdk.rs), [`json_interface_values_dispatch`](../tests/console/json_sdk.rs), [`json_view_use_in_another_file`](../tests/projects/modules.rs) |
| [JSON strings](compiler/performance.md#cross-language-measurements) | UTF-8, escapes and invalid input paths survive block boundaries. | [`json_strings_preserve_utf8`](../tests/console/json_sdk.rs) |
| [Standard library imports](tooling/agent-interface.md) | Unused collection imports contribute no code. Internal helpers stay out of application name lookups and reference queries. | [`fix_removes_unused_collection`](../tests/projects/verification.rs), [`inspect_keeps_sdk_helpers`](../tests/projects/queries.rs) |
| [Compiler identity](tooling/ecosystem.md) | Project-independent catalog queries and the LSP initialize reply identify the executing compiler. | [`capability_queries_identify`](../tests/projects/schemas.rs), [`initialize_reports_the_compiler`](../tests/projects/editor.rs) |

The [candidate checks](tooling/ecosystem.md#verify-a-delivery) cover all three kits, the two language editions of the website, API examples and editor bundles. The deployed preview uses the verified site files.

## Compatibility

| Surface | 1.x commitment |
| --- | --- |
| Source | Preserve the meaning of well-formed programs using the stable profile, including evaluation order, declared calls, failure outcomes, value independence and the effect boundary. A change requiring edits to conforming code needs a major release. Incorrect acceptance of a contract violation is a compiler bug. |
| Public API | Names, parameter labels and order, access modes, result types, visibility, error sets, capability requirements, cost promises and derived JSON shape are observable. Review `panda diff` and `panda diff --effects` before changing a published package. Use [the migration table](language/core-scope.md#migration-from-04) for 0.x source. |
| Projects | Explicit entries, one directory per module, local SemVer dependencies, `Panda.toml` and `Panda.lock` format 1 follow the [project guide](compiler/projects.md). Changed dependencies require `panda pkg lock`. A locked operation rejects drift without updating the lock. |
| CLI and JSON | Use the [documented commands](tooling/cli.md) and [version 1 schemas](tooling/agent-interface.md#json-schemas). Preserve report fields, command exit semantics, diagnostic identities and zero-based half-open UTF-8 byte ranges. Incompatible report changes require a new schema version. Human wording, lint findings, optional optimization choices and memory measurements can evolve. |
| `.pandai` and `.pandao` | A portable library needs the pair from one build with the exact matching compiler version, target `panda-pil` and ABI `pil-values-1`. Repack it and refresh consumer locks when upgrading the compiler. Retain the producer sources. A digest checks content identity and cannot establish publisher trust. |
| Executable artifacts | Rebuild native artifacts for each host. Pair Wasm with the matching Panda host. Byte identity applies to identical locked Wasm inputs and settings on a pinned revision. Native object layout, cross-version Wasm bytes and the platform ABI are outside the source guarantee. |

### Experimental and deferred work

The Rust compiler API, internal PIL instructions, [PIL snapshots](compiler/pil.md#compiler-snapshots), sample layout binary format and storage optimization strategy can change independently of source compatibility. Resource limits are documented per operation. The compiler can reject inputs exceeding its checked nesting, representation and host limits.

The [collection specializations](language/types.md#collections-and-text), [typed codecs](language/programs.md#wire-policy) and [portable library profile](compiler/module-interfaces.md#portable-libraries) define narrower sets than the complete source language. Dependencies outside the portable subset need [source packages](compiler/projects.md#source-packages). Native integration is limited to [C value bindings](compiler/foreign-bindings.md) and the audited zlib adapter. Parallel workers use separate Wasm instances. Arbitrary in-process native calls, shared-memory threads, macros, custom derivation, user-defined cost checks, general operator declarations, unbounded build scripts, a public registry and a JavaScript backend are outside the profile. Direct LLVM emission and full self-hosting are [future work](compiler/bootstrap.md).

## Rebuild the seed

Keep an identified, clean Git revision and its `Cargo.lock`. The seed is the Rust implementation at that revision. Use Rust 1.100.1 for this recipe, Node.js 22 or newer and Python 3.9 or newer. On macOS and Linux install the zlib build prerequisites above. Start with the [shared release checks](roadmap.md#shared-release-checks), including the release build. Then run from the same clean root on a Unix host.

```sh
set -eu
test -z "$(git status --porcelain)"
work=$(mktemp -d)
revision=$(git rev-parse HEAD)
git clone --no-local --no-checkout . "$work/source"
git -C "$work/source" checkout --detach "$revision"
rustup toolchain install 1.100.1 --profile minimal
rustup run 1.100.1 python3 "$work/source/tools/distribute.py" build --install "$work/seed" --target-dir "$work/build"
printf '%s\n' "$revision" > "$work/revision"
rustup run 1.100.1 rustc -vV > "$work/rustc"
node --version > "$work/node"
python3 "$work/source/tools/check-release.py" --panda "$PWD/target/release/panda" \
  --reference "$work/seed/bin/panda" --json > "$work/corpus.json"
python3 tools/check-numbers.py --panda "$work/seed/bin/panda" --cases 4096 --seed 9
python3 tools/check-time.py --panda "$work/seed/bin/panda"
python3 tools/test-filesystems.py "$work/seed/bin/panda"
printf 'Seed and evidence in %s\n' "$work"
```

On Windows use the corresponding `.exe` paths and `python`. Keep the installed compiler, revision, toolchain information and digest report together. The [corpus](../tools/check-release.py) builds two separate project trees, compares Wasm and package files, verifies the [upgraded 0.4 project](language/core-scope.md#upgrade-fixture), consumes libraries without producer source and checks outputs, failures, grants and binary records. Reproduce a failure with the reported command and fixture. The [bootstrap plan](compiler/bootstrap.md#post-10-acceptance) defines the separate fixed-point check required for a later Panda compiler written in Panda.
