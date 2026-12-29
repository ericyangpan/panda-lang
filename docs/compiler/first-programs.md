# Panda 0.5 · First useful programs

**Implementation brief.** Deliver a UTF-8 command-line tool using Panda source, standard input and an explicit entry point. The [explicit entry rule](../language/programs.md#entry-and-scripts) is accepted. I/O names and host reporting details are working defaults. [0.4](projects.md) supports integer printing and top-level scripts. Its checker accepts an ordinary function named `main` without invoking it.

## First milestone of the continuous task

Follow the [continuous task through 1.0](../implementation-1.0.md). Complete the [0.5 gate](../roadmap.md#05--text-and-standard-input), including the acceptance matrix and shared checks. Then continue directly to the [0.6 migration](../roadmap.md#06--source-contracts-and-modules) in a separate set of commits.

## Reference program

Create a locked example package under `examples/0.5/log_check/`. Place this program in `src/main.pnd`. Keep a pure predicate separate so package verification actually exercises the program's logic. A 0.5 fixture can use the existing Boolean test runner until the [0.6 migration](../tooling/testing.md#test-entry-contract).

```panda
fn has_error?(text: String) -> Bool
  text.contains?("ERROR")

fn main()
  uses Console

  match do read_stdin()
    Ok(text) ->
      if has_error?(text)
        do print("发现错误")
      else
        do print("正常")
    Err(_) -> do print("输入错误")

fn test_detects_error() -> Bool
  has_error?("ERROR")

fn test_accepts_info() -> Bool
  if has_error?("INFO")
    false
  else
    true
```

The example deliberately uses 0.4 positional calls and explicit Boolean results. Migrate the fixture once with the rest of the repository in 0.6. The input decision belongs in Panda code. Hosts only implement generic I/O.

## Implementation order

1. **Text values.** Lex valid UTF-8 string literals and escapes for quotes, backslashes, LF, CR, tab and NUL. Reject malformed escapes or unterminated literals with original source byte ranges. Support immutable `String` arguments, local values, results, content equality and `print`. Preserve `print(Int)`. Use exact content without implicit normalization. Exercise empty, embedded NUL, Chinese and non-BMP text. Reject `String.length()`. Defer [explicit text views](../language/types.md#collections-and-text) to the collection milestone.
2. **Entry selection.** Invoke one zero-argument `main` returning `Unit` exactly once for a standalone file or root `src/main.pnd`. Apply normal `uses` checks. Accept declared `fails` and `uses`. Preserve a failure escaping `main` through the host boundary. Reject missing or duplicate executable entries, unsupported signatures and all top-level execution, including in standalone files. Libraries need no entry. Neither imported packages nor the test runner may execute an application entry.
3. **Input and search.** Read standard input to EOF with `read_stdin() -> String`, `fails InputError` and `uses Console`. Empty input succeeds. Return a typed failure on invalid UTF-8 or a read error. Define pure case-sensitive substring search `contains?`. Check byte ranges, capacity, lifetime and overflow before moving data across each host boundary. Preserve embedded NUL. Specify any input limit and test its boundary.
4. **Tooling and integration.** Cover the parser, checker, checked IR, direct Wasm emitter, Wasmi runner, independent Node host and native Rust emitter. Keep `check`, `lint`, formatting, source locations, JSON schemas and diagnostics consistent. Update the example index, CLI documentation and runnable tests. Keep `panda verify` read-only on project inputs.

## Entry migration

- Update the 0.4 root `src/main.pnd` template, all runnable examples and embedded programs in tests, docs and tools in the same milestone. Keep their behavior, call labels and Boolean test signatures until the subsequent syntax migration. Do not add a permanent implicit entry or a compatibility flag.
- Compile a standalone file and a package that each print one line from `main`. With the same sources, test discovery and execution must produce no application output. Verify that an imported package with an entry never starts. Keep library checking and tests usable without `main`.
- Compare a handled input failure with a failure propagated under `fails InputError`. Exercise both across hosts. For the latter expect nonzero CLI status, no success output and an identifiable declared failure distinct from a trap. Removing `fails` must give a propagation diagnostic before execution.

Use this separate 0.5 entry fixture for the escaping case. A valid UTF-8 input without a trailing newline must echo with one final LF. For the byte `ff` the read must fail before `print` runs.

```panda
fn main()
  fails InputError
  uses Console

  text = try do read_stdin()
  do print(text)
```

In 0.6 the binding becomes `let text = try do read_stdin()`. Keep the host behavior unchanged.

## Acceptance matrix

Build once per target. Use the same test inputs for both Wasm hosts and the native executable. Compare stdout byte for byte including the final LF. All handled cases below exit successfully. Distinguish a refused input from a runtime trap in a separate injected read-failure test.

| Input bytes or text | Expected line | Check |
| --- | --- | --- |
| `INFO 熊猫🐼` | 正常 | Multibyte UTF-8 |
| `前缀 ERROR 后缀` | 发现错误 | Interior match |
| `error` | 正常 | Case sensitivity |
| Empty input | 正常 | EOF is a successful empty string |
| `00 45 52 52 4f 52` in hex | 发现错误 | NUL cannot truncate a string |
| `ff` in hex | 输入错误 | Invalid UTF-8 follows the failure arm |

Negative fixtures must cover missing `do`, missing `uses Console`, an undeclared escaping failure, invalid escapes, entry conflicts and a mismatched argument. Check both human diagnostics and JSON code, kind and source span. Retain earlier integer and ownership regressions. Rejecting a valid program on one target, hardcoded sample output, skipped required checks and silently falling back to another backend do not satisfy this milestone.

## Reproduction

Run the [shared release checks](../roadmap.md#shared-release-checks) first. Then run the following from the repository root with the newly built CLI on PATH. These are **target commands** for the new example. Use the platform's executable suffix as needed.

```sh
panda verify examples/0.5/log_check --json
panda build examples/0.5/log_check --locked --target wasm -o target/log_check.wasm
panda build examples/0.5/log_check --locked --target native -o target/log_check
printf '前缀 ERROR 后缀\n' | panda run examples/0.5/log_check --locked
printf '前缀 ERROR 后缀\n' | node tools/run-wasm.mjs target/log_check.wasm
printf '前缀 ERROR 后缀\n' | ./target/log_check
```

Automate the full matrix, including raw invalid bytes. Run a fresh `panda init` project through `verify`, `run --locked` and both builds. The completion report identifies the tested revision, working examples, commands, results by host, remaining failures and limitations. Proceed to [0.6](../roadmap.md#06--source-contracts-and-modules) after the 0.5 gate passes.
