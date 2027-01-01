"""Compare the public hex codec with Python on all three Panda hosts."""

import argparse
import binascii
import random
import sys

sys.dont_write_bytecode = True
from sdk_cases import build


PROGRAM = """use hex
use hex.Error
use std.io

fn main()
  fails InputError, Error
  uses Console

  loop
    match try do io.read_line()
      None -> break
      Some(line) ->
        do print(try hex.encode(line.bytes()))
        match hex.decode(line)
          Ok(bytes) ->
            do print(try hex.encode(bytes.view()))
            for byte in bytes
              do print(byte)
          Err(error) ->
            match error
              InvalidLength -> do print("InvalidLength")
              InvalidDigit -> do print("InvalidDigit")
              TooLarge -> do print("TooLarge")
"""


LIMITS = """use hex
use hex.Error
use std.text

fn main()
  fails Error, text.TextError
  uses Console

  let bytes = Buffer[Byte](8388608, 171)
  let encoded = try hex.encode(bytes.view())
  do print(encoded == try text.repeat("ab", times: 8388608))
  let decoded = try hex.decode(encoded)
  do print(decoded.length())
  do print(decoded.get(0).value_or(-1))
  do print(decoded.get(8388607).value_or(-1))
  let oversized = Buffer[Byte](8388609, 0)
  match hex.encode(oversized.view())
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
  match hex.decode("OVERSIZE")
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
"""


def cases():
    yield from ["", "0", "ABC", "+1", "0x00", " 1", "0 ", "0\t", "00\x00A", "🐼", "Ａ０", "é"]
    # Check each ASCII byte in both nibbles. LF and CR delimit lines.
    for value in range(128):
        if value not in (10, 13):
            yield chr(value) + "7"
            yield "B" + chr(value)
    yield bytes(range(256)).hex().upper()
    rng = random.Random(1729)
    for size in [1, 2, 3, 31, 64, 255, 4097]:
        encoded = rng.randbytes(size).hex()
        mixed = "".join(rng.choice([c, c.upper()]) for c in encoded)
        yield mixed
        yield mixed[:-1]
        yield mixed[:-1] + "!"


def expected(line):
    data = line.encode()
    yield data.hex()
    if len(data) % 2:
        yield "InvalidLength"
        return
    try:
        decoded = binascii.unhexlify(data)
    except binascii.Error:
        yield "InvalidDigit"
        return
    yield decoded.hex()
    yield from map(str, decoded)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--limits", action="store_true", help="also run 8 and 16 MiB boundary cases")
    args = parser.parse_args()
    lines = list(cases())
    data = "".join(line + "\n" for line in lines).encode()
    output = "".join(row + "\n" for line in lines for row in expected(line)).encode()
    with build(args.panda, "hex", PROGRAM) as check:
        check(data, output)
    print(f"{len(lines)} hex cases passed on embedded Wasm, Node and native")
    if args.limits:
        # stdin and the text builders cap output at 16 MiB. A literal can be larger.
        program = LIMITS.replace("OVERSIZE", "🐼" * (1 << 22) + "0")
        with build(args.panda, "hex", program) as check:
            check(b"", b"true\n8388608\n171\n171\ntrue\ntrue\n", label="limits", timeout=600)
        print("Exact and oversized inputs passed on all three hosts")


if __name__ == "__main__":
    main()
