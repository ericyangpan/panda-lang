"""Compare Panda CSV values and bytes with Python csv on all three hosts."""

import argparse
import csv
import io
from itertools import product
import json
import random
import re
import sys

sys.dont_write_bytecode = True
from sdk_cases import build


PROGRAM = r'''use csv
use std.io
use std.json
use std.text

type Request
  pub init
  pub input: String
  pub rows: Array[Array[String]]

extend type Request as json.Decodable
  derive

fn limits()
  fails csv.Error, text.TextError
  uses Console

  let wide = try text.repeat(",", times: 65533)
  do print((try csv.parse(wide)).first().value_or([]).length())
  let excess = try text.concat(wide, ",")
  do print(csv.error_offset(excess).value_or(-1))
  do print(csv.parse(excess).err?())
  let blank: Array[String] = []
  do print((try csv.encode(Array(65535, blank))).bytes().length())
  do print(csv.encode(Array(65536, blank)).err?())
  let whole = try text.repeat("x", times: 16777214)
  do print((try csv.encode([[whole]])).bytes().length())
  do print(csv.encode([[whole, ""]]).err?())
  let quoted = try text.repeat("\"", times: 8388607)
  do print(csv.encode([[quoted]]).err?())

fn main()
  fails InputError, csv.Error, text.TextError, json.DecodeError, json.EncodeError
  uses Console

  loop
    match try do io.read_line()
      None -> break
      Some(line) ->
        if line == "limits"
          try do limits()
          continue
        let request = try json.decode[Request](line)
        match csv.parse(request.input)
          Ok(rows) -> do print(try json.encode(rows))
          Err(_) -> do print("rejected")
        do print(csv.error_offset(request.input).value_or(-1))
        do print(try json.encode(try csv.encode(request.rows)))
'''


def encode(rows, quoting=csv.QUOTE_MINIMAL):
    out = io.StringIO(newline="")
    # Python 3.9 treats NUL as an escape in the writer and refuses it
    # in the reader. Substitute an ordinary character in the reference
    # codec only, and compare the original UTF-8 bytes on each host.
    csv.writer(out, quoting=quoting).writerows(
        [cell.replace("\0", "\ue000") for cell in row] for row in rows
    )
    return out.getvalue().replace("\ue000", "\0")


def samples(smoke):
    yield from (
        "", "\n", "\r", "\r\n", "\n\n", ",", '""', '"",', '"a"",b",x',
        'a,b\r\n"x\r\ny",12\n,,\r\n', 'a\r,\n\r', " x , y ", "\ufeffa,b\n",
        "\x00,🐼\r\n", '"\r","\n","\r\n"', '"""","",,,\n',
        "x" * 32768, '"' + '""' * 8000 + '"',
    )
    rng = random.Random(1729)
    alphabet = ["", " ", ",", "\t", '"', "a", "\r", "\n", "\r\n", "\x00",
                "e\u0301", "é", "🐼", "中", "0", "1", "\ufeff", "\\"]
    for _ in range(32 if smoke else 512):
        rows = [
            ["".join(rng.choices(alphabet, k=rng.randrange(12))) for _ in range(rng.randrange(8))]
            for _ in range(rng.randrange(1, 10))
        ]
        yield encode(rows, rng.choice([csv.QUOTE_MINIMAL, csv.QUOTE_ALL]))


def short_cases():
    # A finite grammar distinguishes a complete document, a prefix that can
    # be completed, and the byte that first makes completion impossible.
    field = r'(?:[^",\r\n]*|"(?:[^"]|"")*")'
    previous = rf'(?:{field}[,\r\n])*'
    complete = re.compile(previous + field)
    prefix = re.compile(previous + rf'(?:{field}|"(?:[^"]|"")*)')
    for length in range(6):
        for chars in product('a,"\r\n', repeat=length):
            source = "".join(chars)
            if complete.fullmatch(source):
                yield source, -1
            else:
                yield source, next((i for i in range(length)
                                    if not prefix.fullmatch(source[:i + 1])), length)


def wire(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--smoke", action="store_true", help="short corpus without size limits")
    args = parser.parse_args()
    inputs, outputs = [], []
    valid = 0
    cases = [(source, -1) for source in samples(args.smoke)]
    if not args.smoke:
        cases.extend(short_cases())
    # Panda rejects a bare quote even where Python accepts it as a literal.
    for prefix in ("", "a,", "🐼,", '"a\nb",', "a,b\r\n", "x\r", "\n\n"):
        for before, rest in (("a", '"b'), ('"é"', " "), ('"a""b', ""), ('"', ""), ('""', "x")):
            cases.append((prefix + before + rest, len((prefix + before).encode())))

    for source, offset in cases:
        if offset >= 0:
            inputs.append(wire({"input": source, "rows": []}))
            outputs.extend(("rejected", str(offset), '""'))
            continue
        valid += 1
        if "\ue000" in source:
            raise ValueError("reference sentinel in corpus")
        reader = csv.reader(io.StringIO(source.replace("\0", "\ue000"), newline=""), strict=True)
        rows = [[cell.replace("\ue000", "\0") for cell in row] for row in reader]
        inputs.append(wire({"input": source, "rows": rows}))
        outputs.extend((wire(rows), "-1", wire(encode(rows))))

    with build(args.panda, "csv", PROGRAM) as check:
        check(("\n".join(inputs) + "\n").encode(), ("\n".join(outputs) + "\n").encode(),
              label="csv.reader and csv.writer")
        print(f"CSV passed {valid} documents and {len(inputs) - valid} rejected inputs on three hosts")
        if not args.smoke:
            check(b"limits\n", b"65534\n65534\ntrue\n131070\ntrue\n16777216\ntrue\ntrue\n",
                  label="CSV value and byte budgets")
            print("CSV limits passed on three hosts")


if __name__ == "__main__":
    main()
