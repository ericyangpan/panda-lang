# Panda command line

Use `panda help` to list commands or `panda <command> --help` for usage. See the [project guide](../compiler/projects.md) and the [agent interface](agent-interface.md) for examples and structured output.

## Commands

Each command has one responsibility. Options select a view, an output format or an execution constraint. Commands that need the same rule share its implementation.

| Group | Command | Responsibility |
| --- | --- | --- |
| Development | `init` | Initialize a package in a new or existing directory. |
| Development | `build` | Produce a build artifact for the selected target. |
| Development | `run` | Execute the program. |
| Quality | `fmt` | Apply canonical source layout. |
| Quality | `lint` | Check conventions, including canonical layout. |
| Quality | `check` | Check language rules and contracts. |
| Quality | `fix` | Apply proven-safe repairs for lint and compiler diagnostics. |
| Quality | `test` | Run tests and report results. Select a property seed or [replay one case](testing.md#counterexamples-and-replay). |
| Quality | `verify` | Run the locked project checks and tests together. |
| Project | `pkg` | Manage dependencies, the lockfile, precompiled libraries and generated source. |
| Project | `doc` | Generate public API documentation for a package. |
| Analysis | `inspect` | Examine one symbol in a project. |
| Analysis | `diff` | Compare public contracts across two versions of a project. |

The 13 commands above form the top-level command set. Help groups them by task. Command-specific help lists the accepted inputs and options.

Single-file inputs to `check`, `lint`, `fmt`, `fix`, `build` and `run` require a portable ASCII filename and the exact lowercase extension `.pnd` on both the supplied path and the resolved file. The supplied filename must match its directory entry exactly. A standalone source must resolve to a regular file. Read-only operations can follow a file link, while `fmt` and `fix` require the source itself to be a regular file. Stems must fit in 250 bytes and be valid default artifact names on every target. For example, `ReadData.pnd` passes filename validation but fails style lint, while `demo.pnd.pnd` fails validation for every command. Other extensions, including `.pd`, `.panda` and `.PND`, produce an input error (`E0001`, exit 1) before execution or editing. Project directories have no extension requirement. Project discovery accepts `.pnd` files under `src/`, rejects case variants of the extension and ignores unrelated extensions. Only `pkg generate` executes the standalone `generate.pnd` in the package root.

The reserved project entries `Panda.toml`, `Panda.lock`, `src` and `target` require exact spelling on every filesystem. A package reserves the build tree both at its root and inside `src/`. A directory containing a standalone `.pnd` file also reserves its build tree. Every named directory component is checked before traversal, including components before `..`. The same roles apply to single-file inputs, project and dependency paths, explicit outputs and nested initialization. An ordinary directory link may be traversed, but a link at a reserved directory is rejected. A file cannot occupy a reserved directory slot even before that directory exists.

### Output paths

`build` and `doc` apply the same [portable filename rules](../compiler/projects.md#package-and-application-names) to default and explicit destinations. The full output filename, including its extension, must fit in 255 UTF-8 bytes. `Panda.toml`, `Panda.lock` and all names ending in `.pnd` are reserved, including `.pnd` itself, case variants and canonical equivalents such as `Panda.locK`. Existing outputs must be regular files distinct from the inputs, including their hard links.

Every named directory component and existing filename must match its spelling on disk. For example, `doc -o TARGET/demo.wasm` fails when the directory is `target`. A sibling differing only in case or Unicode normalization blocks creation on every host. On macOS, HFS+, exFAT and MS-DOS volumes can return a decomposed spelling such as `e` followed by U+0301 for `é`. Panda accepts this spelling only when the supplied path resolves to the unique matching entry. Case changes and aliases such as `K` for `K` remain invalid. After changing an application name from `Demo` to `demo`, move the old `target/wasm/Demo.wasm` aside or select a different file with `-o`. An exact match permits replacement.

Panda stages output beside the destination. Before replacement it rechecks the directory and file identities, length, permissions, available modification time and content digest. A detected change cancels replacement. Generated outputs and project edits use the same installation rules.

Where the host supports it, Panda coordinates writers with a short-lived handle on the destination directory. Panda checks the destination spelling and file revision under the same guard used for installation. Compilation and staging can proceed in parallel. A busy directory causes an error after two seconds of contention. No persistent coordination file is created. On filesystems without directory locking, Panda still checks the file revision. Other tools can modify files independently, and a multi-file edit is not atomic.

New files use a no-replace move or a hard link when supported. On filesystems such as exFAT, Panda can instead create the file exclusively and copy the staged data. Readers can see a partial file during that copy. After a failed copy, Panda attempts to remove the partial file only if its identity and contents still match the bytes written by this invocation. Existing files are replaced by rename after validation.

Before publishing a build or a documentation file, Panda rechecks the inputs. For a project this includes the project directory, manifests and set of source files across the resolved graph. Replacing a source with a different file containing the same text also invalidates the result. Unrelated files such as `src/notes.txt` do not invalidate a build. Standalone builds compile the text read for the source snapshot and check that same revision before installation. `doc --locked -o <file>` also requires the exact lockfile revision used to open the project. Without `--locked`, documentation does not require or refresh a lockfile.

Builds capture the output and lockfile revisions before compilation. A compiler error leaves the lockfile untouched. A package build rechecks both the resolved inputs and the lockfile before installing the artifact. Where directory coordination is available, Panda acquires the project and output directories in path order and holds them through publication or rollback. Readers can share a current lockfile. A refresh excludes other Panda builds from reading that lockfile until the refresh is final.

Replacing an output or a current lockfile stops publication, even if the new file has identical bytes. Parallel builds can share a newly created build directory after its spelling and type have been checked. When a lockfile was missing or stale, they can reuse a refresh in the same project directory if its spelling and contents match the planned lockfile exactly.

If installing the artifact fails after a lock refresh, Panda attempts to restore the previous lock or remove a newly created one. It leaves a reused lockfile alone. Failure cleanup only removes empty directories created by this invocation whose identities still match.

Default destinations depend on the input and the target. For a package with application name `demo` and a separate file `demo.pnd` in the same directory, the paths are distinct.

| Input | WebAssembly | Native |
| --- | --- | --- |
| Package | `target/wasm/demo.wasm` | `target/native/demo` |
| Standalone file | `target/standalone/wasm/demo.wasm` | `target/standalone/native/demo` |

Native filenames include the host executable suffix, such as `.exe` on Windows. The build root is beside the source file or under the package root. Panda checks existing ancestors and the build tree before creating missing directories for default paths. An explicit `-o` is relative to the working directory unless absolute. Its parent must already exist. Both forms require real directories at reserved build locations. A file, a symbolic link or a spelling variant cannot occupy one of those locations. Existing artifacts from older layouts are left in place.

## Initialization and packages

`panda init [directory] [--name <package>] [--lib]` uses the current directory when the path is omitted. It creates a missing directory and can adopt an existing directory. A nested project cannot occupy a parent package's `src`, `target`, `Panda.toml` or `Panda.lock` slot, including case variants and currently absent entries. It refuses to overwrite `Panda.toml` or `Panda.lock` and preserves existing sources and Git configuration. If `src/` already contains Panda modules, initialization skips sample code. Panda rechecks the project and source directories, reserved entries and original modules before writing. A conflicting change cancels initialization. Otherwise `--lib` selects a library template without an application entry.

`panda init DemoApp` writes [`package.name = "demo_app"` and `app.name = "DemoApp"`](../compiler/projects.md#package-and-application-names). Use the package name in imports and the application name for the default build output.

| Task | Command |
| --- | --- |
| Initialize a new or existing directory | `panda init demo` |
| Set the package name explicitly | `panda init 气象站 --name weather_station` |
| Add a local dependency | `panda pkg add numbers --path ../numbers` |
| Remove a dependency | `panda pkg remove numbers` |
| Refresh the lockfile | `panda pkg lock` |
| Package a locked portable library | `panda pkg pack numbers -o numbers-bin` |
| [Generate checked source](../compiler/module-interfaces.md#bounded-source-generation) | `panda pkg generate demo --input options.json --json` |

`--name` sets only the package name and accepts a portable ASCII `snake_case` identifier. It works in both new and existing directories, including with `--lib`. When the directory cannot supply a valid name, `panda init` exits with status 1 before creating a directory or writing any files. For example, `panda init 气象站` requests `--name`. Missing or repeated option values are usage errors (exit 2).

Scripts that require a fresh directory must check that precondition before using `init`. The `pkg` commands accept both source dependencies and [precompiled libraries](../compiler/module-interfaces.md#portable-libraries). Adding or removing a dependency updates the manifest and lock together. Refreshing the lock alone preserves the manifest.

## Checks and edits

The [verification specification](verification.md#command-responsibilities) defines rule ownership, [edit safety](verification.md#safe-edits) and [stage outcomes](verification.md#aggregate-verification). The formatter defines layout once. Lint compares against it without writing. Use `check` for language errors and `lint` for convention violations. If a language error [blocks semantic lint rules](verification.md#when-a-program-fails-to-check), lint reports the available naming and layout findings and exits with status 1. Only `fix` can apply a repair that changes code tokens.

`panda verify` runs `check`, `lint` and `test` against the same locked inputs. It never formats or repairs the project. Developers, agents and CI use the same command.

## Symbol and project analysis

`panda inspect <symbol>` shows the declaration and its contract. A view selects the question to answer about that symbol. The [query definitions](agent-interface.md#semantic-queries) specify reference kinds, symbol resolution and impact paths.

| Question | Command |
| --- | --- |
| Where is the symbol referenced? | `panda inspect transfer --refs` |
| Which sites call or construct it directly? | `panda inspect transfer --callers` |
| Which callers and declarations are affected transitively? | `panda inspect transfer --impact` |
| Which storage operations appear in its body? | `panda inspect transfer --memory` |
| Which public contracts changed? | `panda diff ../old` |
| Which public effect requirements changed? | `panda diff ../old --effects` |

Select at most one `inspect` view. Both `inspect` and `diff` accept `--project <directory>` to select the current project.

`--callers` filters the reference set to direct calls and constructors. `--impact` follows references transitively. `inspect --memory` reports static storage operations. Use `run --profile memory` for measured execution data.

`panda diff <baseline>` takes the baseline as its positional argument and compares all public contracts by default. `--effects` filters that comparison to changes in expanded effects.

## Shared options

An option has the same meaning on every command that accepts it. Support depends on the operation.

An option that takes a value requires a nonempty argument that does not start with `-`. A missing value is a usage error (exit 2) and leaves files unchanged. For paths starting with a dash, use `panda build -o ./-demo.wasm` for an option value or `panda check -- -demo.pnd` for a positional argument.

| Option | Meaning |
| --- | --- |
| `--json` | Return a [versioned JSON report](agent-interface.md#json-schemas). Preserve the operation and its success criteria. |
| `--dry-run` | Preview the edits that `fmt` or `fix` would apply without writing. |
| `--locked` | Require an exact lockfile and leave it unchanged. |
| `--target` | Select the compilation target. |
| `--profile` | Collect runtime measurements. |
| `--allow-read <path>` | Grant one exact file spelling for `run`. |
| `--allow-create <path>` | Grant creation of a new file at one exact spelling for `run`. Existing files are protected. |
| `--mock-network <response>` | Supply a local response for `run` without opening a connection. |
| `-o` | Select an output path. |
| `--help` | Show usage for the selected command. |
