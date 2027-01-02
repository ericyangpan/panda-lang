# Panda style guide

**Accepted style for Panda 1.0.** The compiler enforces the syntax rules below. `panda fmt` applies the standard layout. `panda lint` treats naming violations as errors. Authors choose how to group declarations.

[Countdown](../../examples/0.1/countdown.panda) prints 3, 2 and 1. The two contract lines describe a possible arithmetic failure and permission to write to the console.

```panda
fn countdown()
  fails Overflow
  uses Console

  mut remaining = 3
  while remaining > 0
    do print(remaining)
    try remaining -= 1

fn main()
  uses Console

  match do countdown()
    Ok(_) -> ()
    Err(_) -> do print(-1)
```

## Style and documentation

The standard layout uses **100 display columns** and two spaces per indentation level. `panda fmt` applies one style for every project. There is no width flag or per-project formatting configuration.

`#` is ordinary commentary. `##` attaches API documentation to a declaration. Extract human documentation, machine-readable information and executable examples from the same source. There is no separate agent-comment syntax. Declarations follow the [label and predicate rules](core.md#signatures-and-calls) and [directory module model](namespaces.md). Scripts and applications have an [explicit entry](programs.md#entry-and-scripts). Place executable statements inside functions. The rules below describe 1.0.

## Syntax rules

- Write UTF-8 source in files with portable ASCII names and the lowercase extension `.panda`. This is the only Panda source extension. LF and CRLF are accepted. Use spaces in code. A `#` starts a comment that runs to the end of the line.
- Start top-level code in column one. Indent a block, keep siblings at the same depth and dedent to an enclosing level. Align `else` with its `if`, `for` or `while`. Blank lines and comment-only lines do not open or close blocks.
- A logical newline ends a statement or header. Inside parentheses and square brackets, after a comma, `and` or `or`, a physical newline continues the expression. A continuation does not open a block. A `match` arm can put its expression after `->` or start an indented block on the next line.
- Put each optional contract clause on its own line at body depth, in the order `fails`, `uses`, `forbids`. Separate members with commas. In a result type, separate error alternatives with `|`, as in `Result[Int, Bounds | Overflow]`.
- Write `*` as one comma-separated item in the declaration before the first required label. Keep it at the same indentation as the parameters on a wrapped list. Put spaces around `=` in a default. Preserve argument labels and declaration order.
- Always include call parentheses. Compare the field `rect.width` with the method `rect.area()`. Write `mut` and `take` on both parameters and corresponding arguments. Use `do` for an effectful call and `try do` to propagate its failure.

See [function contracts](../compiler/contracts.md) and [ownership](../compiler/ownership.md) for the checks behind these forms.

## Standard layout

Indent **two spaces per level**. The parser accepts other consistent widths. Use LF, end a nonempty file with a newline and remove trailing whitespace. Leave at most one blank line between groups and none at file boundaries.

| Position | Layout | Examples |
| --- | --- | --- |
| Comma or type colon | One space after, none before | `fn add(x: Int, y: Int) -> Int` |
| Assignment, binary operator or arrow | One space on either side, with no column padding | `n = try (x + y)`, `Err(_) -> -1` |
| Unary minus | Attach to the operand | `x - -1` |
| Call, grouping or brackets | No padding inside delimiters. Attach call and type arguments to the name | `show(n)`, `try (x * x)`, `Array[Int]`, `[1, 2]` |
| Member, receiver or range | Keep adjacent parts together | `@width`, `data.view(1..3)`, `use math.square` |
| End-of-line comment | Two spaces before the comment | `limit = 3  # retries` |

### Wrapping

Keep a call or list on one line when it fits. For a long parameter or argument list, place one item per line, indent by two spaces, include a trailing comma and align the closing delimiter with the original statement. Short nested expressions stay together. The formatter measures display width, including wide characters.

```panda
  try do window_driver.open(
    title: window.title,
    host: content.host,
    width: window.width,
    height: window.height,
    min_width: window.min_width,
    min_height: window.min_height,
  )
```

Long ordinary string literals can use a backslash between quoted segments. Place it at the end of the physical line. The next line must start with a quoted segment after any indentation. The compiler joins the segments without inserting a newline or space. Write any desired spaces inside the quotes. The formatter keeps escape sequences and grapheme clusters together.

```panda
  let message = "This space belongs to the text " \
    "and the indentation belongs to the source."
```

[JSON literals](programs.md#json-literals) wrap at array elements and object members. The formatter preserves the text of comments and indivisible tokens such as a long identifier or one JSON string value. These can exceed the layout width. A logical line can contain up to 256 Panda tokens across all nested lists. Optional trailing commas do not count toward the limit.

## Naming conventions

Identifiers are case-sensitive. Compare them in Unicode NFC, including imported symbols and names passed to `inspect`. For example, `café` and `cafe` followed by U+0301 refer to the same name. Declaring both in one scope is a duplicate. Formatting preserves the original spelling and diagnostic byte ranges refer to the original UTF-8 bytes.

A name starts with `_` or a Unicode `XID_Start` character and continues with `XID_Continue` characters. Unicode `Default_Ignorable_Code_Point` characters, including join controls and variation selectors, are forbidden in identifiers. Comments may contain them. Use the casing below where the writing system has case. Names such as `温度` are valid. A lone `_` ignores a pattern binding. In a [parameter list](core.md#signatures-and-calls), a standalone `*` separates ordinary parameters from parameters that require labels. Format it as a list item at the same indentation as its neighbors. A pipeline uses `$`.

| Kind | Convention | Examples |
| --- | --- | --- |
| Package, module and source file stem | ASCII `snake_case` | `sensor_tools`, `src/raw_data.panda` |
| Type, enum variant and effect alias | `UpperCamelCase` | `ReadingError`, `NegativeReading`, `Report` |
| Function, method, field, parameter and local | `snake_case` | `first_positive`, `after_debit`, `raw_value` |
| Predicate | A question ending in `?` | `rect.square?()` |
| Method with a writable receiver | A verb ending in `!` | `rect.scale!(factor: 2)` |
| Test entry | `test_` followed by the behavior | `test_rollback` |

[Package and module names](../compiler/projects.md#package-and-application-names) and all source filenames must be portable ASCII. Parent directories and application names may contain Unicode. For example, `气象站/src/temperature.panda` may define the type `温度` and the function `读数`. A non-ASCII source filename is an input error. A standalone file named `ReadData.panda` can be checked, but lint requires a name such as `read_data.panda`.

[Lint](../tooling/agent-interface.md#lint-errors) allows one leading underscore and checks the stem before a function or method suffix. The stem must contain a name after removing the leading underscore and suffix. In `snake_case`, use lowercase letters where applicable and a single underscore between words. Uppercase and Unicode titlecase letters such as `ǅ` are invalid. In `UpperCamelCase`, the first character after an optional underscore must be an uppercase, titlecase or uncased identifier start. For example, `_温度` and `ǅata` are valid and `_1bad` is invalid. Omit word separators. Lint checks the initial case and separators. It cannot infer every word boundary.

The suffixes affect the function contract. The `?` suffix declares `Bool` success. Omit the return annotation on a predicate. A method needs `!` to write its receiver. A free function that updates an argument uses `mut`, as in `swap(mut x, mut y)`. The [test runner](../compiler/projects.md#tests-and-documentation) discovers free functions by the `test_` prefix. Keep them in a [sibling test file](../tooling/testing.md#test-files-and-discovery) such as `events_test.panda`.

## Organization conventions

These are authoring recommendations. Both `fn ready() => ()` and an indented body are valid. Prefer `=>` for a short expression without a separate contract clause or body comment. The formatter preserves the chosen body form and an explicit `-> Unit`. A predicate already declares `Bool` through `?`, so an extra `-> Bool` is a syntax error.

- Group `use` lines at the top, one import per line. Keep a type and its `extend` block together. Place the program entry in `src/main.panda` for packages. No executable statements are allowed at module scope.
- Leave one blank line between top-level declarations, between methods and after the last contract clause. With no clauses, begin the body directly below the signature. Omit `-> Unit` when the success type is `Unit`.
- Keep short arms on one line. Use an indented block for several steps or a nested `match`. For a long expression, name an intermediate value or extract a helper. Preserve evaluation order and each `try` boundary.
- Start comment text with a space after `#`. Indent a standalone comment with the code it describes. Explain a constraint or unit that the names alone cannot express.

## Checking a file or project

[`panda lint`](../tooling/verification.md#command-responsibilities) checks layout by comparing source with `fmt` output. Use `fmt` for layout alone. Removing a proven-unused import belongs to `fix`, even when the import occupies a whole line.

Run these commands from the repository root.

```sh
panda lint examples/0.1/countdown.panda
panda fmt --dry-run examples/0.4/report
panda check examples/0.4/report --locked
panda lint examples/0.4/report --locked
```

`panda fmt --dry-run` reports pending edits without writing. Omit `--dry-run` to apply them. The [formatter](../tooling/agent-interface.md#formatting-and-safe-repairs) preserves significant line breaks, literal values, comments and single blank lines between groups. Run `panda check` separately to verify the program.
