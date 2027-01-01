# Base64

This Panda package encodes a borrowed byte view and decodes into an owned byte buffer.
It works with arbitrary binary data, including NUL and invalid UTF-8. No host grants
are required.

Run `panda pkg add base64 --sdk` in the project root. This installs the [bundled source](../../docs/compiler/projects.md#bundled-sdk-packages) offline. To use a separate checkout, specify its relative path with `--path`.

```panda
use base64
use std.text

fn main()
  fails base64.Error, text.TextError
  uses Console

  let wire = try base64.encode_url("熊猫🐼".bytes())
  do print(wire)
  let data = try base64.decode_url(wire)
  do print(try text.from_utf8(data.view()))
```

The program prints `54aK54yr8J-QvA` and `熊猫🐼` on separate lines.

| Functions | Digits 62 and 63 | Padding | Bytes 0xfb, 0xff |
| --- | --- | --- | --- |
| `encode`, `decode` | `+`, `/` | Required for a partial group | `+/8=` |
| `encode_url`, `decode_url` | `-`, `_` | Forbidden | `-_8` |

All four functions accept empty input. The decoders reject whitespace, mixed
alphabets, extra or missing padding, and nonzero unused bits in the last digit.
For example, only `Zg==` is a valid standard encoding of the byte 0x66.
`Zh==` sets an unused bit.

All functions declare `fails base64.Error`. The size check comes first, followed
by the length check and then the digit and padding checks.

| Variant | Condition |
| --- | --- |
| `TooLarge` | More than 12 MiB of binary input or 16 MiB of encoded input. |
| `InvalidLength` | Standard length is not divisible by four, or URL-safe length leaves a remainder of one. |
| `InvalidDigit` | A byte other than `=` falls outside the selected alphabet. |
| `InvalidPadding` | A misplaced `=` or nonzero unused bits in the final digit. |

From the repository root, run `panda verify sdk/base64` for fixed vectors and
executable API examples. Run `python3 tools/check-base64.py --panda target/release/panda`
to compare both alphabets with Python on the embedded Wasm, Node and native
hosts. Add `--limits` to check the largest accepted sizes and the first
oversized inputs.

## Encoding a binary file

With the package installed, put this program in `src/main.panda`. It reads up to
16 MiB under the existing file grant. The Base64 output limit permits up to
12 MiB of input.

```panda
use base64
use std.fs

fn main()
  fails fs.FileError, base64.Error
  uses FileSystem.Read, Console

  let input = try do fs.read_bytes("input.bin")
  do print(try base64.encode(input.view()))
```

Run `panda run --locked --allow-read input.bin`. A file containing the three
bytes `00 ff 41` produces `AP9B`. Omitting the grant raises `fs.FileError`.
