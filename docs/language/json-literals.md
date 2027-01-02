# JSON literals

**English** · [简体中文](json-literals.zh-Hans.md)

Panda 0.25.3 accepts a fixed JSON object or array directly in source. The compiler validates the document and strips whitespace outside strings. The result is an ordinary `String`. The literal requires no import and constructs no JSON object tree at runtime.

## A request body, a string and a typed value

This program prints a fixed document, encodes another document as a string and attempts to read a valid JSON array as a Panda integer array.

```panda
use std.json

const body = json {"amount": 1.2300E+02, "note": "A  B"}

fn main()
  fails json.EncodeError
  uses Console

  do print(body)
  do print(try json.encode(json {"x": 1}))
  match json.decode[Array[Int]](json [1, 1e400])
    Ok(values) -> do print(values.length())
    Err(problem) -> do print(problem.path())
```

```text
{"amount":1.2300E+02,"note":"A  B"}
"{\"x\":1}"
$[1]
```

The first line preserves the spelling of the number and the two spaces. On the second line, `json.encode` quotes the entire `String`. Pass `body` directly when the recipient expects a JSON document. The third line gives the path of the decoding failure. `1e400` is a valid JSON number outside the range of `Int`.

## Choose the check

| Input or intent | Form | What gets checked |
| --- | --- | --- |
| Fixed event, request or test data | `json {"x": 1}` or `json [true, null]` | JSON syntax and duplicate keys at compile time |
| Text received at runtime | `try json.validate(text)` | One complete JSON document at runtime |
| Fields, types and construction constraints | `try json.decode[T](text)` | The decoding contract of `T` at runtime, with a path on failure |
| Data containing program values | `try json.encode(value)` | The encoding contract of the value at runtime |
| Malformed test cases or documents whose whitespace must survive | Ordinary strings or original input | The consumer decides how to handle the text |

Use literals in constants, local bindings and defaults for `String` fields. Assigning `json [1, 2]` to `Array[Int]` is a type error. The literal admits no variables, function calls or interpolation. Both occurrences of `id` in `json {"id": "id"}` are fixed text.

## Spelling and layout

- Write one space between `json` and the opening delimiter on the same line. The root must be an object or array. Nested values may use any JSON type. Both `json {}` and `json []` are valid. Line breaks are allowed after the opening delimiter.
- `json` remains available as an identifier. `json.decode[T](text)` is a module call. `json[Int](4)` can call a generic function named `json`. An array literal needs the space, so `json[1]` does not start a literal. The parser accepts `json{}` and `panda fmt` inserts a space.
- Use double quotes and JSON escapes inside the literal. The compiler rejects unquoted keys, comments, trailing commas, leading zeroes and unpaired UTF-16 surrogates. `panda fmt` may wrap at members and elements. It preserves string contents, escapes, member order and number spelling.

## Duplicate keys and equality

Keys in one object must be distinct after decoding. `json {"a": 1, "\u0061": 2}` produces `E0100 invalid JSON literal` at compile time. The diagnostic supplies a source range. It currently has no separate duplicate-key reason or JSON path.

Equality follows the rules for `String`. The literals `json [ 1 ]` and `json [1]` are equal. The pairs `json [1]` and `json [1.0]`, or `json ["a"]` and `json ["\u0061"]`, are unequal. Changing member order changes the result too. To compare business values, decode the documents and compare the relevant fields.

## Implementation limits

The source from the opening delimiter through the closing delimiter can occupy up to 16 MiB, including internal whitespace. A literal can contain up to 65,536 values including the root. Keys do not count. The root has depth zero and the maximum value depth is 64. The compiler rejects literals beyond these limits.

See the [window event tests](../../sdk/gui/src/events_test.panda) for a fixed event used in an application decision and [programs and JSON](programs.md#json) for validation, encoding and decoding.
