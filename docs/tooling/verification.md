# Project verification and permission reports

## Command responsibilities

The [CLI](cli.md#commands) shares analysis across commands. Each diagnostic identifies a rule. A separate safety check determines whether a tool may edit the source.

| Command | Responsibility | Writes source |
| --- | --- | --- |
| `panda fmt` | Apply the [standard layout](../language/style.md#standard-layout). | Layout only |
| `panda lint` | Check formatting, naming and engineering conventions. | No |
| `panda check` | Check syntax, name resolution, types, mutation, ownership, effects, failures and control flow. | No |
| `panda fix` | Apply all proven-safe repairs for lint and compiler diagnostics. | Verified edits only |
| `panda test` | Execute the selected tests and report their results. | No |
| `panda verify` | Combine `check`, `lint` and `test` for one locked project. | No |
| [`panda review`](agent-interface.md#baseline-review) | Compare two locked projects and replay the baseline's tests on the current implementation. | No |

`lint` compares the source with the exact output of `fmt`. A difference is a lint error. The formatter is the sole definition of canonical layout. Each lint violation is an error. A lint violation alone leaves `check`, `build`, `run` and `test` available.

| Example | Diagnostic owner | Action |
| --- | --- | --- |
| A valid block uses four spaces per level | `lint` | `fmt` changes the indentation to two spaces. |
| A dedent misses every enclosing level | `check` | The author chooses the intended block. |
| A binding is named `userName` | `lint` | A rename requires checking all references and possible collisions. |
| A reference has no visible declaration | `check` | The author identifies the intended binding. |
| An imported name has no uses | `lint` | `fix` may remove the import when resolution and behavior are preserved. |
| A function declares an unnecessary capability | `lint` | Changing a public contract requires review. |
| A caller lacks a required capability | `check` | The author decides whether to grant it or change the call. |
| A pure call has a redundant `do` | `check` | `fix` can remove the marker after proving the call pure. |

Additional lint candidates include unused locals and private declarations, unnecessary `mut` and redundant `fails` entries. These require evidence of non-use and a policy for intentional public contracts. See the [implemented lint rules](agent-interface.md#lint-errors).

### When a program fails to check

`check` reports language errors. `lint` reports conventions and uses the compiler's resolved names and contracts for semantic rules. When compilation fails, package and module naming checks still run. Each parseable root file also receives declaration naming and layout checks. The unused import and unnecessary capability rules remain blocked until the program checks successfully.

For example, a project with `do   print(unknown)` in `src/main.panda` has both an unknown name and extra spaces.

| Command | Findings | Outcome |
| --- | --- | --- |
| `panda check` | `E0201` for the unknown name | Failed |
| `panda lint` | `E0905` for the spacing | Blocked by `check` |
| `panda verify` | `E0201` and `E0905`, each once | Check failed, lint and tests blocked |

All three commands exit with status 1 in this example. After `panda fmt`, lint remains [blocked](agent-interface.md#lint-errors) with an empty diagnostic list until the language error is resolved.

## Safe edits

`fmt` preserves significant tokens, logical line breaks, block structure, literal values and comment content. The [100-column layout](../language/style.md#wrapping) can change continuation lines and optional trailing commas. Formatting twice produces the same source. It never renames a binding, removes an import or rewrites an expression. An editor can safely request layout alone on save.

`fix` handles safe repairs for both `lint` and `check`. Any layout edits use the same formatter. The repair pass rechecks edited sources and compares resolved references, contracts and generated Wasm (the native translation unit for native-only bindings) before writing. It rejects changes to the original inputs during editing. For example, an enum import may be used through a variant even when the enum name never appears again.

Leave decisions about permissions, ownership and recovery to the author. Never introduce `mut`, `take`, `do`, `uses`, `fails` or `try` to silence an error, invent a fallback or match arm, discard a failure or weaken a resource guarantee. Neither a repair nor a completion may introduce unsupported field shorthand as a second construction syntax.

Both editing commands operate on the selected file or root package. They leave dependencies, manifests and lockfiles unchanged. All four commands `fmt`, `fix`, `lint` and `check` support `--json`. The output format never changes whether an edit is applied.

Each edit uses the [shared installation checks](cli.md#output-paths). A different file with identical bytes still counts as a replacement. If two inputs in a batch refer to the same file and either needs an edit, both preview and application fail before writing. Unchanged hard-linked inputs are allowed.

`fmt` and `fix` stage only the files that change. Unchanged modules and dependencies remain inputs to the plan. Panda rechecks the whole input set before the first write and checks sibling spellings by directory before staging, before installation and after installation. Where supported, it holds shared guards on input directories and exclusive guards on destination directories through installation or rollback.

On failure, Panda attempts to undo earlier writes in reverse order. It restores or removes a file only if the installed identity and revision still match. Readers may observe intermediate states of a batch.

Use `panda fmt --dry-run` or `panda fix --dry-run` to preview edits without writing. A successful preview exits with status 0 even when changes are pending. With `--json`, the preview includes the [source hashes and replacement ranges](agent-interface.md#formatting-and-safe-repairs).

## Aggregate verification

`panda verify` is the single project verification command for developers, agents and CI. It requires an exact `Panda.lock` and runs three stages against the same inputs.

| Stage | Scope |
| --- | --- |
| `check` | Validate the program and its dependency contracts. |
| `lint` | Check root-package conventions, including layout. |
| `test` | Run the root package's [test suite](../compiler/projects.md#tests-and-documentation). |

All stages share one source snapshot and a checked production program. The test stage checks any executable examples against that snapshot in a public-only scope. Formatting belongs to the lint stage. Verification leaves sources, manifests and lockfiles unchanged. The test stage includes [property and documentation tests](testing.md).

`panda verify --json` writes a [version 1 report](../../schemas/v1/verify.schema.json) to standard output. The report contains the overall `ok` flag, `stages.check`, `stages.lint` and `stages.test` objects, a single list of [diagnostics](agent-interface.md#structured-diagnostics) and a `tests` array with individual results. Each stage has a `status`. A blocked stage names its `prerequisite`. A skipped stage includes a `reason`. See [JSON schemas](agent-interface.md#json-schemas) for validation and compatibility rules.

| Stage status | Meaning |
| --- | --- |
| `passed` | The stage ran successfully. |
| `failed` | The stage ran and found a violation or execution error. |
| `blocked` | A failed prerequisite prevented completion. Independent findings are retained. |
| `skipped` | The stage does not apply. Give the reason. |

Only a blocked stage carries `prerequisite`, and only a skipped stage carries `reason`. Any failed or blocked stage sets `ok` to false and produces exit status 1.

- A failed check contributes up to 32 diagnostics. A missing or stale lock stops checking at the input error. Independent [naming and layout findings](#when-a-program-fails-to-check) (`E0901`, `E0902`, `E0905`) may accompany it. Both later stages are blocked and `tests` is empty.
- After a successful check, a failed lint stage contributes at least one `E09xx` error. A passed lint stage contributes none. Lint errors leave tests runnable.
- A checked package with no root tests skips the test stage. An invalid test signature (`E1001`) or a failure to prepare the Wasm test environment (`E1002`) fails the stage with an empty `tests` array. Input errors such as a stale lock (`E0001`) and type mismatches in the program (`E0301`) belong to `check`.
- Once individual results are available, an assertion failure, an unchecked case or a trap appears in `tests`. Only lint can contribute diagnostics alongside those results.

Run `panda verify examples/0.4/report` from the repository root to check the [report package](../../examples/0.4/report/Panda.toml).

For [worker applications](../language/concurrency.md), `panda verify --host batch` requires exactly `uses Console` on `main`. `panda verify --host serve` requires exactly `uses Http`. The check stage expands aliases and compiles and validates the Wasm module with the same checks as the selected worker. Verification opens no listener, reads no request and grants no authority. Runtime input, resource limits and response behavior still need application tests.

With `--host` the report includes `host` even on an input error. An incompatible entry produces `E0205` at `main` with `host`, `declaredEffects` and `requiredEffects`. An absent entry also fails the check stage. Without the option, verification covers the language contracts of applications and libraries independently of the deployment host.

## Effect requirements and authority · Accepted design

**Programs declare requirements. Compilers verify contracts. Environments grant authority.**

The application entry's explicit `uses` contract bounds the directly available effects. Check each caller against the declared requirements of its callees. Resolve transparent aliases and preserve the path to each requirement. A declaration permits a call in the static checker. Only the host can grant access to a resource such as a file or endpoint.

- `Panda.toml` carries no duplicate permission list. Derive human reports, JSON and any artifact metadata from the same checked contracts.
- An associated effect has an explicit interface ceiling. Check each implementation against that ceiling. Generic callers may propagate the associated requirement. The entry explicitly names direct requirements in `uses`. It has no `within` clause. Derive underlying host requirements from the [capability boundaries](../language/effects.md#capability-boundaries), keeping their origin paths separate from direct permissions.
- A callee that exceeds its caller's `uses` or an implementation that exceeds its interface ceiling fails verification. Report the missing capability and the path that introduced it. Never update the ceiling automatically. A change within the allowed bounds can still introduce a new host requirement. Surface that change in dependency review.

The compiler checks associated effects and external calls against the [declared contracts](../language/effects.md) through the entry point. Static checks do not enforce a runtime sandbox.

## Inspecting effects

In the report project, run `panda inspect report.display.show --locked --json`. The response includes the declared bound in `symbol.contract.effects`, the checked body's requirements in `bodyRequirements.effects` and the relevant calls in `bodyRequirements.calls`. Both sets contain `Console` in this example. Use [`panda diff <baseline> --effects`](agent-interface.md#contract-differences) to compare expanded public effects against a baseline.

`panda inspect main --json` reports `hostRequirements.effects` and `hostRequirements.paths`. Each path lists the symbols in `via`, the corresponding locations and its source. A `host` path reaches an external operation. A `declaration` path retains a declared primitive requirement, including through recursion. A `ceiling` path bounds an open interface operation. The linked program uses all branches of a closed dispatch and the selected implementations of specialized calls. Multiple paths may reach the same primitive. A partial query omits this report. Runtime grants are separate from these requirements.

`panda diff <baseline> --effects --json` compares expanded capabilities and the host paths behind public functions and implementations. The optional `entryHostChange` also reports host differences when a private entry is added, removed or rerouted. Source offsets do not affect path equality. See the [payment comparison](../../tests/projects/queries.rs) and [associated-effect queries](../../tests/projects/modules.rs).
