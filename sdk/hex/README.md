# Hexadecimal bytes

Add the `hex` package with `panda pkg add hex --path ../sdk/hex` from an application beside the SDK directory. Adjust the relative path for other layouts.

```panda
use hex

fn main()
  fails hex.Error
  uses Console

  let raw = try hex.decode("00aBff")
  do print(try hex.encode(raw.view()))
```

This prints `00abff`. Both operations are pure and accept empty input.

| Function | Contract |
| --- | --- |
| `hex.encode(_ bytes: View[Byte]) -> String` | Two lowercase ASCII digits per byte. Accepts up to 8 MiB of raw bytes, including slices and arbitrary binary data. |
| `hex.decode(_ encoded: String) -> Buffer[Byte]` | One owned byte per pair of ASCII hex digits. Accepts either case and up to 16 MiB of UTF-8 input. |

Both functions declare `fails hex.Error`. Oversized input fails with `TooLarge` first. Decoding then rejects odd byte counts with `InvalidLength` and other malformed input with `InvalidDigit`. Prefixes, whitespace and separators are invalid. Use `text.from_utf8(raw.view())` from `std.text` to check and convert decoded UTF-8.

From the repository root, run `panda verify sdk/hex` for the package tests and executable examples. Run `python3 tools/check-hex.py --panda target/release/panda --limits` to compare the public package against Python on the embedded Wasm, Node and native hosts. Omit `--limits` for small inputs only.
