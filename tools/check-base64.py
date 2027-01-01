"""Compare both Base64 alphabets with Python's codecs on all three hosts."""

import argparse
import base64
import binascii
import json
import random
import sys

sys.dont_write_bytecode = True
from sdk_cases import build


PROGRAM = """use base64
use std.io
use std.json
use std.text

fn unpack(_ bytes: View[Byte]) -> Array[Int]
  mut values: Array[Int] = []
  for byte in bytes
    values.append!(byte)
  take values

fn main()
  fails InputError, Bounds, Overflow, base64.Error, json.DecodeError, json.EncodeError
  uses Console

  loop
    match try do io.read_line()
      None -> break
      Some(line) ->
        if text.starts_with?(line, "[")
          let values = try json.decode[Array[Int]](line)
          mut data = try Buffer[Byte](values.length(), 0)
          mut cursor = 0
          for byte in values
            try data.set!(cursor, byte)
            try cursor += 1
          do print(try base64.encode(data.view()))
          do print(try base64.encode_url(data.view()))
        else
          let encoded = try json.decode[String](line)
          match base64.decode(encoded)
            Ok(data) -> do print(try json.encode(unpack(data.view())))
            Err(_) -> do print("invalid")
          match base64.decode_url(encoded)
            Ok(data) -> do print(try json.encode(unpack(data.view())))
            Err(_) -> do print("invalid")
"""


LIMITS = """use base64
use base64.Error

fn main()
  fails Bounds, Error
  uses Console

  let bytes = Buffer[Byte](12582913, 255)
  match base64.encode(bytes.view())
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
  match base64.encode_url(bytes.view())
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
  let oversized = "OVER_LIMIT"
  match base64.decode(oversized)
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
  match base64.decode_url(oversized)
    Ok(_) -> do print(false)
    Err(error) -> do print(error == TooLarge)
  let standard = try base64.encode(try bytes.view(0..12582912))
  do print(standard.bytes().length())
  let decoded = try base64.decode(standard)
  do print(decoded.length())
  do print(decoded.get(12582911).value_or(-1))
  let url = try base64.encode_url(try bytes.view(0..12582912))
  do print(url.bytes().length())
  let restored = try base64.decode_url(url)
  do print(restored.length())
  do print(restored.get(12582911).value_or(-1))
"""


def encode(data, url):
    if url:
        return base64.urlsafe_b64encode(data).rstrip(b"=")
    return base64.b64encode(data)


def decode(encoded, url):
    # Python accepts nonzero residual bits. A canonical encoding is unique.
    wire = encoded.encode()
    padded = wire + b"=" * (-len(wire) % 4) if url else wire
    try:
        data = base64.b64decode(padded, altchars=b"-_" if url else None, validate=True)
    except binascii.Error:
        return b"invalid"
    if encode(data, url) != wire:
        return b"invalid"
    return json.dumps(list(data), separators=(",", ":")).encode()


def samples():
    rng = random.Random(1729)
    yield bytes(range(256))
    for byte in range(256):
        yield bytes([byte])
    for size in [*range(97), 127, 128, 129, 1023, 1024, 1025, 4096]:
        yield rng.randbytes(size)


def encoded_samples():
    for data in samples():
        for url in (False, True):
            yield encode(data, url).decode()
    for ch in "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/-_=":
        for suffix in ("", "=="):
            yield "A" + ch + suffix
        for suffix in ("", "="):
            yield "AA" + ch + suffix
    for token in ["A", "AA==", "AAA=", "AAAA", "+/8=", "-_8", "====", "A===", "AA======"]:
        for i in range(len(token) + 1):
            for ch in ["=", " ", "\r", "\n", "\t", "\0", "猫", "－", "_", "/"]:
                yield token[:i] + ch + token[i:]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--limits", action="store_true", help="include 12 MiB and 16 MiB boundaries")
    args = parser.parse_args()
    raw = list(samples())
    encoded = sorted(set(encoded_samples()))
    with build(args.panda, "base64", PROGRAM) as check:
        source = b"".join(json.dumps(list(data)).encode() + b"\n" for data in raw)
        expected = b"".join(encode(data, url) + b"\n" for data in raw for url in (False, True))
        check(source, expected, label="encode")
        source = b"".join(json.dumps(text).encode() + b"\n" for text in encoded)
        expected = b"".join(decode(text, url) + b"\n" for text in encoded for url in (False, True))
        check(source, expected, label="decode")
    print(f"Base64: {len(raw)} byte sequences and {len(encoded)} strings per alphabet per host")
    if args.limits:
        # A literal can exceed the 16 MiB input limit of the console and text builders.
        program = LIMITS.replace("OVER_LIMIT", "A" * (16 * 1024**2 + 1))
        with build(args.panda, "base64", program) as check:
            expected = b"true\n" * 4 + b"16777216\n12582912\n255\n" * 2
            check(b"", expected, label="limits", timeout=600)
        print("Base64 size limits passed on embedded Wasm, Node and native")


if __name__ == "__main__":
    main()
