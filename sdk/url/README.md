# URL components and queries

The `url` package encodes UTF-8 text and handles ordered query parameters. It does no I/O. Run `panda pkg add url --sdk` in the project root. This installs the [bundled source](../../docs/compiler/projects.md#bundled-sdk-packages) offline. To use a separate checkout, specify its relative path with `--path`.

```panda
use url

fn main()
  fails url.Error
  uses Console

  let parameters = try url.parse_query("tag=猫&flag&tag=&q=a+b")
  do print(try url.build_query(parameters))
```

Output is `tag=%E7%8C%AB&flag&tag=&q=a%2Bb`.

| Function | Contract |
| --- | --- |
| `encode_component(input)` | Leave ASCII letters, digits and `-._~` unchanged. Escape every other UTF-8 byte as uppercase `%HH`. |
| `decode_component(input)` | Decode exactly once. Accept either hex case, preserve unescaped characters, and validate the decoded UTF-8. |
| `parse_query(query)` | Supply the query between `?` and `#`, excluding both markers. Split on `&` and the first `=` in each field before decoding. Skip empty fields and return an `Array[url.Parameter]` in input order, including repeated keys. |
| `build_query(parameters)` | Encode keys and values separately. Join fields with `&` and omit the initial `?`. |

A literal `+` always means plus. Spaces encode as `%20`. Embedded NUL bytes round-trip as `%00`. The codec preserves Unicode normalization. In `url.Parameter(key: "q", value: None)` the key has no equals sign. Use `Some("")` for `q=`. Even `=` is a valid field with an empty key and an empty value.

All four functions declare `fails url.Error`. A malformed percent escape yields `InvalidEscape`. Invalid decoded UTF-8 yields `InvalidUtf8`. Building a bare empty key yields `EmptyParameter`. Inputs and outputs are limited to 16 MiB of UTF-8 and queries to 65,535 parameters. Exceeding a limit yields `TooLarge`.

Run `panda verify sdk/url` from the compiler repository. Compare all three hosts with Python by running `python3 tools/check-url.py --panda target/release/panda --limits`.
