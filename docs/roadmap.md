# Panda roadmap

The [ecosystem roadmap](ecosystem-roadmap.md) covers the Cookbook, developer tools, agent workflows, distribution and package publishing.

**Implementation target through 1.0.** [Continuous implementation brief](implementation-1.0.md) · [Design freeze](freeze-1.0.md) · [0.5 first program](compiler/first-programs.md) · [Language decisions](language/core-scope.md) · [Self-hosting criteria](compiler/bootstrap.md)

The [project guide](compiler/projects.md) describes the compiler. The [supported profile](release-1.0.md) maps 1.0 contracts to conformance tests. The following milestones define implementation and acceptance targets. The [freeze](freeze-1.0.md) distinguishes accepted design from working defaults. Each milestone depends on the previous one and needs both its specific evidence and the [shared checks](#shared-release-checks). A blocked or untested requirement stays open.

| Target | Usable outcome | Primary evidence |
| --- | --- | --- |
| 0.5 | A UTF-8 log checker | Same input and output across three hosts |
| 0.6 | A reusable package with explicit contracts | Migrated examples, negative fixtures and assertion tests |
| 0.7 | Word counting and checked arithmetic | Generic collections, numeric boundaries and cost checks |
| 0.8 | A configuration reader with replaceable data sources | JSON round-trip, interface checks and permission paths |
| 0.9 | A reusable external library | Consumer builds without implementation source and rejects invalid bindings |
| 0.10 | A development build of the initial language profile | Compatibility corpus and cross-platform build checks |
| 0.11 | Composable types and collections | Growable arrays, ordered maps, [generic records](language/types.md#generic-records), nested values, rollback and storage measurements |
| 0.12 | Practical standard library | A standalone command-line data processing tool |
| 0.13 | Agent and editor support | [Multiple diagnostics and capability discovery](tooling/agent-interface.md), a [language server](tooling/editor.md) and a reproducible [agent benchmark](tooling/agent-benchmark.md) |
| 0.14 | Interoperability and networking | [C value bindings](compiler/foreign-bindings.md), [HTTP requests](language/programs.md#host-backed-standard-modules) and a [SQLite application](compiler/foreign-bindings.md#sqlite-example) |
| 0.15 | Concurrent services | [Isolated parallel workers](language/concurrency.md) and a [local HTTP service](language/concurrency.md#request-handling) |
| 0.16 | Packages and distribution | [Pinned Git dependencies](compiler/projects.md#pinned-git-dependencies), [source packages](compiler/projects.md#source-packages) and [installation, upgrades and rollback](tooling/installation.md) |
| 0.17 | Performance and reliability | [Cross-language benchmarks](compiler/performance.md), [randomized tests](compiler/performance.md#differential-execution) and a [large multi-package build](compiler/performance.md#multi-package-projects) |
| 0.18 | Self-hosting preparation | [A Panda lexer and multi-file constant compiler](compiler/bootstrap.md#panda-front-end), seed comparisons and independently checked Wasm exports |
| 0.19 | Standard library composition | A [stock report](../examples/README.md#019-stock-report) uses ordered counts, map snapshots and checked integer reductions. [Method queries](tooling/editor.md) identify the contracts behind concrete calls. |
| 0.20 | Ordered collection edits | The [dispatch planner](../examples/README.md#020-dispatch) uses array insertion, removal and pop with ordered map deletion. A failed booking rolls back both collections. |
| 0.21 | Standard library operations | [Array and map updates, set algebra, text, UTC and integer operations](language/standard-library.md) with [independent models](compiler/performance.md#differential-execution) and checked allocation costs |
| 0.22 | Standard library contracts | [Snapshot-preserving edits and optional values](language/standard-library.md), [exact powers](language/standard-library.md#integer-powers), [file names](language/standard-library.md#lexical-paths) and [checked standard calls](../tests/catalog.rs) |
| 0.23 | Querying collections and processing JSON | The [latency report](../examples/README.md#023-latency-report) combines [binary searches](language/standard-library.md#searching-sorted-arrays) with [integer midpoints](language/standard-library.md#integer-midpoints-and-bounds). [JSON workloads](compiler/performance.md#cross-language-measurements) cover long and escaped strings. |
| 0.24 | Joint verification | [Strict receipts and candidate manifests](tooling/ecosystem.md) bind three clean source revisions, installed kits and editor bundles to their actual contents. |
| 0.25 | Version-aware documentation and clients | [Local compiler discovery](tooling/agent-interface.md#query-the-local-compiler), LSP handshakes and [pinned documentation](tooling/ecosystem.md#find-the-matching-version) keep examples, search and editor services aligned with the selected compiler. |
| 0.26 | Ordered calls and development automation | [Required labels and constant defaults](language/core.md#signatures-and-calls) share a binding model across host targets. [Change impact](tooling/ecosystem.md#change-impact) selects checks for the affected parts of a release. |
| 1.0 RC | Compatibility review | Independent projects, migration coverage and a reviewed list of stable contracts |
| 1.0 | A stable, reproducible compiler and documented language subset | Clean installation, compatibility corpus and reproducible seed |
| Future | The Panda compiler builds itself | Stage 2 and 3 agree and pass conformance tests |

## Development versions

**Features must compose.** A record accepted as a function argument should also work as a collection element, a generic argument and a nested value where the same ownership constraints hold. The [storage contract](language/memory.md#storage-roles) defines the boundary between library code and runtime primitives.

**Panda should be powerful enough to build its own standard library.** Standard algorithms and collection policies belong in Panda source. The compiler checks their types, effects and ownership. Runtime code manages raw storage, reference counts and host interfaces. The same safe abstractions are available to applications and library authors.

**The standard library should have no special privileges.** Library authors should be able to express the same public contracts and implement the same algorithms as the SDK. Compiler and host primitives have a narrow role in representation, storage and external operations. Standard and user code must obey the same rules for implementation ownership, effects, failures and resource guarantees.

See the [development conformance index](release-1.0.md#development-coverage-through-026) for executable checks through 0.26. The 0.x series consists of development versions. The 1.0 profile describes the compatibility target. Full compiler self-hosting belongs to a later milestone.

## Continuous task through 1.0

Use the [implementation brief](implementation-1.0.md) for execution order, migration dependencies, clean builds and handoff. The stage criteria below are cumulative.

## 0.5 · Text and standard input

**Deliverable.** Build `examples/0.5/log_check`. A developer can pipe input into a program, inspect its failures and ship a native executable or Wasm module.

- Execute the [reference program and matrix](compiler/first-programs.md#acceptance-matrix) using the embedded runner, an independent Node Wasm host and the native executable. Verify exact UTF-8 output, empty and malformed input, escapes and NUL.
- Standalone files and applications run an [explicit `main`](language/programs.md#entry-and-scripts) exactly once. Accept `Unit` success and declared failures and effects. Reject top-level execution even without `main`, duplicate or missing executable entries, invalid signatures and undeclared failures or effects. Dependencies and tests cannot start the application.
- Run `init` through `verify`, `run` and both builds in a fresh directory. Migrate executable examples, templates and generated fixtures to `main`. Preserve integer, snapshot and rollback behavior. Keep file-based modules and Boolean tests until their 0.6 migration.

## 0.6 · Source contracts and modules

**Deliverable.** Split a small account library across two files in one directory. Import it from another module and from a different package. Convert the compiler templates and all examples to the target syntax.

- Apply [binding and call rules](language/core.md). Reject undeclared assignments, live shadowing, writes without permission, missing or reordered labels, record shorthand, implicit non-Unit discard and invalid suffixes. Test `=>`, value capture and a `$` pipeline stage whose input is evaluated once. Reject missing or duplicate placeholders.
- Enforce [directory scope](language/namespaces.md), grouped imports, `pkg`, `pub`, `pub init`, constant field defaults, type methods and private fields. Moving a helper between sibling files preserves access. Moving it to a submodule loses private access. Reject construction that bypasses a factory. Check both consumer packages.
- Check that the root module owns its single entry even after a sibling file move. Complete the [Unit and assertion migration](tooling/testing.md#test-entry-contract). Legacy Boolean entries are rejected. Distinguish an assertion failure, an unchecked test and a trap. Extract `##` API documentation while preserving ordinary comments. Run formatting twice and verify the second pass has no edits.
- Publish a migration table for breaking syntax, module paths and tests. Preserve evaluation order and diagnostic spans. Check [tool responsibilities](tooling/verification.md#command-responsibilities) on an invalid constructor. Neither completion nor repair may infer labels from bare variables. No repair may grant access or convert assertions by dropping a branch.

## 0.7 · Generic data and numbers

**Deliverable.** The [word counter and calculator](../examples/README.md#07-programs) include expected results for empty, repeated and multilingual input, checked operations and rounding. The [three-host fixtures](../tests/console.rs) and [numeric reference](../tools/check-numbers.py) exercise the same backends.

- Check generic enum payloads, a single payload with and without its label, nested patterns and missing `Ok(None)`. Reject outer wildcard matches on closed enums and preserve payload wildcards. Exercise `Array[String]`, `Map[String, Int]`, `Option[T]`, `Result[T, E]`, generic functions and byte buffers. Migrate [lookup](language/types.md#collection-access) to `Option` across the runner, examples and tests. Check negative and upper-bound indices, a missing key, stored zero, stored `None` and propagation via `require(Bounds)`. Reject an escaping view, an overlapping write and use after move.
- Check [text views](language/types.md#collections-and-text) against UTF-8 bytes, Unicode scalars and grapheme fixtures. Reject bare `String.length()`. Verify that every standard collection length agrees with iteration and reads bounded metadata even on its first call.
- Check the [conversion matrix](language/numeric-conversions.md), binary64 `Float`, [128-bit Decimal](language/types.md#decimals) with 34 significant digits, integer overflow, [exact and floor division](language/arithmetic.md). Cover both divisor signs, nonzero remainders, zero divisors and minimum integer edges. Check terminating and repeating decimal quotients, the precision boundary and explicit rounding at a tie. Verify that no implicit fallback changes an exact failure to a rounded success.
- Check [numeric error identities](language/arithmetic.md#numeric-error-identities) independently. An inexact quotient reports `InexactDivision`. Adding a potentially inexact conversion to a division-only contract must expose the missing `PrecisionLoss` until explicitly handled or declared.
- Distinguish nominal types, aliases, interval proofs and runtime `Invalid[T]`. Accept an in-range literal, reject a known bad literal and handle invalid dynamic input. Ensure aliases cannot bypass a constraint. Reject effectful validators.
- Enforce `forbids HeapAlloc` for a documented subset, including generated work and calls. Test an exclusive write, a possible copy-on-write allocation and an unknown callee. Report a concrete violation separately from missing proof. Preserve [storage regression evidence](compiler/memory-report.md).
- Run a deterministic property test and an executable documentation example. Seed a failing property, reduce its input and reproduce the failure from the reported case.

## 0.8 · Interfaces and capabilities

**Deliverable.** The [configuration and payment examples](../examples/README.md#08-programs) exercise both memory and file sources, typed codecs and an offline transport. The [three-host fixtures](../tests/console.rs) compare successful and refused access.

- Check [instance and type-level interfaces](language/interfaces.md) with explicit implementations, two conflicting method names, interface values, constrained generics, `Self`, associated types and error sets. Reject the wrong factory result and ambiguous selection.
- Exercise [bounded associated effects and capability interfaces](language/effects.md). Reject an implementation exceeding its ceiling, direct network access under `uses Payment`, and effects on a pure method. Check the conservative bound for unknown dispatch. A report traces an added host requirement even when the business signature is unchanged.
- Keep `main` free of `within` and `Panda.toml` free of permission lists. On a supported host demonstrate a denied file read and an allowed read using the same artifact. Report unsupported host features explicitly.
- Enforce [derive](language/derivation.md) independently for encoding and decoding. Reject empty or mixed bodies, duplicate implementations, field lists, user-defined derivation and unsupported field types. Reject a hidden field even with a default. A record with public fields and no `pub init` can derive encoding alone. Compare manual and generated behavior on the same wire representation.
- Run the [JSON matrix](language/programs.md#json), including malformed input, exact numbers, missing keys, defaults, explicit null, duplicate keys and private construction. Invalid refined data must fail at the original field path. Round-trip a valid public value. Reordered JSON keys do not alter construction semantics. Document the supported codec and numeric policies.

## 0.9 · Module interfaces and external libraries

See the [portable package](compiler/module-interfaces.md#portable-libraries), [zlib adapter](compiler/module-interfaces.md#native-zlib) and [bounded generation](compiler/module-interfaces.md#bounded-source-generation) profiles.

**Deliverable.** Distribute a precompiled Panda library and a checked compression binding. Consume both through ordinary imports using the [module interface model](compiler/module-interfaces.md).

- Generate the public view, documentation and agent metadata from one checked model. Check a consumer without the producer's private source and link a compatible artifact. Reject missing implementation, wrong target, incompatible ABI and a stale public contract.
- Classify a private edit, public label change, derived JSON field change and transitive effect expansion correctly. Compare results with a clean rebuild. Preserve private layout information without exposing private fields.
- Exercise a zlib-style adapter with byte round-trips, empty input, checked lengths, invalid level, insufficient capacity and partial native writes. Preserve the caller's inputs on failure. Reject an untrusted binding, missing lifetime evidence and an unsupported no-allocation promise.
- Demonstrate a bounded build or generation step with declared inputs, reproducible output and a refused undeclared resource. Generated code passes ordinary checking. Record target support and trust assumptions. Do not require every native dependency to run on every host.

## 1.0 · Stable supported subset

**1.0 is a promise of stability, not completeness.** The compatibility commitment covers the documented stable subset. Experimental features must be clearly identified. All preceding acceptance gates still apply.

**Deliverable.** An independent checkout can install or build a pinned toolchain, create a package, consume a library, verify it and run a real program using published documentation.

- Publish the supported syntax, [standard library and prelude](language/programs.md#standard-library), target matrix, limitations and compatibility policy for source, interfaces, artifacts and versioned CLI JSON. Mark experimental features explicitly. Every stable rule has a conformance test or a linked executable example.
- Run the 0.5–0.9 acceptance corpus on the supported targets, including rejection cases and cross-host output comparisons. Document any target-specific dependencies. A successful release has no unexplained regressions or hidden fallback.
- Rebuild locked Wasm examples from separate clean directories and compare bytes. Verify native behavior, diagnostics and permissions. Test a clean package upgrade and document breaking migrations from 0.x.
- Run the [independent rebuild](implementation-1.0.md#independent-rebuild). Retain a known-good seed compiler with build instructions and versioned fixtures. Verify the seed from a clean checkout. Identify any unsupported language or host operations still required by the compiler port.

## Future · Self-hosting

Panda must eventually compile itself. The proposed first target is Wasm after 1.0. [The bootstrap plan](compiler/bootstrap.md) defines the seed, three builds, reproducibility controls and semantic checks. A compiler component written in Panda is an intermediate milestone. The final compiler must rebuild itself without the Rust Panda frontend. The exact release number remains open.

## Shared release checks

From the repository root, use the pinned checkout and its lockfile, the [compiler build prerequisites](tooling/installation.md#build-paths), [native build tools](tooling/installation.md#native-build-requirements) and Node. Use the newly built CLI for all subsequent commands. The shell example assumes a Unix-like host.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --release
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
export PATH="$PWD/target/release:$PATH"
panda --version
panda verify examples/0.4/report --json
node tools/memory-workloads.mjs target/release/panda 16384
```

Keep the [report regression](../examples/0.4/report/Panda.toml) available through migrations. Verify new locked packages too. Record commit, toolchain versions, targets, commands, observed results and remaining gaps. For each new rule include a success, a boundary and a violation when applicable. Validate changed JSON against the versioned schemas. Preserve prior artifacts on failed builds. No test-count threshold replaces these checks.

## Implemented baseline

### 0.1 · Source to WebAssembly

The compiler parses and checks a single file, including names, types, Console effects and recoverable overflow. It emits a module with an integer printing interface. `panda run examples/0.1/square.panda` prints `144`.

Acceptance includes independent Wasm validation and execution, recompilation after edits, recursive branches, loops, boundary arithmetic and rejection of invalid programs before execution. See the [test matrix](compiler/wasm-mvp.md).

### 0.2 · Checkable function contracts

- Value types, enums, constructors, `extend`, `@`, `?`, `!`, `mut` parameters and independent modification of ordinary values.
- Exhaustive `match`, `loop` and loops with natural-exit branches. Integer arrays support read-only iteration.
- `fails`, `fail`, `try`, effect composition and propagation, and locations for errors. Results can be stored, passed, returned and matched.
- Single-file diagnostics for tools, with human-readable messages and machine fields derived from the same checks.

[Rectangle](../examples/design/rectangle.panda) preserves the original value. [First positive](../examples/design/first_positive.panda) handles empty input. [Transfer](../examples/design/transfer.panda) checks both updates before committing them. [Readings](../examples/0.2/readings.panda) handles stored domain and overflow errors. The checker rejects missing mutation permission, invalid propagation and incomplete matches. The next milestone extends failure guarantees to in-place storage.

### 0.3 · Ownership and performance

- The checked IR represents moves, borrows and destruction. Last-use analysis enables storage reuse and reference-count elimination. Ordinary arrays support copy-on-write.
- `take`, [views](../examples/0.3/views.panda) and [exclusive buffers](../examples/0.3/exclusive.panda) have checks for invalid escapes, overlapping access and use after move.
- [Failure atomicity](compiler/ownership.md) protects ordinary writable inputs through success-only commits. For exclusive in-place writes, the checker rejects unproven paths through nested calls and loop back edges.
- The 0.3 host-native target used Rust and LLVM. The [current native target](compiler/llvm.md) emits LLVM IR directly and shares the front end and semantic tests with Wasm.

Acceptance includes semantic and failure regressions plus [measured allocation and copy counts](compiler/memory-report.md) for exclusive, shared and snapshot-heavy workloads. Each program uses the same data and updates. A BigInt reference checks all nine observations.

### 0.4 · Projects and agent tools

The [project CLI](compiler/projects.md) supports package creation, locked builds, checking, formatting, tests, documentation and local dependencies. Modules have explicit imports and public declarations. The [agent interface](tooling/agent-interface.md) provides semantic queries, diagnostics, linting, reviewable fixes, cross-module contract differences and memory analysis. Public distribution is outside this milestone.

Acceptance includes identical Wasm builds in separate directories, affected callers after changing a public function or effect alias, and automatic repairs that preserve permissions. The [report application](../examples/0.4/report/src/main.panda) and [project tests](../tests/projects.rs) exercise these guarantees.

## Outside the scheduled gates

Full self-hosting, general macros, arbitrary in-process FFI, shared-memory concurrency, a public registry, user-defined resource restrictions and a JavaScript backend have no fixed 1.0 requirement. Future targets can include browser, server, embedded and plugin hosts. Each needs explicit capability support and cross-target tests.
