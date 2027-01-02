# Panda projects

A project contains one package. Its manifest, `Panda.toml`, identifies the package and its direct dependencies. Each directory under `src/` is a module. Its direct `.panda` files share declarations. The root module is `src/` itself. The [report application](../../examples/0.4/report/src/main.panda) uses the [calibration library](../../examples/0.4/calibration/src/sensor/sensor.panda) to demonstrate a recoverable failure across a package boundary.

See the [supported profile](../release-1.0.md) for the target matrix and compatibility policy. See the [CLI reference](../tooling/cli.md) for the complete command set. See [directory modules](../language/namespaces.md#packages-and-modules) and the [migration table](../language/core-scope.md#migration-from-04) when upgrading a package.

A [precompiled dependency](module-interfaces.md#portable-libraries) supplies a generated `Panda.pandai` and `Panda.pandao` in its own directory. Use the same dependency key, path syntax, version constraint and import as for source. The lock covers both artifacts. Run `panda pkg generate --input options.json` for [bounded generation](module-interfaces.md#bounded-source-generation) if a project supplies a generator. It runs only on an explicit request.

## File extensions

| File | Role |
| --- | --- |
| `main.panda`, `generate.panda`, `src/generated.panda` | Panda source, including generators and their output |
| `Panda.pandai` | Public interface of a precompiled library or a foreign binding |
| `Panda.pandao` | Portable library object or a [foreign binding plan](foreign-bindings.md) |

When migrating an existing project, rename `.pnd` sources to `.panda`, `.pndi` interfaces to `.pandai` and `.pndo` objects and binding plans to `.pandao`. Update file paths in scripts, editor settings and Git attributes. Imports still use module names. Project discovery skips old source extensions, so rename all files in each dependency before running `panda verify`.

## Start a project

Run these commands in a directory that has no `demo` child. The [quick start](../../README.md#quick-start) puts the compiler on PATH.

```sh
panda init demo
cd demo
panda verify
panda build --locked
panda run --locked
panda doc -o API.md
```

The new program prints `144`. Its two tests check a successful square and a recovered overflow. The build writes `target/wasm/demo.wasm`. Use `panda build --target native --locked` for a host executable, or `-o` for a different destination. See the [host requirements](ownership.md#host-differences). Run trusted code only. Neither host imposes a time limit on user programs.

`panda init demo --lib` creates the same package without `src/main.panda`. Both templates include a lockfile, Git ignore rules for the package's `/target/` and nested `**/target/standalone/` outputs and Git attributes for LF source and lockfile checkouts.

[`panda verify`](../tooling/verification.md#aggregate-verification) checks the locked program, lints root sources and runs root tests without updating the lockfile.

### Package and application names

`panda init DemoApp` keeps the directory name and writes this `Panda.toml`.

```toml
[package]
name = "demo_app"
version = "0.1.0"

[app]
name = "DemoApp"

[dependencies]
```

- `package.name` identifies a package in imports, dependencies, qualified symbols and `Panda.lock`. Package and dependency names use portable ASCII identifiers. `init` requires the [standard snake_case spelling](../language/style.md#naming-conventions).
  - `panda init` treats each grapheme containing a Unicode variation selector as a separator. Runs of separators between words become one underscore. For example, `Fooℹ️Bar` yields `foo_bar`, and both `My❤️App` and `my-app` yield `my_app`.
  - Before splitting words, `init` removes other Unicode default-ignorable characters (`Default_Ignorable_Code_Point`) from the generated package name. For example, inserting a zero-width joiner (U+200D) between `Foo` and `Bar` still yields `foo_bar`. Keycap emoji are separators with or without a variation selector. If non-ASCII letters or combining marks remain, supply `--name`. This includes combining marks on separators such as an underscore or a hyphen. The application name retains the original directory spelling.
  - An uppercase letter starts a word after a lowercase letter or a number, or when followed by a lowercase letter. For example, `HTTPClient` becomes `http_client`, `HTTP2Server` becomes `http2_server` and `v2API` becomes `v2_api`. A lowercase letter after a digit stays in the same word, as in `UTF8parser` → `utf8parser`.
- `app.name` selects the default artifact name. The example builds `target/wasm/DemoApp.wasm` or a native `target/native/DemoApp` with the platform executable suffix. It may contain Unicode and interior spaces or periods. It must be a portable filename of at most 250 UTF-8 bytes, leaving room for `.wasm`. It cannot end in `.panda` or equal `Panda.toml`, `Panda.lock`, `Panda.pandai` or `Panda.pandao`, including case and canonical aliases.
- `--lib` omits `[app]`, as does adopting sources without a `main.panda`. Builds fall back to `package.name` when `[app]` is absent. An explicit `-o` takes precedence.

Portable filenames are limited to 255 UTF-8 bytes and must contain at least one visible, non-whitespace character. They exclude Unicode bidirectional controls, other control characters, the characters `< > : " / \ | ? *`, trailing spaces or periods and Windows device names, including before an extension. Examples include `CON`, `NUL.txt`, `COM1` and `LPT²`. Panda applies these rules on every host to package names, module names, source filenames, application names, output filenames and directory names stored in dependency paths. Working directories and transient CLI paths can use host-specific directory names.

Portable names exclude Unicode characters with a canonical decomposition into a single different code point. For example, use `·` (U+00B7) in place of `·` (U+0387) and `K` in place of `K`. Both `é` and `e` followed by U+0301 are valid. This restriction is specific to filenames and leaves [program identifiers](../language/style.md#naming-conventions) unchanged.

Each named component must match the spelling on disk. Panda compares siblings using Unicode NFC and case folding to detect conflicting names before opening or creating an entry. Manifest names are stored as supplied. On macOS volumes that [decompose filenames](../tooling/cli.md#output-paths), the system's decomposed spelling can identify the original name. For example, `panda init Café --name cafe` stores `app.name = "Café"` whether the directory is new or already exists. The 250-byte limit applies to that spelling. When `init` uses `.`, `..` or a directory link on a decomposing volume, it uses the physical directory name in NFC if that spelling decomposes back to the same entry.

Within a package, spell `Panda.toml`, `Panda.lock`, `src` and `target` exactly. The manifest and lockfile must be regular files. The source and build directories must be real directories when present. Project loading and initialization check the existing `target/` and `src/target/` trees, including `wasm/`, `native/` and both targets under `standalone/`. Missing build directories are valid. Directory links and Windows junctions cannot occupy these slots. A reserved directory cannot contain its own `Panda.toml`, including when the inner package predates the outer one. Initialization, project loading and dependency resolution check the physical package root even when reached through `.`, `..`, a symlink or a Windows junction. Nested projects cannot occupy a source file slot such as `src/child.panda`, even with a different extension case. Case variants and canonically equivalent aliases such as `Panda.locK` are reserved, even on a case-sensitive volume.

`panda init 气象站 --name weather_station` creates the directory `气象站/` with `package.name = "weather_station"` and `app.name = "气象站"`. Its default WebAssembly artifact is `气象站/target/wasm/气象站.wasm`. The command `panda init 气象站` alone exits with code 1 and leaves the filesystem untouched. Package name inference never translates or transliterates words.

Changing `app.name` leaves imports, public contracts and the lockfile unchanged. Moving the project directory preserves both manifest names.

### Initialize an existing directory

Run `panda init` in the project root or pass a directory with `panda init demo`. The package name comes from `--name` when supplied and otherwise from the directory. An existing `Panda.toml` or `Panda.lock` stops initialization. Existing Git configuration files are left intact.

A case variant of `.panda` in `src/` is an input error during discovery and initialization. For example, `MAIN.PANDA` would conflict with `main.panda` on a case-insensitive filesystem. Other extensions, including `.pd` and `.pnd`, are ignored. Discovery skips `._` metadata files with an AppleDouble v2 header and valid entry bounds. A plain source named `._main.panda` still fails name validation.

If `src/` has no Panda modules, `init` creates the application template. Use `panda init --lib` for the library template. When `src/` already contains `.panda` files, both forms keep those modules and skip all sample code. Files outside `src/` stay in place. Run `panda check --locked` for language errors and `panda lint` for [layout, naming, unused imports and unnecessary capabilities](../tooling/agent-interface.md#lint-errors).

### Project layout

| Path | Purpose |
| --- | --- |
| `Panda.toml` | Package name, version and direct dependencies |
| `Panda.lock` | Exact versions, dependency edges and content hashes |
| `src/main.panda` | Application entry and declarations |
| `src/math/square.panda` | Public `square` function |
| `src/math/square_test.panda` | Private `test_square` and `test_overflow` functions |
| `target/wasm/`, `target/native/` | Package build outputs |
| `target/standalone/` | Single-file outputs grouped by target |

With no input path the compiler uses `Panda.toml` in the current directory. Pass a project directory to operate elsewhere. Passing a source file to `check`, `lint`, `run` or `build` selects the [single-file language](wasm-mvp.md) with its [0.2](contracts.md) and [0.3](ownership.md) extensions. It does not load surrounding project modules.

## Imports and visibility

The generated `src/main.panda` imports a public function from a child module.

```panda
use math.square

fn main()
  uses Console

  match square(12)
    Ok(value) -> do print(value)
    Err(_) -> do print(-1)
```

An import applies to one file. Use `use math.square` for an individual name or `use math` for qualified access such as `math.square(12)`. Modules can nest, as in `use tools.stats.average`. Prefix a dependency with its package name. A direct dependency's root can export `use bank.open`. A group brings each listed name into scope.

```panda
use calibration.sensor
  calibrate
  ReadingError
```

Moving a declaration between sibling files preserves its identity. Moving it to a subdirectory changes the module and its access boundary. The compiler rejects competing declarations and ambiguous imports before selecting calls.

- Package names and module directory names use 1 to 250 ASCII characters. Source file stems use 1 to 249 ASCII characters, leaving six bytes for `.panda`. Start with a letter or underscore and continue with letters, digits or underscores. A single `_` and device names are reserved. Sibling directories and sibling source files must have distinct names under ASCII case folding. The compiler accepts up to 64 nested module directories. The `target/` build directory and `.panda-stage-` staging directories are reserved. The final symbol in an import may use Unicode, as in `use sensors.temperature.读数`.
- A module has one namespace for its types, free functions, effect aliases and imports. Declarations are module-private by default. `pkg` extends access to the package. `pub` extends it to consumers. Private names can repeat in different modules.
- Importing a record makes the type available. Its constructor, fields and methods have independent access checks. A field and every parent in a write path require `mut`. Importing an enum makes its variants available to expressions and patterns. Conflicting local names or variant names are errors. Type identity includes the package and module, even when field layouts match.
- An `extend` block must belong to the module that defines its type. An `extend type` block defines methods such as `Account.open(owner: "Ada")` with no receiver value. Mark each exported method `pub fn` inside the block. The receiver type selects the method. The compiler rejects calls to private methods from other modules.
- Public parameter, result, failure and field types must be public. The compiler checks the members of [expanded contract groups](../language/contracts.md#aliases) at the exported visibility. A private group can name public members within its own module. Only declared direct dependencies are importable. There are no implicit re-exports.
- Only a direct `.panda` file in the root package's `src/` can supply [the executable entry](first-programs.md). A library may omit `main`. Imports, checks, documentation and tests never start the application.

## Data construction

A record's constructor is module-private by default. A `pkg init` or `pub init` marker before its fields expands construction access. Required fields must be accessible at this boundary. Callers cannot supply hidden fields, even when the values would equal their defaults. The [bank library](../../examples/0.6/bank/src/accounts/account.panda) keeps construction private and exports a type method.

Write explicit field labels in declaration order. Fields with constant defaults can be skipped. The compiler checks defaults even on unused types. Defaults can reference constants and use checked constant arithmetic. They cannot read sibling fields or invoke functions. See [fields and construction](../language/namespaces.md#construction).

## Local dependencies

The [report manifest](../../examples/0.4/report/Panda.toml) declares one dependency.

```toml
[package]
name = "report"
version = "0.1.0"

[dependencies]
calibration = { path = "../calibration", version = "^0.1" }
```

A package declares an exact semantic version. A dependency declares a relative directory and a SemVer requirement. For example, `^0.1` accepts stable versions from `0.1.0` up to but excluding `0.2.0`. `=0.1.0` requires that version. Prerelease versions require an explicit matching prerelease comparator.

The resolver checks the package found at the path against every incoming requirement. A single canonical directory can satisfy multiple edges. Two directories claiming the same package name, name mismatches, dependency cycles and chains deeper than 64 packages are rejected. Unknown manifest keys, linked source directories and symlinked input files are rejected. Resolution reads local files only. The CLI has no public registry, installation hooks or publishing command.

Run the following in a fresh directory to manage a local package.

```sh
panda init app
panda init numbers --lib
cd app
panda pkg add numbers --path ../numbers --version '^0.1'
panda check --locked
panda pkg remove numbers
panda check --locked
```

`pkg add` defaults to the requirement `*`. With `--path`, the dependency must already exist. Use relative paths with `/` separators in manifests. Colons and backslashes are invalid. On Windows, `pkg add` converts native separators to `/`. Spell each directory component exactly as stored on disk, including Unicode spelling and case. For example, use `../Sensors` for a directory called `Sensors`, even if the package name is `sensors`. Each directory component stored in a manifest must be a portable filename of at most 255 UTF-8 bytes, except for `.` and `..`. For example, `../温度计` is valid and `../aux` is invalid. Validation covers each component even when a later `..` steps back out of that directory. Remove any imports that referred to a removed package before checking the source again.

`pkg add` and `pkg remove` validate the proposed graph and the original revisions of both `Panda.toml` and `Panda.lock` before updating either project file. If the proposed lock already matches, Panda leaves it in place and checks it again before accepting the manifest. A conflicting edit stops the operation and triggers [rollback of any writes already made](../tooling/cli.md#output-paths). Both commands preserve unrelated manifest comments.

## Bundled SDK packages

Run `panda pkg add csv --sdk` in the project root, then add `use csv` to your source. The compiler bundles [base64](../../sdk/base64/README.md), [csv](../../sdk/csv/README.md), [hex](../../sdk/hex/README.md) and [url](../../sdk/url/README.md). Installation works offline. An optional `--version '^0.1'` checks the bundled version.

Panda copies the package source, manifest, lock, license and line-ending rules into `vendor/csv`. The project records a regular `path = "vendor/csv"` dependency. Commit this directory with `Panda.toml` and `Panda.lock`. Updating the compiler leaves these files unchanged.

`panda pkg remove csv` leaves the directory in place. Adding it again with `--sdk` reuses an exact copy. For a modified copy, use `panda pkg add csv --path vendor/csv` to keep the edits, or move it aside before installing the bundled package.

Use `panda doc vendor/csv --locked` to read the installed public API and examples. To move an application and its bundled sources together, use `panda pkg pack --source -o ../app-source`. The [compiled library format](module-interfaces.md#portable-libraries) supports a subset of source types. In particular, a byte codec with a public `View[Byte]` parameter needs source distribution.

## Pinned Git dependencies

A Git dependency specifies `git`, `rev` and `version`. The repository is an HTTPS URL without credentials, query or fragment, or a trusted repository directory relative to the declaring manifest. Use a full lowercase 40- or 64-digit commit ID. The version requirement independently checks the selected package. Branches, tags, abbreviated IDs and implicit upgrades are unavailable.

From the parent of the preceding `app` and `numbers` directories, after committing `numbers` to its own Git repository, run the following commands.

```sh
cd app
panda pkg add numbers --git ../numbers --rev "$(git -C ../numbers rev-parse HEAD)" --version '^0.1'
panda verify
panda pkg fetch --locked
panda pkg pack --source -o ../snapshot
panda verify ../snapshot
```

`panda pkg update numbers --rev <commit>` changes one pin and preserves the repository and version requirement. Adding or updating a pin verifies the candidate before publishing the manifest and lock together. Removing a dependency leaves cached files in place. A failed operation can leave a previously verified snapshot in the cache.

- Acquisition requires Git with support for the repository's object format. It runs only for `pkg add --git`, `pkg update` and `pkg fetch`. These commands read committed objects in a temporary bare repository with no checkout, submodule recursion, redirect following or interactive credential prompt. Use a trusted local clone for private repositories.
- `pkg fetch` acquires missing pins in the named manifest and resolves the graph. Use `--locked` in CI to require matching repository, commit, content and lockfile. For a local path dependency with its own Git pins, run `pkg fetch` in that project first. Checking, editing, verifying and building operate offline, including when the cache is absent.
- Each Git repository supplies a source package at its root. Its dependencies must use paths contained in the same commit. A [source export](#source-packages) supports multi-package libraries. Git sources cannot lead to another fetch. Linked sources, submodules in `src/`, escaping paths and mixed source and precompiled packages are rejected. The tree listing is limited to 16 MiB. Selected inputs have a combined limit of 4096 files and 32 MiB of UTF-8. The Git transfer itself can be larger.
- Snapshots under `vendor/panda-<digest>/` contain only selected compilation inputs, a receipt and line-ending rules. A changed snapshot fails resolution. Move that directory aside before restoring it with `panda pkg fetch --locked`. Retaining the snapshot permits offline builds with no Git installation.
- Each pinned package's `[package.source]` in `Panda.lock` records `git`, `rev` and `tree_sha256`. The tree digest covers the repository string, commit ID and the sorted slash-separated relative names and binary SHA-256 digests of all resolved package inputs in that checkout. Strings use 64-bit big-endian byte lengths. Review and protect the lockfile. These checks establish consistency with the pin and lock, without authenticating the author.

## Source packages

`panda pkg pack --source demo -o demo-source` checks the locked library or application and creates a relocatable project. Run `panda verify demo-source` or `panda build demo-source --locked` from the parent. A consumer can add the exported library with `panda pkg add numbers --path ../numbers-source`. The output directory must be new, outside `src/`, with an existing parent.

The root includes `Panda.toml`, `Panda.lock`, `.gitattributes` and the resolved `src/` files. Each direct or transitive dependency appears once under `deps/<package>`. The manifests use relative paths inside the export. Git pins become local packages with a fresh offline lock that omits repository locations. A source dependency includes all checked modules and tests, including generated `.panda` files. A [precompiled package](module-interfaces.md#portable-libraries) retains its verified `Panda.pandai` and `Panda.pandao` pair. The project can be rebuilt offline after the originals are removed.

The export contains compilation inputs. It omits repository history, manifest comments, build products, generator inputs outside `src/`, runtime data and unrelated files. Check the source for private information and include applicable license notices before redistribution. A program that needs host permissions, system libraries or an external adapter still needs them at run time.

Panda validates the complete package in a staging directory before moving it to its new name. On Linux and macOS filesystems without exclusive rename, Panda reserves the name by creating an empty directory, rechecks both directory identities and moves the complete tree into place. A reader may briefly see the empty reservation. On FAT and exFAT, a structurally valid AppleDouble file accompanying an expected entry counts as filesystem metadata.

## Reproducible builds

Keep `Panda.lock` under version control with `Panda.toml`. Format 1 records the root, exact package versions and direct requirements in sorted order. Each dependency has a SHA-256 digest over all source files sorted by relative path components. Each file contributes a dotted ASCII key of its directories and file stem (for example `math.square` for `src/math/square.panda`), followed by its exact UTF-8 source text. Each field is preceded by its byte length as a big-endian unsigned 64-bit integer. The root package's own source files remain editable without relocking.

The lock excludes machine paths and timestamps. Moving a package without changing its identity, dependency graph or source bytes preserves the resolution. A change to dependency source bytes, including a line ending, changes the digest. The lock checks consistency with the selected local inputs. It does not authenticate a package author.

| Command | Lock behavior |
| --- | --- |
| `init`, `pkg lock`, `pkg add`, `pkg update`, `pkg remove`, `pkg fetch` | Write the resolved graph |
| `pkg fetch --locked`, `pkg pack`, `pkg pack --source` | Require an exact lock and leave it unchanged |
| `build`, `run`, `test` | Refresh a missing or outdated lock by default |
| `check`, `lint`, `doc`, semantic queries and contract diffs | Read current sources without modifying the lock |
| `--locked` with either of the two preceding groups | Require an exact lock. For a diff, check both roots. |
| `verify` | Require an exact lock and leave it unchanged |
| `fmt` and `fix` | Operate on root sources and leave the lock unchanged |

A lock refresh cannot replace a hard link to any resolved input, including dependency manifests, source files, compiled interfaces and objects. This rule also applies to dependency edits and automatic refreshes by `build`, `run` and `test`.

`build` stages the artifact before refreshing the lock. If publication fails, the [output installation rules](../tooling/cli.md#output-paths) cover rollback of the lockfile. Use `panda pkg lock` to regenerate the lock explicitly. Review the changes before committing. With the same compiler and inputs, a normal Wasm build produces identical bytes across directories. Native binary bytes can depend on the host, the embedded SDK and the LLVM toolchain. Failed compilation leaves an existing build artifact intact.

## Tests and documentation

Both templates keep [test files](../tooling/testing.md#test-files-and-discovery) beside the implementation. The two files in `src/math/` share a module, so the tests call `square` directly.

`panda test` checks the program and discovers root-package free functions whose names start with `test_`. A fixed test takes no parameters. A [property](../tooling/testing.md#counterexamples-and-replay) takes immutable `Bool` or `Int` arguments. Both return `Unit` and declare no effects or escaping failures. Handle recoverable failures with `match`. Legacy `-> Bool` entries fail discovery with `E1001`. The test runner never invokes an application entry or a dependency's tests. Run `panda test` separately on each dependency to exercise its suite.

Each case runs in a fresh Wasm instance with a budget of 20 million Wasmi fuel units. Test exports and the `panda.test.assert` host function are local to that runner. An assertion may run in a private helper. A production call graph reaching an assertion fails compilation with `E0206`. A case passes only after executing at least one assertion and returning normally.

`panda test --json` includes the test name, kind, declaration location, status, case count, assertion count and pass flag. Failures produce exit status 1. The [test entry contract](../tooling/testing.md#test-entry-contract) describes the distinct outcomes. Compile errors use the [diagnostic envelope](../tooling/agent-interface.md).

`panda test` and `panda verify` also check and run [executable examples](../tooling/testing.md#executable-examples) from public `##` comments.

`panda doc` prints Markdown for public declarations in the root package. `--json` emits the same contracts with source locations. `-o` writes a file. Documentation requires a successful check. It includes expanded effect sets, typed parameters, receiver access, result types and recoverable failures.

Contiguous `##` lines immediately before a declaration at the same indentation supply its `documentation`. An empty `##` separates paragraphs. A blank line or an ordinary `#` comment breaks the attachment. Public field and variant descriptions appear under `memberDocumentation`. The same source supplies `inspect` and `doc`. Only `inspect` includes nonpublic members. Documentation changes alone do not alter `diff` contracts. See the [account API](../../examples/0.6/bank/src/accounts/account.panda).

## Acceptance

The [path tests](../../tests/projects/paths.rs) check directory spelling, portable dependency names and output protection across command and target combinations. The [publication tests](../../tests/projects/publication.rs) cover input changes during generation, parallel lock refreshes and recovery after a failed build. The [project tests](../../tests/projects.rs) compare clean builds and check dependency conflicts, visibility, diagnostics, formatter stability and edit safety. [Query tests](../../tests/projects/queries.rs) check the impact of changes to functions, methods and effect aliases. [Cross-package tests](../../tests/projects/workspace.rs) relocate the report application, compare its Wasm on two hosts with its native output and check rollback. [Source mutation tests](../../src/project/tests.rs) exercise source mapping, partial queries and formatting without executing mutated programs.

Run `cargo test --locked --test projects` from the compiler repository. See the [agent interface](../tooling/agent-interface.md) for semantic queries, review boundaries, storage profiles and examples.
