# Tooling and agent interface

Panda 0.4 provides a [project CLI](../compiler/projects.md) with source-aware tools. Single-file programs retain the [0.1 Wasm interface](../compiler/wasm-mvp.md), [0.2 contracts](../compiler/contracts.md) and [0.3 ownership checks](../compiler/ownership.md). Use `panda help` for the complete command grammar.

| Purpose | Commands |
| --- | --- |
| Packages | `new`, `add`, `remove`, `lock` |
| Verification | `check`, `fmt --check`, `lint`, `test` |
| Builds and execution | `build --target wasm`, `build --target native`, `run` |
| Review | `doc`, `inspect`, `refs`, `callers`, `impact` |
| Changes | `diff --contracts`, `diff --effects`, `fix --safe`, `fmt` |
| Storage costs | `inspect --memory`, `run --profile memory` |

All source positions use zero-based UTF-8 byte offsets with exclusive ends. Human diagnostics use one-based lines and Unicode scalar columns. A path is relative to the invocation directory when the input path is relative. Each related declaration and edit carries its own path.

## Structured diagnostics

For `print(7)` on the first line of `sample.panda`, the entry permits Console but the call lacks `do`. Run `panda check --json sample.panda`. This mode writes one JSON object to standard output. Success has exit code 0, `ok: true` and an empty diagnostics array. Invalid input has exit code 1 and the first diagnostic. Usage errors retain exit code 2 and go to standard error.

```json
{
  "version": 1,
  "ok": false,
  "diagnostics": [
    {
      "code": "E0502",
      "severity": "error",
      "kind": "missing_effect_marker",
      "message": "call to 'print' requires do",
      "primary": {
        "file": "sample.panda",
        "startByte": 0,
        "endByte": 5
      },
      "requiredEffects": [
        "Console"
      ],
      "suggestions": [
        {
          "applicability": "review",
          "edits": [
            {
              "file": "sample.panda",
              "startByte": 0,
              "endByte": 0,
              "text": "do "
            }
          ]
        }
      ]
    }
  ]
}
```

Each suggestion is an edit set against the original file. Apply insertions in descending byte order and recheck the program. For an unmarked effectful receiver in `read().n`, the two insertions yield `(do read()).n`. A marker never grants its enclosing function an external capability.

Diagnostic fields depend on the check. `related` contains a location and a message for each supporting declaration or previous use. Errors inside named functions can carry `enclosingFunction`. A project `check --json` can also report `reviewImpact`, the callers to revisit if the enclosing contract changes.

