# Tooling and agent interface

Panda provides a [project CLI](../compiler/projects.md) with source-aware tools. Single-file programs and packages share the [entry and standard library](../language/programs.md), [contracts](../language/contracts.md) and [ownership checks](../compiler/ownership.md). Use `panda help` to list commands and `panda help <command>` for options.

See the [CLI reference](cli.md) for [package management](cli.md#initialization-and-packages), [symbol queries and comparisons](cli.md#symbol-and-project-analysis) and [shared options](cli.md#shared-options). Run [`panda verify --json`](verification.md#aggregate-verification) for a single locked check, lint and test report.

All source positions use zero-based UTF-8 byte offsets with exclusive ends. Human diagnostics use one-based lines and Unicode scalar columns. A path is relative to the invocation directory when the input path is relative. Each related declaration and edit carries its own path.

## Query the local compiler

Use the same Panda executable for discovery and for checking the code. These queries work offline without opening a project, changing its lockfile or running any Panda code.

```sh
panda --version
panda capabilities --find join
panda capabilities --find 'sorted?' --json
panda capabilities --json
panda capabilities std.fs.read --json
panda capabilities Array.get --json
```

`--version` prints `panda <release>`. Match that release against the `compiler` string in each successful [capabilities report](../../schemas/v1/capabilities.schema.json). The integer `version` selects the JSON schema. If the executable changes or the releases disagree, discard cached results and query the selected executable again.

The full catalog has `filter: null`. It lists standard imports, selected prelude items and built-in effects. Read `targets` for the available build targets and `limits` for the maximum collection length, input byte count and diagnostic count. When present, `language.sourceExtension` gives the exact source suffix, including the dot. Use lowercase `.panda` for this compiler, as in `sample.panda`.

A filtered report echoes the query in `filter` and omits `language`. A positional query takes an exact catalog name or a namespace such as `std.text`. A successful query with `symbols: []` means no match in this catalog. Use [`inspect`](#semantic-queries) for project declarations.

If an older compiler only supports the full catalog, search its `symbols` locally. If the command is unavailable, the schema is unfamiliar or the full catalog lacks a needed field, consult `panda help` and the documentation for that release. Leave unconfirmed features out of generated code. Check the result with the same compiler using `panda check --json sample.panda` for a standalone file or `panda check --locked --json` in a locked package when supported.

The standard catalog excludes project dependencies. For a [bundled package](../compiler/projects.md#bundled-sdk-packages) such as `csv`, run `panda pkg add csv --sdk` once in a new project. Read the installed signatures and examples with `panda doc vendor/csv --locked`. In a project with an existing dependency, use its declared path. Use `use csv` in each file that needs the package.

### Find a call by short name

When the module or receiver is unknown, start with `panda capabilities --find join`. The result has one line per call form.

```text
use std.path  |  try path.join(base: String, part: String) -> String fails path.PathError
use std.text  |  try text.join(items: Array[String], *, with: String) -> String fails text.TextError
```

Select by argument types and labels. For an array of strings, import `std.text` and write `try text.join(parts, with: ", ")`. Each line shows a typed signature. Supply ordinary arguments by position or by their displayed labels. Keep every label after `*`. Omit the separator at the call site. For methods, replace `value` with the receiver. A `mut` receiver must be writable. Keep `do` for effects. Use `try` to propagate a failure or handle the result explicitly.

`--find` matches the complete final name of a function or method, ignoring ASCII case. Quote names like `'sorted?'` and `'set!'` so the shell preserves the suffix. All matching entries appear in catalog order. With `--json`, check for `"mode":"find"` and read the original catalog entries in `symbols`. The positional and full queries omit `mode`. Keep the query mode in any cache key.

### Reading a contract

The import resolver uses the same standard names as the catalog. Each entry includes its display signature, expanded `uses`, `fails` and `forbids`, and constraints. The signature displays call labels. The names before `*` are valid optional labels. For example, `std.fs.read` takes one string with optional label `path:`, requires `FileSystem.Read` and can fail with `std.fs.FileError`. With `use std.fs`, a caller can propagate the failure with `try do fs.read(path)`. The host must grant file access separately.

For instance methods the optional `receiver` gives the receiver type. Query `Array.get` to obtain `get(index: Int) -> Option[T]` on `Array[T]`. Call it as `items.get(index)`. The query key cannot be imported or used as a type-level function. An exclamation mark requires a writable receiver. A type query such as `Map` also returns its methods. Query `std.json.DecodeError.path` or `std.json.EncodeError.path` for the `problem.path()` method in a JSON failure arm.

`additionalForms` lists receiver specializations and alternative argument forms with their own `signature`, `fails` and `constraints`. They share the entry's `uses` and `forbids`. For example `view()` is infallible and `view(start..end)` can fail with `Bounds`. On `Buffer[Byte]` and `View[Byte]`, `get` returns `Option[Int]`. In `Option.require`, `E` denotes the error type supplied by the caller. See the [collection contracts](../language/types.md#collections-and-text).

`panda inspect` resolves project declarations first. When an exact built-in identity has no indexed declaration, the diagnostic names its catalog query. For example, use `panda capabilities std.text.trim --json` for the text operation. A misspelled identity remains an unknown symbol.

### Editor tokens

In the full catalog's optional `language` object, `reservedWords` includes reserved built-ins and `symbols` lists punctuation and operators. `lineComment`, `stringDelimiter`, `escapeCodes` and `identifierSuffixes` describe token spellings.

## JSON schemas

The [v1 schemas](../../schemas/v1/) use JSON Schema Draft 2020-12. Select the entry file by command and the report's integer `version`. Keep the directory together and give the validator the entry file's URI as its base. Relative `$ref` values resolve to local files, including the [common definitions](../../schemas/v1/common.schema.json) and [diagnostic](../../schemas/v1/diagnostic.schema.json).

| Invocation | Schema | Report |
| --- | --- | --- |
| `check --json` | [check](../../schemas/v1/check.schema.json) | Language diagnostics |
| `lint --json` | [lint](../../schemas/v1/lint.schema.json) | Convention violations and any blocked prerequisite |
| `fmt --json`, `fix --json` | [edit](../../schemas/v1/edit.schema.json) | Applied or proposed replacements |
| `test --json` | [test](../../schemas/v1/test.schema.json) | Test results or diagnostics |
| `verify --json` | [verify](../../schemas/v1/verify.schema.json) | Locked stage outcomes, diagnostics, tests and the selected [worker host](verification.md#aggregate-verification) when requested |
| `capabilities --json` | [capabilities](../../schemas/v1/capabilities.schema.json) | Standard imports, principal prelude contracts and compiler limits |
| `inspect --json` | [inspect](../../schemas/v1/inspect.schema.json) | Symbol and selected analysis |
| `diff --json` | [diff](../../schemas/v1/diff.schema.json) | Public contract changes |
| `review --json` | [review](../../schemas/v1/review.schema.json) | Locked verification, changes and baseline replay |
| `doc --json` | [doc](../../schemas/v1/doc.schema.json) | Public API of the root package |
| `pkg generate --json` | [generation](../../schemas/v1/generate.schema.json) | Script, input and output paths and digests, plus write status |
| `run --profile memory` | [memory profile](../../schemas/v1/memory-profile.schema.json) | Runtime counters on standard error |

The `--json` commands write one object to standard output. A successful `doc --json -o <file>` writes it to the specified file. Read `ok` for the command outcome (exit 0 or 1) and `diagnostics` for reported errors. The capabilities catalog omits `diagnostics`. A failed test or blocked lint run can have an empty diagnostics array. For `inspect` and `diff`, `ok: true` with `checked: false` means the query returned a partial result. Usage errors exit with code 2 and print text to standard error. The memory profile has its own structure and appears only on a successful run.

In `inspect` and API contracts a generic record lists its declaration parameters under `typeParameters`. On an instance method, `receiverTypeParameters` identifies the parameters already fixed by the receiver. Only `typeParameters` can be supplied at the call. For `Item[T].with[U]`, a caller can write `item.with[String](value)`. A type-level factory on the open name accepts owner parameters first. Empty parameter lists are omitted.

The command determines which diagnostics can appear together.

- `check`, partial symbol queries and the check stage of `verify` report up to 32 distinct compiler diagnostics. Independent syntax errors are collected across files. A body can resume at its next top-level statement after a failed expression. Statements using a failed declaration are skipped. An invalid declaration, import or specialization can block further checking. Ownership diagnostics require fully typed bodies. Failed analysis cannot be executed or used as a successful build.
- `fmt`, `fix` and `doc` stop at the first input or compiler error (`E00xx` through `E08xx`).
- `test` stops at the first input, compiler or test setup error (`E1001` for an invalid test signature, `E1002` for runner setup). Once tests run, individual failures appear in `tests` with an empty `diagnostics` array.
- `lint` reports a single input error (`E0001`) or a list of convention violations (`E09xx`). When blocked, it can report only naming and layout violations (`E0901`, `E0902`, `E0905`).
- `verify` combines stage results. A failed check can accompany independent lint findings. After a successful check, lint findings can accompany a test setup error or individual test results.

The report version is independent of the compiler version. Within v1, producers may add optional fields and readers should ignore unknown fields. Removing a field, adding a required field or changing a field's type or meaning requires a new report version and a corresponding schema directory.

Run `cargo test --locked --test projects` to validate the schemas and real CLI responses. The [test harness](../../tests/projects/schemas.rs) shows how to register all references offline.

## Structured diagnostics

Each diagnostic has one registered pair of `code` and `kind`. For example, `E0301` always means `type_mismatch` and `E0903` always means `unused_import`. The [diagnostic schema](../../schemas/v1/diagnostic.schema.json) rejects unknown codes, unknown kinds and mismatched pairs. The compiler exposes the same catalog through `Code::ALL`. Tools can branch on either identifier independently of the wording of `message`.

`E0100` (`syntax_error`) for a misplaced [contract clause](../language/contracts.md) includes `contractClause`, `contractViolation` and `contractOrder`. The violation is `order`, `duplicate` or `position`. The first two identify the conflicting clause in `related`. Each clause can appear once between the signature and the first statement. Combine entries with commas.

`E0704` (`unsupported_feature`) reports a compiler profile restriction with a `feature` query key, the `requested` element and `supported` choices. For example `Buffer[View[Int]]` identifies `Buffer` with the requested element `View[Int]`. Buffers accept ordinary storable values and the packed unit `Byte`. Preserve the application's data model when deciding whether to change representation.

`E0703` (`invalid_pil`) identifies an internal compiler defect. The `pass` field identifies the failing [PIL boundary](../compiler/pil.md#verification). Retain the minimal input, compiler version and diagnostic together. Source edits, expanded grants and retrying with a different target cannot establish the validity of a failed transformation.

Save this example as `sample.panda`. The entry declares Console access. The call needs a `do` marker.

```panda
fn main()
  uses Console

  print(7)
```

Run `panda check --json sample.panda`. This mode writes one JSON object to standard output. Success has exit code 0, `ok: true` and an empty diagnostics array. Invalid input has exit code 1 and one or more diagnostics in source traversal order. Usage errors retain exit code 2 and go to standard error.

```json
{
  "diagnostics": [
    {
      "callSignature": "print[T](value: T) -> Unit uses Console  [T is Int, Float, Decimal, Bool or String]",
      "callee": "print",
      "code": "E0502",
      "enclosingFunction": {
        "location": {
          "endByte": 7,
          "file": "sample.panda",
          "startByte": 3
        },
        "name": "main"
      },
      "kind": "missing_effect_marker",
      "message": "call to 'print' requires do",
      "primary": {
        "endByte": 33,
        "file": "sample.panda",
        "startByte": 28
      },
      "requiredEffects": [
        "Console"
      ],
      "severity": "error",
      "suggestions": [
        {
          "applicability": "review",
          "edits": [
            {
              "endByte": 28,
              "file": "sample.panda",
              "startByte": 28,
              "text": "do "
            }
          ]
        }
      ]
    }
  ],
  "ok": false,
  "version": 1
}
```

Each suggestion is an edit set against the original file. Review the edits, replace each half-open byte range with its `text` in descending byte order and recheck the program. For an unmarked effectful receiver in `read().n`, the two insertions yield `(do read()).n`. A marker never grants its enclosing function an external capability.

An empty `text` deletes the indicated range. For example, `fn accept?(n: Int) -> Bool` declares its Boolean result twice. The syntax error offers one review-only deletion of the redundant result annotation. A conflicting type such as `-> Int` requires a decision about the function's contract and has no suggested edit.

Diagnostic fields depend on the check. `related` contains a location and a message for each supporting declaration or previous use. Errors inside named functions can carry `enclosingFunction`. A project `check --json` can also report `reviewImpact`, the callers to revisit if the enclosing contract changes.

For a resolved call, `callee` identifies the target and `callSignature` can show its full display signature. Read all labels and clauses before editing. For example, the first error on `math.clamp(3, 1, 2)` identifies `min` and the signature also shows `max` and `fails Bounds`. A missing `do` can include `missingEffects` if the caller lacks permissions. Adding the marker alone cannot grant them.

For an unknown call, `importCandidate` can describe one exact, unique match in the standard library. Its `path` is the part after `use`, `name` identifies the catalog item, and `signature` describes the candidate. For example, `path.join(a, b)` can suggest `use std.path`. A bare `join(a, b)` is ambiguous and has no candidate. Verify the intended target and review its requirements before adding an import.

A missing module in a type can hide other unresolved names. The check stage in the CLI and editor can report additional qualified standard modules in the same response. Group candidates by source file and path. A module may be needed in more than one file. The compiler uses at most three extra in-memory passes, preserves original source locations and never adds an import automatically. Only a fresh check of the edited source can pass.

An unknown member on an imported standard module or a built-in receiver can have a `catalogFilter`. Pass it as the name argument to `panda capabilities` to list the public choices. For example, `panda capabilities String --json` describes how to count bytes, scalar values or grapheme clusters.

| Diagnostic | Context |
| --- | --- |
| `E0203`, `E0204` | A private declaration or invalid import |
| `E0205` · `invalid_entry` | Missing or invalid `main` or executable statements outside functions |
| `E0206` · `test_only_call` | An assertion is reachable outside the test graph |
| `E0301`, `E0302` | Expected and actual types or arity, with parameter origins when available |
| `E0301` on a bare variant pattern | When a module prefix is required, `actual` gives the bare name and `qualifiedCases` lists matching qualified names. Multiple candidates require an explicit choice. |
| `E0304` | `missingCases` uses the matching file's imports. For example, `use hex` produces `Err(hex.TooLarge)` and `use hex.Error` produces `Err(TooLarge)`. |
| `E0305` | Actual type of an unused expression and options for explicit consumption |
| `E0306` | Invalid compile-time expression, arithmetic overflow or cyclic constant dependency |
| `E0307` | Supplied argument index and actual label (`_` for positional), with the expected label or the remaining eligible labels (`remainingLabels`) after default omissions. No inferred edit |
| `E0401` | Write site, binding and parameter, plus a review-only `mut` insertion for an already writable local |
| `E0501` | Callee, caller's allowed effects, expanded requirements and missing effects |
| `E0502`, `E0503` | Missing external marker or an unexpected marker on a pure call |
| `E0601`, `E0602` | Failure types, whether propagation is covered, missing failure declarations and review options |
| `E0801` through `E0805` | [Ownership diagnostics](../compiler/ownership.md#acceptance) with previous moves, view uses or possible writes |
| `E0806` and `E0807` | Possible allocation or missing guarantee, with `restriction`, `operation` and `callPath`. For allocations inside the bundled library, the primary location identifies the public call, such as `items.append!`. A callback that allocates in user code retains its own source location. |
| `E1001` · `invalid_test_signature` | A root test declaration violates the [test entry requirements](../compiler/projects.md#tests-and-documentation). The primary range selects an incompatible result type, parameter or declaration name. |
| `E1002` · `test_setup_error` | The runner could not prepare the Wasm module, instance, test export or requested replay. The primary location is the project root at byte zero. |
| `E1003` · `invalid_documentation_example` | An [executable example](testing.md#executable-examples) failed to compile. `causeCode` and `causeKind` preserve the underlying error. |

`test` and `verify` use the same test diagnostics. A signature or setup error omits `tests` from `test --json` and leaves it empty in [`verify --json`](verification.md#aggregate-verification). Individual test failures appear in the result array.

## Lint errors

Run `panda lint` in a package or pass a project directory or standalone file. Lint reports convention violations in the selected file or root package. It leaves sources and lockfiles unchanged. Each violation has severity `error`. For standalone sources, `lint` and `check` follow symbolic links and use the same UTF-8 validation. Project source files and sources selected for editing must be regular files.

Input validation rejects non-ASCII package names, module names and source filenames with `E0001`. Lint checks the spelling of the standalone filename stem or the root package and its modules. Each parseable root file also gets declaration naming and layout checks. Unused imports and unnecessary capabilities require a successful check of the program and its dependencies. If that check fails, lint retains the independent findings and marks the run `blocked`. Run `panda check` for the language diagnostic or [`panda verify`](verification.md#aggregate-verification) for a combined project report.

| Result | Exit | Plain output |
| --- | --- | --- |
| Complete, no violations | 0 | Silent |
| Complete, violations found | 1 | Errors on standard error |
| Blocked by a language error | 1 | Available lint errors and a prompt to run `panda check` on standard error |
| Input or lockfile error | 1 | Input diagnostic on standard error |
| Invalid command usage | 2 | Usage error on standard error |

With `--json`, read `ok` from the report on standard output. It is true only for a complete, clean run. A blocked report adds `status` and `prerequisite` to the usual diagnostic envelope. For an entry whose body declares `uses Console` and calls `do print(unknown)` with canonical formatting, lint returns the following report.

```json
{
  "version": 1,
  "ok": false,
  "status": "blocked",
  "prerequisite": "check",
  "diagnostics": []
}
```

An empty diagnostic list can accompany a blocked run. Input errors such as a missing file or a stale lock with `--locked` are reported before source analysis. Usage errors always go to standard error.

| Code | Check |
| --- | --- |
| `E0901` | Use `snake_case` for packages, modules, source file stems, functions, methods, fields, parameters and local bindings. |
| `E0902` | Use `UpperCamelCase` for types, enum variants and effect aliases. |
| `E0903` | An imported declaration is unused in the importing module. |
| `E0904` | A declared capability is unnecessary for the calls in the body. |
| `E0905` | Source differs from `panda fmt` output. The range marks the first difference in the file. |

[Name checks](../language/style.md#naming-conventions) report each declaration once. Repeated parameters and explicit declarations such as `mut badName = 1` each have their own location, even when `check` reports a duplicate binding. Assignments to a visible binding do not repeat its naming error.

The JSON fields `name`, `declaration` and `expected` identify the spelling, category and convention. Package, module and source filename errors point to the manifest, directory or file with a zero-length range at byte zero. Other errors point to the declared name. Standalone files have no package or module name.

Required capabilities include all statically checked branches and the full declared bounds of called functions. A callee may itself use fewer capabilities than it declares. Changing its contract requires a separate review.

## Source generation

`panda pkg generate --input options.json --json` checks the locked package with proposed [generated source](../compiler/module-interfaces.md#bounded-source-generation). On success, `generator`, `input` and `output` each contain a package-relative `file` and a lowercase `sha256` over the exact file bytes. `changed` is true only if the invocation installed a new revision. Filenames in this receipt use `/`. On failure the normal diagnostic points to the failing input or proposed source.

## Semantic queries

Run these commands in [the report package](../../examples/0.4/report/Panda.toml). Append `--json` for a machine response, or pass `--project examples/0.4/report` from the repository root.

```sh
panda inspect batch.normalize
panda inspect permissions.Output --refs
panda inspect calibration.sensor.calibrate --callers
panda inspect permissions.Output --impact
panda inspect normalize --memory
panda run --locked --profile memory
```

A symbol has a qualified name such as `report.batch.normalize` or `package.module.Type.method`. A unique suffix such as `normalize` also works. Package and module components require exact ASCII spelling in both complete names and suffixes. Compare type, function and member names in NFC. Ambiguous queries list the alternatives. The application entry is `report.main`. A symbol includes its `visibility` (`private`, `pkg` or `pub`). Only `pub` sets the `public` flag.

Every `inspect --json` report identifies the selected `view`, including errors. A successful query includes `symbol` and the fields below. Empty result lists are arrays. A failed query has diagnostics and omits the symbol and analysis fields.

| Option | `view` | Fields on success |
| --- | --- | --- |
| Default | `declaration` | `bodyRequirements` for a checked function or method |
| `--refs` | `refs` | `references` |
| `--callers` | `callers` | `references` containing only calls and constructors |
| `--impact` | `impact` | `affected` with a depth for each witness |
| `--memory` | `memory` | `memory` and `bodyRequirements` for a checked function or method |

In a checked result, `symbol.contract.effects` for a function, method or effect alias is an array. An empty array means no effects. Only a partial result (`checked: false`) can use `null` for unresolved effects. Partial results omit `bodyRequirements`, `hostRequirements` and `mutation`. Memory inspection requires a successful check.

The checked declaration and memory views include `mutation` for a `mut` parameter or `!` receiver when a call can fail, return a `Result` or return a type parameter. `normalReturn` commits changes. `returnedErr` is `commit` for an ordinary `Result` or `commitIfResult` for a generic return type. `escapingFailure` preserves mutable inputs when a declared failure escapes. `externalEffects` records that external actions are never rolled back.

Each `mutation.parameters` entry indexes `symbol.contract.parameters` from zero, including the receiver. The text view numbers parameters from one. Its `protection` is `writeBackOnReturn` for ordinary values, `rejectEscapeAfterWrite` for exclusive collections or `bySpecialization` when the storage depends on a type argument. See [failure atomicity](../compiler/ownership.md#failure-atomicity).

For a checked function, the declaration and memory views can also include `builtinCalls`. Each entry gives the method's capability catalog `name`, the receiver type at that call and the source `location` of the member name. For example, `panda inspect summarize --project examples/0.19/stock_report --json` reports `Map.values` on `Map[String, Int]`. Use `panda capabilities Map.values --json` to look up the public contract. The list follows source order. A generic receiver can retain a type parameter. The field is absent for partial results and when no catalog method is called.

- `inspect` returns a declaration, source location, access modes, success type, failure set and expanded effects as applicable. A checked function's `bodyRequirements` lists its required capabilities and the calls that impose them. [Host paths](verification.md#inspecting-effects) in `hostRequirements` describe primitive requirements introduced by those calls. The optional `nativeLibraries` array reports reachable [native adapters](../compiler/module-interfaces.md#native-zlib) with `name`, `target`, `platforms`, `version`, `adapter` and `symbols`. A library dependency alone grants no capability.
- `--refs` includes imports, type mentions, variant uses, effect references, constructors and calls to the queried symbol.
- `--callers` selects direct calls and constructors. Repeated calls have separate locations. Receiver types disambiguate methods.
- `--impact` follows references backwards. Imports appear in `--refs` and are excluded from both `affected` and diagnostic `reviewImpact`. Actual uses of imported symbols still count. Each affected declaration has a shortest path witness. `from` refers to `to`, and `depth` counts edges from the query. A recursive cycle terminates without reporting the original symbol as its own transitive impact.

In the example, `report.permissions.Output` reaches `report.display.Report`, then `report.display.show`, then `report.main`. A change to `calibration.sensor.calibrate` also reaches the application across the dependency boundary.

## Contract differences

The baseline is another local project with the same root package name and a valid check. For the sample, copy both packages to keep the relative dependency path intact. From the repository root, use a fresh directory for the edited copy.

```sh
work=$(mktemp -d)
cp -R examples/0.4 "$work/current"
printf 'pub effects Output = Console, Network\n' > "$work/current/report/src/permissions/permissions.panda"
panda diff examples/0.4/report --project "$work/current/report" --effects
panda diff examples/0.4/report --project "$work/current/report" --json
```

Both commands report the added `Network` permission on the public alias and on `show`, even though its declaration and call sites are unchanged. The entry still permits only `Console`. A check therefore reports `E0501`.

`panda diff <baseline>` compares public function and method parameters, access modes, return types, failure sets, restrictions, expanded effects, domains, records and enum variants across the graph. `--effects` filters for changes in expanded capabilities, capability ceilings and host requirements. Equivalent effect sets compare equal regardless of declaration order. Private definitions can affect public contracts through expansion.

Each item in `changes` has before and after contracts, capability deltas, affected names and witness sites from both revisions. `beforeLocation` and `afterLocation` point to the declaration in each revision where it is public. In `beforeSites` and `afterSites`, `depth` counts the shortest chain of references back to the changed symbol. Direct references have depth 1.

When both contracts exist and differ, `changedPaths` lists JSON Pointers relative to `before` and `after`. For example, `/fields/0/default` identifies a change to an evaluated default, `/bounds/T` identifies a generic constraint and `/base` can identify an interval change. An optional property can exist on only one side. A change in the number or order of fields points to `/fields` as a whole. Host and validator changes can leave both contracts identical and omit `changedPaths`.

Checked capability comparisons also include `addedHostEffects`, `removedHostEffects`, `beforeHostRequirements` and `afterHostRequirements`. A public function can reach a primitive operation through a new helper without changing its `uses` clause. This changes the reported path even when both effect deltas are empty. The optional `entryHostChange` carries the same four fields and a `kind` of `added`, `removed` or `changed`. The missing side of an entry comparison has empty effects and paths. The full diff includes the addition or removal of a pure entry. `--effects` requires a host difference for an entry report. Partial analysis omits host comparisons.

For a public [refinement](../language/validation-errors.md) with the same named validator in two checked projects, `validatorChanges` lists differences in the predicate and its reachable definitions. For example, changing a private helper from `n >= 18` to `n > 18` can leave `before` and `after` identical. The helper appears with `kind: "changed"` and locations in both revisions. `added` and `removed` refer to reachability from the predicate, so a redirected import can produce both even when both callees still exist. `affected` and the witness sites identify consumers of the public domain.

Source comparison uses significant tokens, resolved targets and declaration contracts. It ignores comments, layout and optional trailing commas. `evidence: "package"` means the implementation identity of a precompiled dependency changed or its source became available or unavailable. The change may be elsewhere in that package. Partial analysis and `--effects` omit validator evidence.

Review reported changes for source compatibility and test boundary values separately. A validator edit may preserve behavior. An empty diff cannot establish equivalent behavior. Changing a generic parameter name or spelling a parameter type with a public alias may produce a difference. An interface bound is compared by its resolved interface. Private group renames preserve the expanded sets.

A successful query or diff sets `ok` to true. `checked` reports whether the current program passed the checker. When an edit breaks an import or a function body, partial analysis can still resolve declarations and free calls. Method references require a resolved receiver. An earlier error can prevent resolution of later expressions in the same body. Unknown effect sets and their deltas are `null`. Use `check` to decide whether a build is valid. Unparseable projects and invalid baselines can prevent a comparison.

## Baseline review

`panda review ../approved --project . --json` checks two locked projects with the same root package name. Supply a trusted baseline kept outside the working copy. The command reads both snapshots, checks and lints each, executes their root suites, then runs the original tests against the current implementation. It never invokes the application entry, updates lockfiles or repairs sources.

| `status` | Meaning |
| --- | --- |
| `passed` | Both verifications and a nonempty baseline replay passed. The review found no change requiring a decision. Additional tests are allowed. |
| `reviewRequired` | The replay passed and a contract, entry, host route, dependency or prior test changed, or fewer checks ran. |
| `unverified` | No baseline test was available, or the previous tests could no longer be linked or executed. |
| `failed` | A verification stage failed, or at least one baseline test failed on the current implementation. |

Only `passed` returns exit code 0 and `ok: true`. An unreadable or unlocked project or mismatched root name gives the normal input error envelope. The [review schema](../../schemas/v1/review.schema.json) distinguishes these errors from stage results. A failed check blocks the comparison. Failed verification blocks replay.

The `baseline` and `current` summaries contain stage results, diagnostics, test counts and failing cases. `replay.failures` includes the original assertion location and any property counterexample. A replay token identifies the original test and argument values. Use that test definition when reproducing a failure. A test with the same name in the current project may have changed.

- `diff` reports checked public contract and host changes. `entryContractChange` also covers a private `main`.
- `dependencyChanges` compares versions, source checksums, origins, dependency declarations and direct requirements. A checksum can change with a comment. A dependency's own suite runs only when it is the root under review.
- `testChanges` lists added, removed and changed tests and their locations. Signatures, significant tokens and resolved references identify test edits. Documentation examples are resolved against the current public API.
- `reducedChecks` records a decrease in assertion or case counts in a passing replay. Counts cannot establish that two assertions express the same rule.

Use repeated `--protect` arguments to name source declarations whose implementation matters, including private functions. Supply these arguments from the approving workflow. For example, a pricing application can protect the decision to grant a discount and the rounding rule independently of their current test inputs.

```sh
panda review ../approved --protect 'eligible?' --protect round_price --json
```

Each name is resolved in the baseline root package using the same lookup as `inspect`. Prefer fully qualified names when several modules share a short name. A missing or ambiguous selection is an error. Each `protected` entry identifies the resolved declaration. Its `changes` array includes changes to the declaration and to its reachable definitions under the same comparison as a refinement validator. An empty array means the comparison found no change. A change requires review even when every test still passes. A refactor can trigger this check. It does not establish equivalence of arbitrary implementations.

For a changed root constant of the same scalar type (`Int`, `Decimal`, `Float` or `Bool`), the review and validator reports include `constantChange` with `type`, `before` and `after`. Both values are strings to preserve numeric precision. For example, a change to a private age threshold appears as `changed eligibility.cutoff  18 -> 16`.

For repeatable fixtures, keep preconditions and expected values in the [adjacent test file](testing.md#test-files-and-discovery). Replay retains previous assertion helpers and test-only private free functions and constants from `*_test.panda`. It reports changes to private declarations there, including record defaults and methods. Candidate types, shared helpers and ordinary production code remain current. Private constants referenced directly from inline tests are also compared. A pure helper in an ordinary source file can change the result expected by an inline test.

Review can only check the supplied boundary and cases. A pass gives no guarantee about untested inputs, native behavior, performance or business rules the project did not express. Keep the baseline, review invocation and compiler under the control of the approving workflow.

## Formatting and safe repairs

`panda fmt` applies the fixed 100-column [Panda style guide](../language/style.md), two-space nesting, blank lines and LF endings. It preserves comments and checks significant tokens, literal values, logical newlines and indentation boundaries. Optional trailing separators and continuation layout can change. It parses all selected files before writing. A project edit affects only the root package.

[`panda fix`](verification.md#safe-edits) applies layout, removes proven-unused imports and removes redundant `do` markers on pure calls. It preserves comments on removed imports. The repair pass tolerates redundant markers during planning, then checks the edited program in strict mode and compares resolved references, contracts and generated Wasm (the native translation unit for native-only bindings). Any other compiler error prevents installation of the edit set. Permissions, ownership, recovery and naming decisions remain with the author.

Both commands accept `--dry-run` for a read-only preview. Successful previews exit with status 0 even when edits are pending. `--json` includes the file, SHA-256 of the original UTF-8 bytes and `replacements` with original byte ranges and replacement text. A formatter replacement covers the full file. Apply ranges from high to low. The CLI prepares the JSON report before writing. An edit path that cannot be encoded as UTF-8 produces an input error and leaves all files unchanged. The CLI verifies the source revisions and stages replacements before installation. Each file is replaced by a same-directory rename. A multi-file operation has best-effort rollback on a write failure and no crash-atomic guarantee across files.

## Storage evidence

`inspect --memory` reports static operations, including literal templates, allocation sites, retains, transfers, borrows, views, exclusive writes and possible copies. A full array overwrite may allocate without copying the old payload. Site counts describe code locations. Runtime allocation and copy totals remain `null` until measured.

`run --profile memory` keeps program output on standard output. A successful run writes one JSON object to standard error with `version`, `lastUse`, aggregate `memory` counters and a `sites` array. Each storage helper reports a location, operation (a [storage operation](../../schemas/v1/memory-profile.schema.json) or a fully qualified standard function), executions, allocations, pool hits, copied bytes, in-place writes and [heap growth](../compiler/memory-report.md#heap-footprint-and-reuse). Since 0.17, `heapBytes` is available both per site and in the aggregate. Older reports can omit it. The helper's counters exclude argument evaluation. An `array` site denotes the opening bracket of a string array. Its block is reserved before evaluating its elements. A checked write with an invalid index counts as an execution and performs no write. An early exit during argument evaluation skips the helper.

The [report sample](../../examples/0.4/report/src/batch/batch.panda) executes `readings.set!` three times and copies 32 payload bytes. The [allocation and copy benchmarks](../compiler/memory-report.md) describe the measurement boundary. A single run cannot establish a guarantee for unobserved paths.

Package publishing, interactive evaluation, symbol moves, general renaming and test coverage are outside the current command set.
