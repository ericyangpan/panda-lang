# Panda 0.5 · First useful programs

[Log checker](../../examples/0.5/log_check/src/main.panda) · [Console tests](../../tests/console.rs) · [Entry tests](../../tests/entry.rs) · [Acceptance matrix](#acceptance-matrix)

Applications and single-file scripts declare `fn main()`. The entry is private, takes no arguments and returns `Unit` on success. Its `fails` and `uses` clauses work like those of any other function. A library can omit the entry. An executable requires exactly one. The application entry lives in the root `src/` module. New projects place it in `src/main.panda`. Running a package starts only its own entry. Neither imports nor the test runner invoke an entry.

## Reference program

The log checker reads standard input to EOF and distinguishes a case-sensitive substring match, an ordinary line and an input failure. Its tests exercise the predicate without console access.

```panda
fn has_error?(_ text: String)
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

fn test_detects_error()
  assert(has_error?("ERROR"))

fn test_accepts_info()
  if has_error?("INFO")
    assert(false)
  else
    assert(true)
```

## Text and console operations

- `String` is immutable UTF-8. Equality compares exact content. `contains?` is a pure case-sensitive search. The empty needle matches any string. No implicit normalization or counting unit is applied. `String.length()` is unsupported.
- Double-quoted literals accept `\"`, `\\`, `\n`, `\r`, `\t` and `\0`. A hash inside quotes belongs to the text. Source locations use the original byte offsets, including escape sequences.
- `do print(value)` accepts `Int`, `Float`, `Decimal`, `Bool` and `String`. It evaluates the argument once and writes a final LF. For example, `do print("Panda".contains?("and"))` prints `true`. A false predicate prints `false`. `do read_stdin()` reads up to 16 MiB of input per call. Empty input succeeds. A read error, invalid UTF-8 or exceeding the limit returns `InputError`. The limit applies to bytes, including any BOM. The reader may consume one extra byte to detect overflow. Both operations require `uses Console`.
- [Line input](../language/standard-library.md#line-input) uses the same stream. `panda.stdin_line_size() -> i32` buffers one validated line for `panda.stdin_copy`, returns −1 on failure or −2 at end of input. The embedded host can buffer successive lines within one invocation.
- Wasm imports only operations used by the checked functions. `panda.print(i64)` handles integers. `panda.print_text(i32, i32)` receives a byte address and length in exported memory. Boolean output uses this same import with the static string `"true"` or `"false"`. `panda.stdin_size() -> i32` stages the validated bytes and returns their length or −1 on failure. The program allocates space and calls `panda.stdin_copy(i32, i32)` once with the matching length. The host checks the destination range. No pointers survive the call.
- String literals use static storage. Dynamic strings share the reference-counted allocator with collections. The allocator counts full eight-byte words while the string records its exact byte length. The native backend uses static literals and shared immutable text.
- Wasm exports `_start` with no parameters. Infallible entries have no result. A fallible entry returns an `i32` tag, with zero for success. The `panda.failures` custom section maps declared error tags to names. A declared failure yields nonzero exit status and `main failed: <name>` on stderr. Previously emitted stdout is preserved. The host reports traps separately.

## Entry migration

Move all top-level execution into `fn main()`. Declare required effects and any failures that may escape. Missing and invalid entries use `E0205`. Testing, checking and documenting a library remain available without an entry. The [0.6 migration](../roadmap.md#06--source-contracts-and-modules) changes the module boundary and test syntax.

The following entry propagates read failures. A valid UTF-8 input without a trailing newline echoes with one final LF. For the byte `ff` the read fails before `print` runs.

```panda
fn main()
  fails InputError
  uses Console

  let text = try do read_stdin()
  do print(text)
```

The 0.6 syntax requires `let` for the immutable input binding.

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

Run the [shared release checks](../roadmap.md#shared-release-checks) first. Then run the following from the repository root with the newly built CLI on PATH. Use the platform's executable suffix as needed.

```sh
panda verify examples/0.5/log_check --json
panda build examples/0.5/log_check --locked --target wasm -o target/log_check.wasm
panda build examples/0.5/log_check --locked --target native -o target/log_check
printf '前缀 ERROR 后缀\n' | panda run examples/0.5/log_check --locked
printf '前缀 ERROR 后缀\n' | node tools/run-wasm.mjs target/log_check.wasm
printf '前缀 ERROR 后缀\n' | ./target/log_check
```

Run `cargo test --locked --test console --test entry --test text` for the cross-host matrix, including invalid bytes, the size boundary, injected read failure and failure atomicity.