| Diagnostic | Context |
| --- | --- |
| `E0203`, `E0204` | A private declaration or invalid import |
| `E0301`, `E0302` | Expected and actual types or arity, with parameter origins when available |
| `E0304` | Missing cases for an incomplete variant match |
| `E0401` | Write site, binding and parameter, plus a review-only `mut` insertion for an already writable local |
| `E0501` | Callee, caller's allowed effects, expanded requirements and missing effects |
| `E0502`, `E0503` | Missing external marker or an unexpected marker on a pure call |
| `E0601`, `E0602` | Failure types, whether propagation is covered, missing failure declarations and review options |
| `E0801` through `E0805` | [Ownership diagnostics](../compiler/ownership.md#acceptance) with previous moves, view uses or possible writes |

`panda lint` checks root sources and reports unused imports (`W0201`) and declared capabilities that calls in the body do not require (`W0501`). Required capabilities include all statically checked branches and the full declared bounds of called functions. A callee may itself use fewer capabilities than it declares. Changing its contract requires a separate review. Warnings are advisory unless `--deny-warnings` is set.

## Semantic queries

Run these commands in [the report package](../../examples/0.4/report/Panda.toml). Append `--json` for a machine response, or pass `--project examples/0.4/report` from the repository root.

```sh
panda inspect batch.normalize
panda refs permissions.Output
panda callers calibration.sensor.calibrate
panda impact permissions.Output
panda inspect normalize --memory
panda run --locked --profile memory
```

A symbol has a qualified name such as `report.batch.normalize` or `package.module.Type.method`. A unique suffix such as `normalize` also works. Ambiguous queries list the alternatives. The script has the name `report.main.<script>`. Quote it in a shell.

- `inspect` returns a declaration, source location, access modes, success type, failure set and expanded effects as applicable. A checked function's `bodyRequirements` lists its required capabilities and the calls that impose them.
- `refs` includes imports, type mentions, variant uses, effect references, constructors and calls to the queried symbol.
- `callers` selects direct calls and constructors. Repeated calls have separate locations. Receiver types disambiguate methods.
- `impact` follows references backwards, excluding unused imports. Each affected declaration or script has a shortest path witness. `from` refers to `to`, and `depth` counts edges from the query. A recursive cycle terminates without reporting the original symbol as its own transitive impact.

In the example, `report.permissions.Output` reaches `report.display.Report`, then `report.display.show`, then `report.main.<script>`. A change to `calibration.sensor.calibrate` also reaches the application across the dependency boundary.

## Contract differences

The baseline is another local project with the same root package name and a valid check. For the sample, copy both packages to keep the relative dependency path intact. From the repository root, use a fresh directory for the edited copy.

```sh
work=$(mktemp -d)
cp -R examples/0.4 "$work/current"
printf 'pub effects Output = Console, Network\n' > "$work/current/report/src/permissions.panda"
panda diff --effects --against examples/0.4/report "$work/current/report"
panda diff --contracts --against examples/0.4/report "$work/current/report" --json
```

Both commands report the added `Network` permission on the public alias and on `show`, even though its declaration and call sites are unchanged. The script still permits only `Console`. A check therefore reports `E0501`.

`--contracts` compares public function and method parameters, access modes, return types, failure sets, expanded effects, public records and enum variants across the graph. `--effects` filters for changes in expanded capabilities. Equivalent effect sets compare equal regardless of declaration order. Private definitions can affect public contracts through expansion. The JSON `changes` array includes before and after contracts, capability deltas, affected names and witness sites from both revisions.

A successful query or diff sets `ok` to true. `checked` reports whether the current program passed the checker. When an edit breaks an import or a function body, partial analysis can still resolve declarations and free calls. Method references require a resolved receiver. An earlier error can prevent resolution of later expressions in the same body. Unknown effect sets and their deltas are `null`. Use `check` to decide whether a build is valid. Unparseable projects and invalid baselines can prevent a comparison.

## Formatting and safe repairs

`panda fmt` normalizes spacing, two-space nesting, blank lines and LF endings as defined in the [Panda style guide](../language/style.md). It preserves comments and checks that the token sequence, significant newlines and indentation boundaries stay identical. It parses all selected files before writing. A project edit affects only the root package.

`panda fix --safe` removes redundant `do` markers on calls the checker proves pure. The repair pass tolerates this one diagnostic, checks the resulting program in strict mode and compares both generated Wasm binaries. Any other error prevents installation of the edit set. The command does not add `mut`, `take`, `do`, `uses` or `fails`, widen aliases, discard failures or select a recovery policy.

Both commands accept `--check` for a read-only preview. They return 1 if that preview contains edits. `--json` includes the file, SHA-256 of the original UTF-8 bytes and `replacements` with original byte ranges and replacement text. A formatter replacement covers the full file. Apply ranges from high to low. The CLI verifies the source revisions and stages replacements before installation. Each file is replaced by a same-directory rename. A multi-file operation has best-effort rollback on a write failure and no crash-atomic guarantee across files.

## Storage evidence

`inspect --memory` reports static operations, including literal templates, allocation sites, retains, transfers, borrows, views, exclusive writes and possible copies. A full array overwrite may allocate without copying the old payload. Site counts describe code locations. Runtime allocation and copy totals remain `null` until measured.

`run --profile memory` keeps program output on standard output. A successful run writes one JSON object to standard error with `version`, `lastUse`, aggregate `memory` counters and a `sites` array. Each storage helper reports a location, operation (`new`, `thaw`, `set!` or `fill!`), executions, allocations, pool hits, copied bytes and in-place writes. The helper's counters exclude argument evaluation. A checked write with an invalid index counts as an execution and performs no write. An early exit during argument evaluation skips the helper.

The [report sample](../../examples/0.4/report/src/batch.panda) executes `readings.set!` three times and copies 32 payload bytes. The [allocation and copy benchmarks](../compiler/memory-report.md) describe the measurement boundary. A single run cannot establish a guarantee for unobserved paths.

Package publishing, a language server, interactive evaluation, symbol moves, general renaming and test coverage are outside the 0.4 command set.
