<h1>
  <a href="https://dotpanda.dev/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/brand/panda-dark.svg">
      <img src="docs/brand/panda.svg" width="244" alt="Panda">
    </picture>
  </a>
</h1>

**English** · [简体中文](docs/README.zh-Hans.md)

Panda is a statically typed programming language. Its code is easy for humans to read, easy for agents to write, and verified by the compiler.

A function declares what it returns, how it can fail and which external capabilities it needs. The compiler checks each call against that contract.

**Panda 0.26.0** is a development version. It compiles standalone files and multi-package projects to WebAssembly and native executables. It supports explicit entries, UTF-8 strings, standard input, value types, checked mutation, effect aliases, recoverable errors, borrowed views and exclusive buffers. Save Panda source files with the `.panda` extension, as in [`square.panda`](examples/0.1/square.panda).

```panda
fn square(x: Int) -> Int
  fails Overflow

  try (x * x)

fn main()
  uses Console

  match square(12)
    Ok(value) -> do print(value)
    Err(_) -> do print(-1)
```

The program prints `144`. Multiplication is pure, but the square of a signed 64-bit integer can overflow. `try` propagates that failure. The caller chooses how to handle it. `do` marks the console interaction.

Both `square(12)` and `square(x: 12)` are valid. In a [parameter list](docs/language/core.md#signatures-and-calls), `*` marks the start of required labels. For example, `fn connect(host: String, *, port: Int = 443, timeout: Int = 30)` accepts `connect(host, timeout: 60)` and uses the default port.

**[Target profile for Panda 1.0](docs/release-1.0.md)** · [Conformance tests](docs/release-1.0.md#conformance-index) · [Compatibility](docs/release-1.0.md#compatibility) · [0.26 upgrade notes](docs/release-1.0.md#upgrading-to-026) · [Upgrade from 0.x](docs/language/core-scope.md#migration-from-04) · [Rebuild the seed](docs/release-1.0.md#rebuild-the-seed)

Use the [documentation index](https://dotpanda.dev/versions.json) to match the [English](https://dotpanda.dev/docs/) or [Chinese](https://dotpanda.dev/zh-Hans/docs/) reference to `panda --version`. The [local guides](docs/language/core-scope.md) describe this checkout. See [ecosystem verification](docs/tooling/ecosystem.md) for the source commits, installation checks and matching editor builds.

## Quick start

For a prebuilt development kit, see [offline installation, upgrades and rollback](docs/tooling/installation.md). To build Panda itself from source, the [release builder](docs/tooling/installation.md#build-paths) needs stable Rust 1.88 or newer, Cargo, Clang, the host SDK and linker, and Python 3.9+. macOS kit builds also require CMake and Ninja or Make. Run the following commands from the repository root.

```sh
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
export PATH="$PWD/target/release:$PATH"
panda capabilities --find join
panda capabilities std.text.split --json
panda capabilities Array.get --json
panda check examples/0.1/square.panda
panda lint examples/0.1/square.panda
panda check --json examples/design/transfer.panda
panda run examples/0.1/square.panda
panda run examples/0.2/readings.panda
printf '熊猫 ERROR\n' | panda run --locked examples/0.5/log_check
panda build examples/0.1/square.panda -o target/square.wasm
panda run --profile memory examples/0.3/exclusive.panda
```

Plain `check` and `build` are silent on success. `check --json` prints a [structured report](docs/tooling/agent-interface.md) with a [versioned JSON schema](docs/tooling/agent-interface.md#json-schemas). By default, `build` puts package artifacts in `target/wasm/` or `target/native/`. Single files use `target/standalone/wasm/` or `target/standalone/native/` beside the source. `run` uses an embedded Wasm host. Run trusted programs only. The [console host](docs/compiler/first-programs.md) supports printing `Int`, `Float`, `Decimal`, `Bool` and `String` values and reading up to 16 MiB of UTF-8 at a time. It imposes no execution deadline.

## Editor support

Configure an [LSP client](docs/tooling/editor.md) to run `panda lsp` for `.panda` files. It checks unsaved documents, reports independent errors, shows resolved signatures and API comments, locates declarations and references, suggests names and formats a document on request.

## Filtering logs

The [line filter](examples/README.md#017-line-filter) reads [one UTF-8 line](docs/language/standard-library.md#line-input) at a time. It accepts streams longer than 16 MiB and prints matching lines as they arrive.

```sh
printf 'info ready\nERROR 熊猫\n' | panda run examples/0.17/find_lines --locked -- error --ignore-case --line-number
```

## A compiler front end in Panda

The [front end](examples/README.md#018-panda-front-end) tokenizes its own source and resolves integer constants across explicitly granted files. Its Wasm writer exports the constants as immutable globals. The [bootstrap guide](docs/compiler/bootstrap.md#panda-front-end) defines this subset and the remaining work for self-hosting.

```sh
printf 'const answer = base * 2\nconst base = 21\n' | panda run examples/0.18/frontend --locked -- constants
```

## Converting CSV to JSON

The [CSV converter](examples/csv_to_json/README.md) treats every field as text. Use `--header` to produce one object per row, preserving leading zeros and quoted line breaks.

```sh
panda run examples/csv_to_json --locked -- --header < examples/csv_to_json/orders.csv
```

In your own project, run `panda pkg add csv --sdk` and import `csv`. Use `panda doc vendor/csv --locked` to read the installed API. The [bundled packages](docs/compiler/projects.md#bundled-sdk-packages) also cover Base64, hexadecimal bytes and URL components. All four install offline.

## Processing JSON

Use a [JSON literal](docs/language/json-literals.md) for a fixed request or event. The compiler checks the JSON and produces a compact `String`. Use `json.decode[T]` to read a typed value.

The [latency report](examples/README.md#023-latency-report) computes a median and counts requests below, at and above each time limit. It sorts the samples once and uses two binary searches for each limit.

```sh
panda verify examples/0.23/latency
panda run examples/0.23/latency --locked < examples/0.23/latency/samples.json
```

The [album comparison](examples/README.md#022-photo-album-changes) reads two JSON lists of photo paths. It reports each added or removed path once, in first occurrence order, and uses the file stem as the title of each new photo.

The [stock report](examples/README.md#019-stock-report) counts product codes in a JSON array. Its unit and property tests check empty input, scan order and the total number of items.

```sh
panda verify examples/0.19/stock_report
panda run examples/0.19/stock_report --locked < examples/0.19/stock_report/scans.json
```

The [dispatch planner](examples/README.md#020-dispatch) inserts deliveries into a route, restores the waiting list after an invalid insertion and undoes successful bookings in reverse order.

The [orders application](examples/0.12/orders/src/main.panda) groups orders by customer and sums their decimal amounts. It accepts a filename or standard input and an optional status filter. See the [standard library reference](docs/language/standard-library.md) and [cross-language measurements](docs/compiler/performance.md#cross-language-measurements) for typed arrays, string-keyed maps and individual codec operations.

```sh
panda run examples/0.12/orders -- - paid < examples/0.12/orders/orders.json
```

## Concurrent programs

`panda batch` runs independent input lines with ordered output. `panda serve` starts a loopback HTTP service with a separate Wasm instance per request. Both use [bounded workers](docs/language/concurrency.md).

```sh
printf '10\n-23\n' | panda batch benchmarks/agent/reference/square.panda --workers 2
panda verify examples/0.15/word_service --host serve
panda serve examples/0.15/word_service --locked --listen 127.0.0.1:8080
```

## Network and native adapters

The [status client](examples/0.14/fetch/src/main.panda) reads JSON from a [granted HTTP(S) endpoint](docs/language/programs.md#host-backed-standard-modules). The [SQLite application](docs/compiler/foreign-bindings.md#sqlite-example) counts labels using a checked C adapter. Both programs run on WebAssembly and native targets. The runtime requires an explicit grant for each external resource.

## Collections and numbers

The [order index](examples/0.11/order_index.panda) groups records by customer in a `Map[String, Array[Order]]`. The standard library implements [array growth](sdk/std/array.panda) and [ordered maps](sdk/std/map.panda) in Panda. The compiler and runtime own the checked storage operations. See [collection semantics](docs/language/types.md#collections-and-text) and [storage measurements](docs/compiler/memory-report.md).

[Set operations](docs/language/standard-library.md#set-operations) preserve first occurrence order. Use [`swap!` and `reverse!`](docs/language/standard-library.md#reordering-arrays) for indexed edits, or [`get_or_insert!` and `merge!`](docs/language/standard-library.md#updating-maps) to update keyed records. The [integer helpers](docs/language/standard-library.md#integer-signs-parity-and-common-factors) cover all signed 64-bit inputs and report overflow on unrepresentable results.

The [word counter](examples/0.7/word_count/src/main.panda) uses a map and matches `Some` and `None` on lookup. The [calculator](examples/0.7/calculator/src/main.panda) demonstrates checked arithmetic, exact decimal division and explicit rounding. Run their [properties and documentation examples](docs/tooling/testing.md) with the same runner as fixed tests.

```sh
printf '熊猫 panda 熊猫\n' | panda run examples/0.7/word_count --locked
printf '5 decimal 2\n' | panda run examples/0.7/calculator --locked
panda test examples/0.7/calculator --seed 42 --json
panda verify examples/0.7/word_count
```

[Collection views](docs/language/types.md#collections-and-text) select the unit of iteration. `get` reports absence. Use [`value_or`](docs/language/standard-library.md#optional-values) to supply a default or `require` to return a chosen failure. A [resource contract](docs/language/memory.md#storage-cost-contracts) can rule out heap allocation at compile time. Use `python3 tools/check-numbers.py --panda target/release/panda` to compare numeric behavior on the three hosts with an independent reference.

## Interfaces, capabilities and JSON

The [configuration reader](examples/0.8/config/src/main.panda) validates a port, fills in a missing default and prints a compact object. It reads from memory in a test and from a file in the application. The host grants access to an exact relative path in its current directory. The [payment example](examples/0.8/mock_payment/src/main.panda) uses an offline response.

```sh
panda verify examples/0.8/config
(cd examples/0.8/config && panda run --locked --allow-read config.json)
panda inspect main --project examples/0.8/mock_payment --json
panda run examples/0.8/mock_payment --locked --mock-network receipt
```

Use [interface values and generic bounds](docs/language/interfaces.md) to select behavior, [capability contracts](docs/language/effects.md) to bound implementations and [JSON derivation](docs/language/derivation.md) to request encoding and decoding separately.

## Libraries and generated code

[Git dependencies](docs/compiler/projects.md#pinned-git-dependencies) use an explicit commit. Restore a checkout with `panda pkg fetch --locked`. `panda pkg pack --source demo -o demo-source` exports a [relocatable source project](docs/compiler/projects.md#source-packages) with all resolved dependencies for offline builds.

For a locked library, `panda pkg pack` emits [`Panda.pandai` and `Panda.pandao`](docs/compiler/module-interfaces.md#portable-libraries). The interface describes the public API. The object contains its portable implementation. Consumers use `panda pkg add` and ordinary imports even without the producer's source. The compiler verifies both files. A [native SDK package](docs/compiler/module-interfaces.md#native-zlib) exposes system zlib on macOS and Linux. The [generator](docs/compiler/module-interfaces.md#bounded-source-generation) runs only on an explicit request and checks the whole project before installing its output.

```sh
panda pkg generate examples/0.9/features --input options.json --json
panda verify examples/0.9/features
panda run examples/0.9/features --locked
panda inspect main --project examples/0.9/compression --locked --json
```

## Projects and agent tools

The [account library](examples/0.6/bank/src/accounts/account.panda) uses directory modules and a type-level factory. The [statement app](examples/0.6/statement/src/application.panda) checks its public API from another package. See the [migration table](docs/language/core-scope.md#migration-from-04) for bindings, labels, module identities, construction and tests.

```sh
panda verify examples/0.6/bank
panda verify examples/0.6/statement
panda doc examples/0.6/bank
panda run examples/0.6/statement --locked
```

Try the [report project](examples/0.4/report/src/main.panda) from this repository. It checks a local dependency and rolls back a batch when any reading fails.

```sh
panda build examples/0.4/report --locked
panda verify examples/0.4/report
panda run examples/0.4/report --locked
panda inspect Output --impact --project examples/0.4/report
panda inspect normalize --memory --project examples/0.4/report
```

Run `panda init demo` to create or initialize a directory. Omit the path for the current directory. Add `--lib` for a library. Use `panda init 气象站 --name weather_station` to give a Unicode application an ASCII package name.

Both templates put tests in `src/math/square_test.panda` beside `square.panda`. Run `panda test --locked` in the project directory. In a fresh application, `panda run --locked` prints `144`. Use `panda doc` to read the public API. The [project guide](docs/compiler/projects.md) covers modules, dependencies and reproducibility.

Run [`panda verify`](docs/tooling/verification.md) to check, lint and test a locked project. Use `panda check` for language errors and `panda lint` for layout, naming, unused imports and unnecessary permissions.

Use [`panda review ../approved --project .`](docs/tooling/agent-interface.md#baseline-review) to check an edit against a trusted locked copy. It verifies both projects and replays the original tests on the new implementation. Add `--protect 'eligible?'` to flag changes to a named rule and its dependencies even when the tests still pass.

Run `panda fmt` for layout alone or `panda fix` for all verified repairs. Preview either command with `--dry-run`.

## Native builds and verification

`panda build` emits WebAssembly by default. Use `--target native` for a host executable. Panda [emits LLVM IR directly](docs/compiler/llvm.md) and links precompiled SDK components for the [current host](docs/tooling/installation.md#native-build-requirements). The macOS kit includes LLVM and LLD in the compiler. It can compile native applications without Xcode or Command Line Tools. Building an application with an installed Panda compiler requires no Rust toolchain, Cargo or C compiler. Native builds default to [balanced optimization](docs/tooling/cli.md#native-optimization). Use `--optimize size` for compact code or `--optimize speed` for throughput.

```sh
mkdir -p target
panda build examples/0.3/views.panda --target native -o target/views
./target/views
```

The [SDK](sdk/README.md) includes an experimental [GUI package](sdk/gui/README.md) that provides a window and a WebView. The [DeepSeek Chat example](examples/desktop/deepseek/README.md) builds on macOS with `--target native --host gui` and runs its event loop in Panda.

Node.js is needed for the independent host and the full test suite. The standalone zlib bridge tests on macOS and Linux require `rustc`, a C11 compiler named `cc`, development headers and system zlib from 1.2.9 through 1.x. Run `python3 tools/check-zlib.py --panda target/release/panda` on those systems to check interoperability. Add `--bridge` to include the reference bridge tests. The host consumes the binary directly and preserves all 64 bits of an integer.

The [change impact guide](docs/tooling/ecosystem.md#change-impact) maps features to checks and companion updates. With `panda` on `PATH` or `PANDA` set to the executable, run `python3 tools/change_impact.py` for a local summary. [CI](.github/workflows/ci.yml) checks guide-only pull requests with a pinned Panda release and skips the compiler build. Other pull requests get macOS development checks including formatting, Clippy, debug tests and companion contracts. Pushes to `main` use the [Linux dashboard checks](.github/workflows/progress.yml). Pure guide changes preserve the previous measured revision. Under **Actions → CI → Run workflow**, choose `macos` to repeat these checks, `macos-kit` for the full Mac suite or `windows-linux` for both other platforms. The `windows` and `linux` options run one platform each. Only `all` verifies the three kits together with the pinned website and editors.

The [performance and reliability guide](docs/compiler/performance.md) covers comparisons with Rust, Go and TypeScript, repeatable compiler mutations, random JSON and rollback cases, and large dependency graphs.

Run `python3 tools/check-release.py` after a release build. It builds applications with Rust, Cargo and C compilers excluded from the build PATH, compares two copies of the examples, checks the [0.4 upgrade](docs/language/core-scope.md#upgrade-fixture), removes library source before linking consumers and checks the output and failures of the three hosts. Pass `--reference /path/to/another/panda --json` for a separately built compiler and a digest report. The check uses Python 3.9 or newer and modifies only temporary copies.

After a release build, run `python3 tools/test-filesystems.py target/release/panda` or `python tools/test-filesystems.py target/release/panda.exe` on Windows. The script exercises the host filesystem. On macOS it also creates temporary case-sensitive APFS, HFS+, exFAT and FAT32 volumes. On Linux it uses a writable `/dev/shm` mount when available.

On each filesystem, separate CLI processes build three outputs and run `pkg lock` concurrently with missing, stale and current lockfiles. The [concurrency tests](src/project/install/timing.rs) switch directory links and replace files at controlled points during validation. Additional volumes run the shared Rust tests for names, paths, generation, interrupted copies and rollback. Cross-volume tests put the project and lockfile on one filesystem and the dependency and output on another, then reverse the roles. The script checks hard links, Unix sockets and executable mounts separately. Directory link tests also run on macOS exFAT and FAT32 volumes without hard links.

For a quick local check, choose a command for the code you touched. The console tests run Panda programs on the local native target, the embedded Wasm engine and Node.js. Cargo's quiet mode keeps failure details.

| Change | Focused check |
| --- | --- |
| Array and map operations | `cargo test --locked -q --test console -- array_sdk:: map_sdk:: collections_sdk::` |
| Copy-on-write and storage | `cargo test --locked -q --test storage` |
| JSON codecs | `cargo test --locked -q --test console --test text --test check -- json` |
| Editor and agent queries | `cargo test --locked -q --test projects -- editor:: queries:: schemas::` |

For a batch of changes, run the full local suites below. The full platform suites also check release builds, native filesystems, installation, upgrades and rollback.

```sh
node tools/run-wasm.mjs target/square.wasm
cargo test --locked
cargo test --locked --release
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
node tools/memory-workloads.mjs
```

The [example programs](examples/README.md) cover recursion, loops, transfers between local accounts and continued processing after overflow. See the [0.1 core](docs/compiler/wasm-mvp.md), [0.2 function contracts](docs/compiler/contracts.md), [0.3 ownership and native targets](docs/compiler/ownership.md) and [projects](docs/compiler/projects.md) for the exact language subset and acceptance cases.

The [Panda layout scanner](examples/README.md#10-layout-scanner) reads a source file and writes binary token positions under separate read and create grants. Its [conformance test](src/lexer/layout_tests.rs) compares those records with the Rust compiler.

## Design principles

**Maximize end-to-end development efficiency.** Panda aims to reduce the total effort of turning intent into software, from implementation and review through verification, deployment and maintenance. Correctness, safety and published guarantees must hold throughout.

1. **A small language with powerful composition.**
2. **Optimize for reasoning, not typing.**
3. **Explicit contracts, local inference.**
4. **Value semantics by default.**
5. **Make computation visible, and side effects explicit.**
6. **Every transformation must preserve meaning.**

The [language design](docs/language/core-scope.md#design-principles) describes how these six principles guide language rules, compiler checks and the standard library.

## Language and compiler guides

The [language design](docs/language/core-scope.md) separates accepted decisions from the [current compiler profile](docs/release-1.0.md). See the [design freeze](docs/freeze-1.0.md), [roadmap](docs/roadmap.md), [implementation brief](docs/implementation-1.0.md) and [self-hosting plan](docs/compiler/bootstrap.md). **Accepted** describes a language decision. **Draft** describes a candidate design. **Open** marks unresolved choices. Reference fragments may omit context or use future features.

- [Programs and standard library](docs/language/programs.md) · [Derived implementations](docs/language/derivation.md) · [Panda IR](docs/compiler/pil.md)
- [Panda style guide](docs/language/style.md) · [Language decisions and migration](docs/language/core-scope.md) · [Values, bindings and calls](docs/language/core.md) · [Control flow](docs/language/control-flow.md)
- [Basic types](docs/language/types.md) · [Numeric conversions](docs/language/numeric-conversions.md) · [Arithmetic](docs/language/arithmetic.md)
- [Type identity](docs/language/type-identity.md) · [Modules, names and visibility](docs/language/namespaces.md) · [Integer refinements](docs/language/refinements.md) · [Validation errors](docs/language/validation-errors.md)
- [Function contracts](docs/language/contracts.md) · [Effects](docs/language/effects.md) · [Recoverable errors](docs/language/errors.md) · [Memory and failure atomicity](docs/language/memory.md)
- [Interfaces and associated declarations](docs/language/interfaces.md) · [Module interfaces, FFI and execution contexts](docs/compiler/module-interfaces.md)
- [Wasm target](docs/compiler/wasm-mvp.md) · [Implemented contract checks](docs/compiler/contracts.md) · [Ownership and native builds](docs/compiler/ownership.md) · [Memory measurements](docs/compiler/memory-report.md)
- [CLI reference](docs/tooling/cli.md) · [Projects, imports and builds](docs/compiler/projects.md) · [Tooling and agent interface](docs/tooling/agent-interface.md) · [Test contracts, properties and documentation examples](docs/tooling/testing.md)
