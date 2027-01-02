# Panda command line

Use `panda help` to list commands or `panda <command> --help` for usage. See the [project guide](../compiler/projects.md) and the [agent interface](agent-interface.md) for examples and structured output.

## Commands

Each command has one responsibility. Options select a view, an output format or an execution constraint. Commands that need the same rule share its implementation.

| Group | Command | Responsibility |
| --- | --- | --- |
| Development | `init` | Initialize a package in a new or existing directory. |
| Development | `build` | Produce a build artifact for the selected target. |
| Development | `batch` | Run isolated input lines concurrently and return ordered output. |
| Development | `run` | Execute the program. |
| Development | `serve` | Run an HTTP service on an explicitly granted loopback address. |
| Quality | `fmt` | Apply canonical source layout. |
| Quality | `lint` | Check conventions, including canonical layout. |
| Quality | `check` | Check language rules and contracts. |
| Quality | `fix` | Apply proven-safe repairs for lint and compiler diagnostics. |
| Quality | `test` | Run tests and report results. Select a property seed or [replay one case](testing.md#counterexamples-and-replay). |
| Quality | `verify` | Run the locked project checks and tests together. |
| Quality | `verify-docs` | Run the official website and editor integration checks using this compiler. |
| Project | `pkg` | Manage dependencies, the lockfile, precompiled libraries and generated source. |
| Project | `doc` | Generate public API documentation for a package. |
| Analysis | `lsp` | Serve diagnostics and code navigation over standard input and output. |
| Analysis | `capabilities` | Query compiler limits and supported contracts without opening a project. |
| Analysis | `inspect` | Examine one symbol in a project. |
| Analysis | `diff` | Compare public contracts across two versions of a project. |
| Analysis | `review` | Verify both locked projects and replay the baseline tests on the current implementation. |

Help groups the top-level commands by task. Command-specific help lists the accepted inputs and options.

Single-file inputs to `check`, `lint`, `fmt`, `fix`, `build`, `batch`, `serve` and `run` require a portable ASCII filename and the exact lowercase extension `.panda` on both the supplied path and the resolved file. The supplied filename must match its directory entry exactly. A standalone source must resolve to a regular file. Read-only operations can follow a file link, while `fmt` and `fix` require the source itself to be a regular file. The complete source filename must fit in 255 bytes. This leaves 249 ASCII characters for the stem, which must also be a valid default artifact name on every target. For example, `ReadData.panda` passes filename validation but fails style lint, while `demo.panda.panda` fails validation for every command. Other extensions, including `.pd`, `.pnd` and `.PANDA`, produce an input error (`E0001`, exit 1) before execution or editing. Project directories have no extension requirement. Project discovery accepts `.panda` files under `src/`, rejects case variants of the extension and ignores unrelated extensions. Only `pkg generate` executes the standalone `generate.panda` in the package root.

The reserved project entries `Panda.toml`, `Panda.lock`, `src` and `target` require exact spelling on every filesystem. A package reserves the build tree both at its root and inside `src/`. A directory containing a standalone `.panda` file also reserves its build tree. Every named directory component is checked before traversal, including components before `..`. The same roles apply to single-file inputs, project and dependency paths, explicit outputs and nested initialization. An ordinary directory link may be traversed, but a link at a reserved directory is rejected. A file cannot occupy a reserved directory slot even before that directory exists.

### Native builds

`panda build` emits WebAssembly by default. Use `--target native` to compile for the current host. Panda emits [LLVM IR](../compiler/llvm.md) from verified PIL and links the application with precompiled SDK components using the [native driver for the host](installation.md#native-build-requirements). The macOS kit embeds LLVM and LLD and needs no external developer tools for native compilation. To inspect the IR without a host toolchain, supply `--target native --emit llvm-ir -o program.ll`. This form requires an explicit output path.

### Native optimization

`panda build --target native` uses `--optimize balanced` by default. The option accepts one of three lowercase names. It applies to single files, projects and GUI executables.

| Mode | Goal | LLVM function attributes |
| --- | --- | --- |
| `size` | Favor compact code | `minsize` and `optsize` |
| `balanced` | Balance code size and execution time | `optsize` |
| `speed` | Favor execution speed | No size preference |

The [native driver](../compiler/llvm.md#optimization) applies these preferences during code generation and selects the SDK objects for the mode. The program's checked arithmetic, error handling and host permissions stay the same in every mode.

Use separate outputs when comparing modes. The default output path is shared. File sizes and timings depend on the program, target and toolchain. A smaller code section can leave the executable size unchanged because of page alignment.

```sh
mkdir -p target
panda build examples/0.1/countdown.panda --target native --optimize size -o target/small
panda build examples/0.1/countdown.panda --target native -o target/balanced
panda build examples/0.1/countdown.panda --target native --optimize speed -o target/fast
```

WebAssembly builds and `--emit llvm-ir` skip native code generation. Supplying `--optimize` with either is a usage error (exit 2). The same applies to an unknown, missing or repeated mode.

### Native GUI applications

On macOS, `panda build examples/desktop/deepseek --target native --host gui --locked` produces a native executable with the [GUI driver](../../sdk/gui/README.md). This option requires a project with the checked window operations and the single effect `Native`. It rejects WebAssembly targets and standalone files. The [macOS packager](../../sdk/macos/README.md) adds bundle metadata, localized resources, a project icon and a local signature. A GUI build and an ordinary native build share the same default output path. Use `-o` to retain both executables.

### Output paths

`build` and `doc` apply the same [portable filename rules](../compiler/projects.md#package-and-application-names) to default and explicit destinations. The full output filename, including its extension, must fit in 255 UTF-8 bytes. `Panda.toml`, `Panda.lock`, `Panda.pandai`, `Panda.pandao` and all names ending in `.panda` are reserved, including `.panda` itself, case variants and canonical equivalents such as `Panda.locK`. Existing outputs must be regular files distinct from the inputs, including their hard links.

Every named directory component and existing filename must match its spelling on disk. For example, `doc -o TARGET/demo.wasm` fails when the directory is `target`. A sibling differing only in case or Unicode normalization blocks creation on every host. On macOS, HFS+, exFAT and MS-DOS volumes can return a decomposed spelling such as `e` followed by U+0301 for `é`. Panda accepts this spelling only when the supplied path resolves to the unique matching entry. Case changes and aliases such as `K` for `K` remain invalid. After changing an application name from `Demo` to `demo`, move the old `target/wasm/Demo.wasm` aside or select a different file with `-o`. An exact match permits replacement.

Builds, documentation, package changes, generated sources and source edits stage each file beside its destination. A project, its dependencies and its outputs may live on separate volumes. Panda checks the input revisions, destination spelling, file and directory identities, size, permissions, available timestamps and content digest. A different file with identical contents still counts as a replacement. On macOS and Linux, Panda keeps files open on FAT and exFAT while their revisions are needed to prevent immediate reuse of a file number.

Panda requests shared access to input directories and exclusive access to directories it changes. It takes one guard per resolved directory in path order, with exclusive access taking precedence. Once it has all the guards, it checks that each original path still identifies the guarded directory. The guards cover final validation, installation and rollback. Concurrent readers can share a current lockfile. A refresh excludes other cooperating builds from reading that lockfile until the refresh is final. Contention on one directory times out after two seconds.

Linux and macOS use directory locks where available. Windows processes sharing a temporary directory coordinate through temporary files keyed by volume and directory identity. Windows removes each marker created by Panda when the last handle closes. Revision checks still apply on filesystems without locking.

On Linux and macOS, Panda installs and removes files relative to open directory handles. On Windows it holds the resolved directory chain against renaming during each operation. Redirecting a directory link cannot redirect a pending replacement or its cleanup to the new target. Existing files are replaced by rename. New files use a no-replace move, a hard link or an exclusive copy. A reader can see partial data during a copy. A failed copy is removed only when the file still matches the identity and prefix written by Panda.

Before publishing a build or documentation, Panda rechecks the source snapshot. For projects this covers the package and module directories, manifests, source membership and contents, and precompiled dependency interfaces and objects. Unrelated files such as `src/notes.txt` do not invalidate a build. Standalone builds compile and recheck the same source revision. `doc --locked -o <file>` also requires the exact lockfile revision used to open the project. Without `--locked`, documentation does not require or refresh a lockfile.

Builds capture output and lockfile revisions before compilation. A compiler error leaves the lockfile untouched. Parallel builds can share a newly created build directory after validating its spelling and type. When a lockfile was missing or stale, a build can reuse another build's completed refresh in the same project directory if its spelling and contents match the plan exactly. A changed, initially current lockfile stops publication.

If publication fails, Panda attempts to undo its own writes in reverse order, including a lock refresh. It leaves a reused lockfile alone and removes only empty directories it created whose identities still match. External tools may change files independently, and readers may observe intermediate states of a multi-file edit.

Default destinations depend on the input and the target. For a package with application name `demo` and a separate file `demo.panda` in the same directory, the paths are distinct.

| Input | WebAssembly | Native |
| --- | --- | --- |
| Package | `target/wasm/demo.wasm` | `target/native/demo` |
| Standalone file | `target/standalone/wasm/demo.wasm` | `target/standalone/native/demo` |

Native filenames include the host executable suffix, such as `.exe` on Windows. The build root is beside the source file or under the package root. Panda checks existing ancestors and the build tree before creating missing directories for default paths. An explicit `-o` is relative to the working directory unless absolute. Its parent must already exist. Both forms require real directories at reserved build locations. A file, a symbolic link or a spelling variant cannot occupy one of those locations. Existing artifacts from older layouts are left in place.

## Initialization and packages

`panda init [directory] [--name <package>] [--lib]` uses the current directory when the path is omitted. It creates a missing directory and can adopt an existing directory. A nested project cannot occupy a parent package's `src`, `target`, `Panda.toml` or `Panda.lock` slot, including case variants and currently absent entries. It refuses to overwrite `Panda.toml` or `Panda.lock` and preserves existing sources and Git configuration. If `src/` already contains Panda modules, initialization skips sample code. Panda rechecks the project and source directories, reserved entries and original modules before writing. A conflicting change cancels initialization. Otherwise `--lib` selects a library template without an application entry. Both [templates](../compiler/projects.md#project-layout) include `src/math/square.panda` and `src/math/square_test.panda`.

`panda init DemoApp` writes [`package.name = "demo_app"` and `app.name = "DemoApp"`](../compiler/projects.md#package-and-application-names). Use the package name in imports and the application name for the default build output.

| Task | Command |
| --- | --- |
| Initialize a new or existing directory | `panda init demo` |
| Set the package name explicitly | `panda init 气象站 --name weather_station` |
| Add a local dependency | `panda pkg add numbers --path ../numbers` |
| Add a [bundled SDK package](../compiler/projects.md#bundled-sdk-packages) offline | `panda pkg add csv --sdk` |
| Pin a [Git dependency](../compiler/projects.md#pinned-git-dependencies) | `panda pkg add numbers --git ../numbers --rev <commit>` |
| Restore missing Git dependencies | `panda pkg fetch --locked` |
| Select a new Git commit | `panda pkg update numbers --rev <commit>` |
| Remove a dependency | `panda pkg remove numbers` |
| Refresh the lockfile | `panda pkg lock` |
| Generate an isolated C binding | `panda pkg bind meter.pandao -o meter` |
| Package a locked portable library | `panda pkg pack numbers -o numbers-bin` |
| [Export a complete source project](../compiler/projects.md#source-packages) | `panda pkg pack --source demo -o demo-source` |
| [Generate checked source](../compiler/module-interfaces.md#bounded-source-generation) | `panda pkg generate demo --input options.json --json` |

`--name` sets only the package name and accepts a portable ASCII `snake_case` identifier. It works in both new and existing directories, including with `--lib`. When the directory cannot supply a valid name, `panda init` exits with status 1 before creating a directory or writing any files. For example, `panda init 气象站` requests `--name`. Missing or repeated option values are usage errors (exit 2).

Scripts that require a fresh directory must check that precondition before using `init`. The `pkg` commands accept both source dependencies and [precompiled libraries](../compiler/module-interfaces.md#portable-libraries). Adding or removing a dependency updates the manifest and lock together. Refreshing the lock alone preserves the manifest.

## Checks and edits

The [verification specification](verification.md#command-responsibilities) defines rule ownership, [edit safety](verification.md#safe-edits) and [stage outcomes](verification.md#aggregate-verification). The formatter defines layout once. Lint compares against it without writing. Use `check` for language errors and `lint` for convention violations. If a language error [blocks semantic lint rules](verification.md#when-a-program-fails-to-check), lint reports the available naming and layout findings and exits with status 1. Only `fix` can apply a repair that changes code tokens.

`panda verify` runs `check`, `lint` and `test` against the same locked inputs. It never formats or repairs the project. Developers, agents and CI use the same command. Add `--host batch` or `--host serve` for [worker checks](verification.md#aggregate-verification) during `check`.

`panda verify-docs [<website>] [--sync]` is a maintainer command. Run it only with trusted website and tooling checkouts. It executes the website's `scripts/verify-docs.js` using Node.js and passes the path of this compiler through `PANDA`. The website defaults to the current directory. Its sibling `panda-lang-tooling` supplies the grammar and editor checks. Set `PANDA_TOOLING` to an absolute path for a different layout. Install the locked Node dependencies in both checkouts first. Verification fails on stale artifacts or failed examples. The explicit `--sync` option refreshes generated files. Expected outputs and translations require review.

### Checking a compiler change

Keep trusted checkouts of `panda-lang`, `panda-lang-tooling` and `panda-lang-website` together. With Node.js 24, npm, Python 3, Cargo and a C compiler, run these commands from the compiler repository.

```sh
(cd ../panda-lang-tooling && npm ci && npm run setup)
(cd ../panda-lang-website && npm ci)
python3 tools/check-docs.py
```

The script uses the [distribution builder](installation.md#build-paths) to compile this checkout in `target/docs-compiler/` with locked Rust dependencies. The regular `target/release/panda` stays untouched. It also checks the editor parser against this repository's examples, SDK and benchmarks. Use `--website` and `--tooling` to select other checkouts. A successful run records the three Git revisions, working tree flags, compiler binary digest and verification inputs in `target/docs-verification.json`. A dirty checkout must be reviewed before treating its Git revision as reproducible.

For an intentional language change, run `python3 tools/check-docs.py --sync`, review the reported differences, update affected examples, translations and syntax tests, and repeat the check without `--sync`. The public integration job reads the sibling repositories without a write token.

## Symbol and project analysis

`panda capabilities --find <short-name>` lists every matching built-in function or method without opening a project. It ignores ASCII case and keeps the `?` or `!` suffix. Use `panda capabilities <name>` for an exact catalog name or namespace. Both queries accept [`--json`](agent-interface.md#query-the-local-compiler).

`panda inspect <symbol>` shows the declaration and its contract. A view selects the question to answer about that symbol. The [query definitions](agent-interface.md#semantic-queries) specify reference kinds, symbol resolution and impact paths.

| Question | Command |
| --- | --- |
| Which modules provide a function named `join`? | `panda capabilities --find join` |
| Which receivers support `set!`? | `panda capabilities --find 'set!'` |
| Where is the symbol referenced? | `panda inspect transfer --refs` |
| Which sites call or construct it directly? | `panda inspect transfer --callers` |
| Which callers and declarations are affected transitively? | `panda inspect transfer --impact` |
| Which storage operations appear in its body? | `panda inspect transfer --memory` |
| Does the current project still pass the previous tests? | `panda review ../old --json` |
| Which public contracts changed? | `panda diff ../old` |
| Which public effect requirements changed? | `panda diff ../old --effects` |

Select at most one `inspect` view. The `inspect`, `diff` and `review` commands accept `--project <directory>` to select the current project.

`--callers` filters the reference set to direct calls and constructors. `--impact` follows references transitively. `inspect --memory` reports static storage operations. Use `run --profile memory` for measured execution data.

`panda review <baseline> [--project <directory>] [--protect <symbol>]... [--json]` requires both projects to be locked. It returns 0 only when verification and the [baseline review](agent-interface.md#baseline-review) pass. A failed check, missing evidence or a change requiring review returns 1.

`panda diff <baseline>` takes the baseline as its positional argument and compares public contracts by default. Checked comparisons include changes to refinement validators and their reachable helpers. `--effects` filters for changes in expanded effects, capability ceilings and host requirements. See [contract differences](agent-interface.md#contract-differences) for evidence and limits.

## Shared options

An option has the same meaning on every command that accepts it. Support depends on the operation.

An option that takes a value requires a nonempty argument that does not start with `-`. A missing value is a usage error (exit 2) and leaves files unchanged. For paths starting with a dash, use `panda build -o ./-demo.wasm` for an option value or `panda check -- -demo.panda` for a positional argument.

| Option | Meaning |
| --- | --- |
| `--json` | Return a [versioned JSON report](agent-interface.md#json-schemas). Preserve the operation and its success criteria. |
| `--dry-run` | Preview the edits that `fmt` or `fix` would apply without writing. |
| `--locked` | Require an exact lockfile and leave it unchanged. |
| `--target` | Select the compilation target. |
| `--optimize <mode>` | Choose `size`, `balanced` (default) or `speed` for a [native executable](#native-optimization). |
| `--profile` | Collect runtime measurements. |
| `--host <name>` | Check a locked project for `batch` or `serve` with `verify`. |
| `--workers <count>` | Use 1 to 32 [isolated workers](../language/concurrency.md) with `batch` or `serve`. |
| `--listen <address>` | Authorize `serve` to listen on one loopback IP and port. |
| `--max-requests <count>` | Stop accepting connections after a positive number of requests and join the workers. |
| `--allow-read <path>` | Grant one exact file spelling for `run`. Repeat for distinct paths. |
| `--allow-create <path>` | Grant creation of a new file at one exact spelling for `run`. Existing files are protected. |
| `--allow-env <name>` | Grant access to one environment variable. |
| `--allow-list <path>` | Grant one directory listing. |
| `--allow-clock` | Grant wall-clock reading. |
| `--allow-http <url>` | Grant GET for one exact [HTTP or HTTPS URL](../language/programs.md#host-backed-standard-modules). |
| `--allow-native <adapter>` | Grant a [C value adapter](../compiler/foreign-bindings.md) by exact executable path. |
| `--mock-network <response>` | Supply a local response for `run` without opening a connection. |
| `-o` | Select an output path. |
| `--help` | Show usage for the selected command. |
