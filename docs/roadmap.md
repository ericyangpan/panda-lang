# Panda roadmap

**Implementation target through 1.0.** [Continuous task](#continuous-task-through-10) · [0.5 first program](compiler/first-programs.md) · [Language decisions](language/core-scope.md) · [Self-hosting criteria](compiler/bootstrap.md)

The [0.4 compiler](compiler/projects.md) is the working baseline. The following release scopes and example names are a proposed sequence. A decision about the language does not imply that a feature ships in a given release. Each milestone depends on the previous one and needs both its specific evidence and the [shared checks](#shared-release-checks). A blocked or untested requirement stays open.

| Target | Usable outcome | Primary evidence |
| --- | --- | --- |
| 0.5 | A UTF-8 log checker | Same input and output across three hosts |
| 0.6 | A reusable package with explicit contracts | Migrated examples, negative fixtures and assertion tests |
| 0.7 | Word counting and checked arithmetic | Generic collections, numeric boundaries and cost checks |
| 0.8 | A configuration reader with replaceable data sources | JSON round-trip, interface checks and permission paths |
| 0.9 | A reusable external library | Consumer builds without implementation source and rejects invalid bindings |
| 1.0 | A stable, reproducible compiler and documented language subset | Clean installation, compatibility corpus and reproducible seed |
| Future | The Panda compiler builds itself | Stage 2 and 3 agree and pass conformance tests |

## Continuous task through 1.0

> Work toward all 0.5–1.0 gates in this checkout. Start at the earliest unmet gate. Use the [0.5 brief](compiler/first-programs.md) for the first milestone. Continue through each subsequent milestone without waiting for another prompt. Deliver the working programs, rejection tests and reproducible evidence for every stage.

- Establish the branch, worktree and baseline tests. Preserve unrelated edits. Use focused Conventional Commits. Keep release tags, publication and pushes outside this task.
- Use the [accepted design](language/core-scope.md) for semantics and the [PIL design](compiler/pil.md) for compiler boundaries. Keep proposed spellings and mechanisms distinguishable from accepted language rules. Choose reversible implementation details locally. If an unresolved public contract blocks one feature, identify the decision and continue independent work.
- Check each milestone against its examples, negative cases and [shared checks](#shared-release-checks). Migrate earlier fixtures together with intentional language changes. Keep testing their original behavior. Distinguish a passed check, a failure and a check that could not run.
- The 1.0 target requires all preceding gates and the clean-checkout checks below. Keep the last verified milestone visible if time expires. Report the revision, verified targets, outstanding gates and next executable check. A version bump, a passing demo or a reduced test matrix cannot establish completion.

## 0.5 · Text and standard input

**Deliverable.** Build `examples/0.5/log_check`. A developer can pipe input into a program, inspect its failures and ship a native executable or Wasm module.

- Execute the [reference program and matrix](compiler/first-programs.md#acceptance-matrix) using the embedded runner, an independent Node Wasm host and the native executable. Verify exact UTF-8 output, empty and malformed input, escapes and NUL.
- The application entry runs once. Dependencies and tests cannot start it. Invalid signatures, mixed entry styles and missing effects fail with precise diagnostics.
- Run `init` through `verify`, `run` and both builds in a fresh directory. Preserve the earlier integer, snapshot and rollback examples. Use the current module and test rules until their 0.6 migration.

## 0.6 · Source contracts and modules

**Deliverable.** Split a small account library across two files in one directory. Import it from another module and from a different package. Convert the compiler templates and all examples to the target syntax.

- Apply [binding and call rules](language/core.md). Reject undeclared assignments, live shadowing, writes without permission, missing or reordered labels, record shorthand, implicit non-Unit discard and invalid suffixes. Test `=>`, value capture and a `$` pipeline stage whose input is evaluated once. Reject missing or duplicate placeholders.
- Enforce [directory scope](language/namespaces.md), grouped imports, `pkg`, `pub`, `pub init`, constant field defaults, type methods and private fields. Moving a helper between sibling files preserves access. Moving it to a submodule loses private access. Reject construction that bypasses a factory. Check both consumer packages.
- Complete the [Unit and assertion migration](tooling/testing.md#test-entry-contract). Legacy Boolean entries are rejected. Distinguish an assertion failure, an unchecked test and a trap. Extract `##` API documentation while preserving ordinary comments. Run formatting twice and verify the second pass has no edits.
- Publish a migration table for breaking syntax, module paths and tests. Preserve evaluation order and diagnostic spans. No repair may grant access, invent a field label or convert assertions by dropping a branch.

## 0.7 · Generic data and numbers

**Deliverable.** Implement a word counter over UTF-8 input and a checked calculator. Define the word boundary policy in the example. Publish expected output for empty, repeated and multilingual input.

- Exercise `Array[String]`, `Map[String, Int]`, `Option[T]`, `Result[T, E]`, generic functions and byte buffers. Migrate [lookup](language/types.md#collection-access) to `Option` across the runner, examples and tests. Check negative and upper-bound indices, a missing key, stored zero, stored `None` and propagation via `require(Bounds)`. Reject an escaping view, an overlapping write and use after move.
- Check [text views](language/types.md#collections-and-text) against UTF-8 bytes, Unicode scalars and grapheme fixtures. Reject bare `String.length()`. Verify that every standard collection length agrees with iteration and reads bounded metadata even on its first call.
- Check the [conversion matrix](language/numeric-conversions.md), binary64 `Float`, [128-bit Decimal](language/types.md#decimals) with 34 significant digits, integer overflow, [exact and floor division](language/arithmetic.md). Cover both divisor signs, nonzero remainders, zero divisors and minimum integer edges. Check terminating and repeating decimal quotients, the precision boundary and explicit rounding at a tie. Verify that no implicit fallback changes an exact failure to a rounded success.
- Check [numeric error identities](language/arithmetic.md#numeric-error-identities) independently. An inexact quotient reports `InexactDivision`. Adding a potentially inexact conversion to a division-only contract must expose the missing `PrecisionLoss` until explicitly handled or declared.
- Distinguish nominal types, aliases, interval proofs and runtime `Invalid[T]`. Accept an in-range literal, reject a known bad literal and handle invalid dynamic input. Ensure aliases cannot bypass a constraint. Reject effectful validators.
- Enforce `forbids HeapAlloc` for a documented subset, including generated work and calls. Test an exclusive write, a possible copy-on-write allocation and an unknown callee. Report a concrete violation separately from missing proof. Preserve [storage regression evidence](compiler/memory-report.md).
- Run a deterministic property test and an executable documentation example. Seed a failing property, reduce its input and reproduce the failure from the reported case.

## 0.8 · Interfaces and capabilities

**Deliverable.** Read a configuration through memory and file implementations, decode it, validate it and encode a public view. A second fixture models payment without contacting a real service.

- Check [instance and type-level interfaces](language/interfaces.md) with explicit implementations, two conflicting method names, interface values, constrained generics, `Self`, associated types and error sets. Reject the wrong factory result and ambiguous selection.
- Exercise [bounded associated effects and capability interfaces](language/effects.md). Reject an implementation exceeding its ceiling, direct network access under `uses Payment`, and effects on a pure method. Check the conservative bound for unknown dispatch. A report traces an added host requirement even when the business signature is unchanged.
- Keep `main` free of `within` and `Panda.toml` free of permission lists. On a supported host demonstrate a denied file read and an allowed read using the same artifact. Report unsupported host features explicitly.
- Test malformed JSON, invalid refined fields and private construction. Round-trip a valid public value. Reordered JSON keys do not alter construction semantics. Document the supported codec and numeric policies.

## 0.9 · Module interfaces and external libraries

**Deliverable.** Distribute a precompiled Panda library and a checked compression binding. Consume both through ordinary imports using the [module interface model](compiler/module-interfaces.md).

- Generate the public view, documentation and agent metadata from one checked model. Check a consumer without the producer's private source and link a compatible artifact. Reject missing implementation, wrong target, incompatible ABI and a stale public contract.
- Classify a private edit, public label change and transitive effect expansion correctly. Compare results with a clean rebuild. Preserve private layout information without exposing private fields.
- Exercise a zlib-style adapter with byte round-trips, empty input, checked lengths, invalid level, insufficient capacity and partial native writes. Preserve the caller's inputs on failure. Reject an untrusted binding, missing lifetime evidence and an unsupported no-allocation promise.
- Demonstrate a bounded build or generation step with declared inputs, reproducible output and a refused undeclared resource. Generated code passes ordinary checking. Record target support and trust assumptions. Do not require every native dependency to run on every host.

## 1.0 · Stable supported subset

**1.0 is a promise of stability, not completeness.** The compatibility commitment covers the documented stable subset. Experimental features must be clearly identified. All preceding acceptance gates still apply.

**Deliverable.** An independent checkout can install or build a pinned toolchain, create a package, consume a library, verify it and run a real program using published documentation.

- Publish the supported syntax, standard library surface, target matrix, limitations and compatibility policy for source, interfaces, artifacts and versioned CLI JSON. Mark experimental features explicitly. Every stable rule has a conformance test or a linked executable example.
- Run the 0.5–0.9 acceptance corpus on the supported targets, including rejection cases and cross-host output comparisons. Document any target-specific dependencies. A successful release has no unexplained regressions or hidden fallback.
- Rebuild locked Wasm examples from separate clean directories and compare bytes. Verify native behavior, diagnostics and permissions. Test a clean package upgrade and document breaking migrations from 0.x.
- Retain a known-good seed compiler with build instructions and versioned fixtures. Verify the seed from a clean checkout. Identify any unsupported language or host operations still required by the compiler port.

## Future · Self-hosting

Panda must eventually compile itself. The proposed first target is Wasm after 1.0. [The bootstrap plan](compiler/bootstrap.md) defines the seed, three builds, reproducibility controls and semantic checks. A compiler component written in Panda is an intermediate milestone. The final compiler must rebuild itself without the Rust Panda frontend. The exact release number remains open.

## Shared release checks

From the repository root, use the pinned checkout and its lockfile, a supported Rust toolchain, the host linker and Node. Use the newly built CLI for all subsequent commands. The shell example assumes a Unix-like host.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --release
cargo build --locked --release
export PATH="$PWD/target/release:$PATH"
panda --version
panda verify examples/0.4/report --json
node tools/memory-workloads.mjs
```

Keep the [report regression](../examples/0.4/report/Panda.toml) available through migrations. Verify new locked packages too. Record commit, toolchain versions, targets, commands, observed results and remaining gaps. For each new rule include a success, a boundary and a violation when applicable. Validate changed JSON against the versioned schemas. Preserve prior artifacts on failed builds. No test-count threshold replaces these checks.

## Implemented baseline

### 0.1 · Source to WebAssembly

The compiler parses and checks a single file, including names, types, Console effects and recoverable overflow. It emits a module with an integer printing interface. `panda run examples/0.1/square.pnd` prints `144`.

Acceptance includes independent Wasm validation and execution, recompilation after edits, recursive branches, loops, boundary arithmetic and rejection of invalid programs before execution. See the [test matrix](compiler/wasm-mvp.md).

### 0.2 · Checkable function contracts

- Value types, enums, constructors, `extend`, `@`, `?`, `!`, `mut` parameters and independent modification of ordinary values.
- Exhaustive `match`, `loop` and loops with natural-exit branches. Integer arrays support read-only iteration.
- `fails`, `fail`, `try`, effect composition and propagation, and locations for errors. Results can be stored, passed, returned and matched.
- Single-file diagnostics for tools, with human-readable messages and machine fields derived from the same checks.

[Rectangle](../examples/design/rectangle.pnd) preserves the original value. [First positive](../examples/design/first_positive.pnd) handles empty input. [Transfer](../examples/design/transfer.pnd) checks both updates before committing them. [Readings](../examples/0.2/readings.pnd) handles stored domain and overflow errors. The checker rejects missing mutation permission, invalid propagation and incomplete matches. The next milestone extends failure guarantees to in-place storage.

### 0.3 · Ownership and performance

- The checked IR represents moves, borrows and destruction. Last-use analysis enables storage reuse and reference-count elimination. Ordinary arrays support copy-on-write.
- `take`, [views](../examples/0.3/views.pnd) and [exclusive buffers](../examples/0.3/exclusive.pnd) have checks for invalid escapes, overlapping access and use after move.
- [Failure atomicity](compiler/ownership.md) protects ordinary writable inputs through success-only commits. For exclusive in-place writes, the checker rejects unproven paths through nested calls and loop back edges.
- An experimental host-native target uses Rust and LLVM. It shares the front end and semantic tests with Wasm.

Acceptance includes semantic and failure regressions plus [measured allocation and copy counts](compiler/memory-report.md) for exclusive, shared and snapshot-heavy workloads. Each program uses the same data and updates. A BigInt reference checks all nine observations.

### 0.4 · Projects and agent tools

The [project CLI](compiler/projects.md) supports package creation, locked builds, checking, formatting, tests, documentation and local dependencies. Modules have explicit imports and public declarations. The [agent interface](tooling/agent-interface.md) provides semantic queries, diagnostics, linting, reviewable fixes, cross-module contract differences and memory analysis. Public distribution is outside this milestone.

Acceptance includes identical Wasm builds in separate directories, affected callers after changing a public function or effect alias, and automatic repairs that preserve permissions. The [report application](../examples/0.4/report/src/main.pnd) and [project tests](../tests/projects.rs) exercise these guarantees.

## Outside the scheduled gates

Full self-hosting, mandatory direct LLVM generation, general macros, arbitrary native FFI, concurrency, a public registry, user-defined resource restrictions and a JavaScript backend have no fixed 1.0 requirement. Future targets can include browser, server, embedded and plugin hosts. Each needs explicit capability support and cross-target tests.
