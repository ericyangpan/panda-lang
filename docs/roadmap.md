# Panda roadmap

The compiler implements the [0.1 core](compiler/wasm-mvp.md), [0.2 function contracts](compiler/contracts.md), [0.3 ownership checks and native code](compiler/ownership.md) and [0.4 projects and agent tools](compiler/projects.md). Additional language design areas below have no scheduled version.

## 0.1 · Source to WebAssembly

The compiler parses and checks a single file, including names, types, Console effects and recoverable overflow. It emits a module with an integer printing interface. `panda run examples/0.1/square.panda` prints `144`.

Acceptance includes independent Wasm validation and execution, recompilation after edits, recursive branches, loops, boundary arithmetic and rejection of invalid programs before execution. See the [test matrix](compiler/wasm-mvp.md).

## 0.2 · Checkable function contracts

- Value types, enums, constructors, `extend`, `@`, `?`, `!`, `mut` parameters and independent modification of ordinary values.
- Exhaustive `match`, `loop` and loops with natural-exit branches. Integer arrays support read-only iteration.
- `fails`, `fail`, `try`, effect composition and propagation, and locations for errors. Results can be stored, passed, returned and matched.
- Single-file diagnostics for tools, with human-readable messages and machine fields derived from the same checks.

[Rectangle](../examples/design/rectangle.panda) preserves the original value. [First positive](../examples/design/first-positive.panda) handles empty input. [Transfer](../examples/design/transfer.panda) checks both updates before committing them. [Readings](../examples/0.2/readings.panda) handles stored domain and overflow errors. The checker rejects missing mutation permission, invalid propagation and incomplete matches. The next milestone extends failure guarantees to in-place storage.

## 0.3 · Ownership and performance

- The checked IR represents moves, borrows and destruction. Last-use analysis enables storage reuse and reference-count elimination. Ordinary arrays support copy-on-write.
- `take`, [views](../examples/0.3/views.panda) and [exclusive buffers](../examples/0.3/exclusive.panda) have checks for invalid escapes, overlapping access and use after move.
- [Failure atomicity](compiler/ownership.md) protects ordinary writable inputs through success-only commits. For exclusive in-place writes, the checker rejects unproven paths through nested calls and loop back edges.
- An experimental host-native target uses Rust and LLVM. It shares the front end and semantic tests with Wasm.

Acceptance includes semantic and failure regressions plus [measured allocation and copy counts](compiler/memory-report.md) for exclusive, shared and snapshot-heavy workloads. Each program uses the same data and updates. A BigInt reference checks all nine observations.

## 0.4 · Projects and agent tools

The [project CLI](compiler/projects.md) supports package creation, locked builds, checking, formatting, tests, documentation and local dependencies. Modules have explicit imports and public declarations. The [agent interface](tooling/agent-interface.md) provides semantic queries, diagnostics, linting, reviewable fixes, cross-module contract differences and memory analysis. Public distribution is outside this milestone.

Acceptance includes identical Wasm builds in separate directories, affected callers after changing a public function or effect alias, and automatic repairs that preserve permissions. The [report application](../examples/0.4/report/src/main.panda) and [project tests](../tests/projects.rs) exercise these guarantees.

## Open design areas

| Topic | Constraints |
| --- | --- |
| [Basic types](language/types.md) | Numeric widths, conversions, Unicode, missing values |
| Collections and generics | Literals, indexing, ranges, constraints, persistent and contiguous storage |
| Polymorphism | Interfaces, type identity, method resolution and operator ownership |
| Closures and patterns | Capture, borrowing, effect polymorphism, destructuring and error unions |
| Modules and packages | Private fields, extension imports, compatibility and package distribution |
| Concurrency | Structured concurrency, cancellation, thread sharing and borrows across suspension |
| Host interfaces | Browser bindings, WASI, native ABI, effects and permissions |
| Metaprogramming | Costs and benefits of compile-time evaluation, macros and reflection |

Longer-term targets include applications, browsers, plugins and performance-sensitive native programs. A JavaScript backend remains an interoperability option. Cross-target tests must cover numeric behavior, strings, resource lifetimes and missing host capabilities.

Further candidate examples include Hello World and FizzBuzz for formatting, word counts for collections, JSON parsing for recursive types, vector arithmetic for overloading, file copying and audio processing for ownership, HTTP services for concurrency and agent tools in restricted hosts.
