# CSV

The `csv` package reads and writes comma-separated UTF-8 text. It has no external effects. Run `panda pkg add csv --sdk` in the project root. This installs the [bundled source](../../docs/compiler/projects.md#bundled-sdk-packages) offline. To use a separate checkout, specify its relative path with `--path`.

```panda
use csv

fn main()
  fails InputError, csv.Error
  uses Console

  let rows = try csv.parse(try do read_stdin())
  do print(rows.length())
```

| Function | Result |
| --- | --- |
| `try csv.parse(input)` | An `Array[Array[String]]` in input order. The first row is ordinary data. Rows can have different lengths. |
| `csv.error_offset(input)` | `None` for a valid document. Otherwise `Some(i)` gives the zero-based UTF-8 byte offset of the error. Validation skips field construction. |
| `try csv.encode(rows)` | A `String` with CRLF after every row. Fields containing a comma, quote, CR or LF are quoted. Quotes inside a quoted field are doubled. |

An empty document has no rows. A blank line has zero fields. A line containing `""` has one empty field. A trailing comma adds an empty field. A final line ending adds no extra row.

The reader accepts LF, CRLF and CR. Inside quotes it preserves line endings exactly. Spaces, tabs, NUL and U+FEFF are data. A quote can open a field only at its first byte. After a closing quote the reader accepts a separator, a line ending or the end of input.

Both fallible functions report `csv.Error`. The input to `parse` and the output of `encode` each have a 16 MiB UTF-8 limit. The sum of the row count and field count must fit in 65,535. Quoting and CRLF can make a valid input larger when re-encoded.

| Error | Offset in the input |
| --- | --- |
| `UnexpectedQuote` | The quote in an unquoted field |
| `UnexpectedText` | The first unexpected byte after a closing quote |
| `UnclosedQuote` | The end of the input |
| `LimitExceeded` | 16,777,216 for oversized input, checked first. Otherwise the start of the first excess row or field |

Run `panda verify sdk/csv` for unit, property and documentation tests. From a source checkout, `python3 tools/check-csv.py --panda target/release/panda` compares the embedded Wasm, Node and native hosts with Python's CSV reader and writer. The [CSV to JSON example](../../examples/csv_to_json/README.md) supports header-based objects.
