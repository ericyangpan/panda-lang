# SDK coverage and mutation checks

Run from the compiler checkout with Cargo, Python 3, Node and the native build prerequisites.

```sh
python3 tools/check-sdk.py --out target/sdk.json
python3 tools/check-sdk.py --large --mutate --out target/sdk-full.json
python3 tools/check-sdk.py --package sdk/csv --package sdk/url --out target/sdk-packages.json
python3 tools/test-check-sdk.py
```

The default run uses seed 1729 and 512 inputs per [differential generator](../../tools/fuzz-programs.py). Every batch runs against the Python reference output. The console suite runs the Rust tests matching `_sdk::` and records each verified program, input and expected output. The audit replays those cases on Node using instrumented Wasm. A failed baseline or runner error stops the audit.

Use `--seed` and `--cases` to change the generated input set. For a small Wasm-only run, use `--skip-console --cases 16`. The full Linux suite checks the four bundled packages and all eight targeted mutations with `--skip-console --cases 128 --mutate`. The optional `--large` cases allocate collections with millions of elements and run one at a time. The `runs` object counts executions, with up to 128 generated inputs per batch. Without `--out` the JSON report goes to stdout.

## Reading the report

The denominator includes all top-level `sdk/std/*.panda` implementation files, including unlinked functions and defensive branches. Files ending in `_test.panda` are excluded. Each file has a SHA-256 digest, counts, misses and individual sites. `hits` lists the distinct cases or batches that reached a site. Generic instances share source sites.

- A line counts once if any expression that starts there executed. Standalone declarations, comments and pattern labels alone add no lines.
- Branches count each `if` outcome, including an implicit else, each short-circuit or right operand evaluation for `and` and `or`, each `match` arm and success or propagation for each `try`. Conditional loops count entering the body and natural completion separately. A `break` skips natural completion. Unconditional loops have no condition to cover.
- A missed branch is recorded as `line:byte:kind` with one-based lines and UTF-8 byte columns. A line site's byte column is always one. `missedGuards` lists missed lines containing `invariant_failed(`. They remain in the denominator. Reachability requires separate evidence.

The probes belong to a Rust test executable. Normal compiler builds emit no probes. Counts describe the Panda source reached by Node Wasm, excluding native execution, Rust and JavaScript hosts, and static checks.

## Package tests

Repeat `--package DIR` for each locked package to include. The `packages` object reports each package independently using its own tests on the embedded Wasm runner. The audit compares passing test names, kinds, case counts and assertion counts with and without probes under the same seed. Each site's hits group generated inputs by test name.

Only the root package's implementation files contribute to its denominator. This excludes dependencies, `*_test.panda` files and free test entry functions. Files with no executable expressions have zero sites. Package results stay separate from the Node totals and the standard library mutations.

## Reading a mutation

`--mutate` applies one exact source substitution at a time in the test compiler's memory. It leaves the checkout unchanged. The [fault list](../../tools/check-sdk.py) targets specific semantic boundaries. Each edit records the original and replacement text. `reached` reports baseline coverage of the edited line.

- `killed` includes the first case with an observable output or failure difference.
- `survived` means the entire selected corpus produced the expected results. Check for equivalent edits, missing inputs and weak assertions.
- `invalid` identifies a stale or ambiguous edit or a compilation failure.

The command writes the report and exits with status 1 for any surviving or invalid edit. Each file lists their IDs separately. Coverage and mutation results describe this corpus only. Neither proves an error branch unreachable.
