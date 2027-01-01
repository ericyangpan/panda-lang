"""Check URL components and ordered queries against Python's UTF-8 and percent codecs."""

import argparse
import json
import random
import sys
import re
from urllib.parse import quote, unquote_to_bytes

sys.dont_write_bytecode = True
from sdk_cases import build


PROGRAM = """use std.json
use url
use url.Error

fn show_error(_ error: Error)
  uses Console

  match error
    InvalidEscape -> do print("escape")
    InvalidUtf8 -> do print("utf8")
    EmptyParameter -> do print("empty")
    TooLarge -> do print("limit")

fn show(_ result: Result[String, Error])
  uses Console

  match result
    Ok(value) ->
      do print("ok")
      do print(value)
    Err(problem) -> do show_error(problem)

fn main()
  fails InputError, json.DecodeError
  uses Console

  let inputs = try json.decode[Array[String]](try do read_stdin())
  for input in inputs
    do show(url.encode_component(input))
    do show(url.decode_component(input))
    match url.parse_query(input)
      Err(problem) -> do show_error(problem)
      Ok(parameters) ->
        do print(parameters.length())
        for parameter in parameters
          do print(parameter.key)
          match parameter.value
            None -> do print("bare")
            Some(value) ->
              do print("value")
              do print(value)
        do show(url.build_query(parameters))
"""


LIMITS = """use std.text
use url
use url.Error

fn size(_ result: Result[String, Error])
  uses Console

  match result
    Ok(s) -> do print(s.bytes().length())
    Err(problem) -> do print(problem == TooLarge)

fn main()
  fails text.TextError, Error
  uses Console

  # Each space expands to three bytes. One more unreserved byte fills the limit.
  let large = try text.repeat(" ", times: 5592405)
  let exact = try text.concat(large, "a")
  let over = try text.concat(large, " ")
  do size(url.encode_component(exact))
  do size(url.encode_component(over))
  let bare = url.Parameter(key: "k", value: None)
  let empty = url.Parameter(key: "", value: Some(""))
  let full = url.Parameter(key: "", value: Some(large))
  do size(url.build_query([full]))
  do size(url.build_query([full, bare]))
  do size(url.build_query([empty, full]))
  let pairs = Array(65535, bare)
  let query = try url.build_query(pairs)
  do print(query.bytes().length())
  let items = try url.parse_query(query)
  do print(items.length())
  match url.parse_query(try text.concat(query, "&k"))
    Err(problem) -> do print(problem == TooLarge)
    Ok(_) -> do print("unexpected")
"""


def decode(value):
    # unquote_to_bytes accepts malformed '%' sequences as literals.
    if re.search(r"%(?![0-9a-fA-F]{2})", value):
        raise ValueError("escape")
    try:
        return unquote_to_bytes(value).decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError("utf8") from error


def query_fields(query):
    for field in query.split("&"):
        if field:
            key, sep, value = field.partition("=")
            yield decode(key), decode(value) if sep else None


def expected(value):
    yield "ok"
    yield quote(value, safe="")
    try:
        result = decode(value)
    except ValueError as error:
        yield str(error)
    else:
        yield "ok"
        yield result
    try:
        fields = list(query_fields(value))
    except ValueError as error:
        yield str(error)
        return
    yield str(len(fields))
    encoded = []
    for key, item in fields:
        yield key
        part = quote(key, safe="")
        if item is None:
            yield "bare"
        else:
            yield "value"
            yield item
            part += "=" + quote(item, safe="")
        encoded.append(part)
    yield "ok"
    yield "&".join(encoded)


def corpus():
    yield from ("", "=", "&", "=a=b&&b&", "flag&flag=&flag=2", "%3F=%26%3D", "1+2=%2B+%20",
                "猫\0🐼", "%EF%BB%BF", "%c0%80", "%ED%A0%80", "%f4%90%80%80", "%FF%", "%0",
                "%252F", "first=%ff&second=%", "?!a#=x;y&&", "".join(chr(i) for i in range(128)))
    for byte in range(256):
        yield f"%{byte:02X}"
    for byte in range(128):
        yield f"%{chr(byte)}0"
        yield f"%0{chr(byte)}"
    rng = random.Random(1729)
    atoms = ["A", "z", "5", ".", "_", "~", "-", "%", "%2b", "%E7%8C%AB", "%26", "%3D", "+",
             "\0", "/", " ", "\t", "\r", "\n", "🐼", "猫", "e\u0301", "%ff", "=", "&"]
    for _ in range(512):
        yield "".join(rng.choice(atoms) for _ in range(rng.randrange(1, 60)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--panda", default="panda")
    parser.add_argument("--limits", action="store_true",
                        help="exercise the 16 MiB and 65,535-parameter boundaries")
    args = parser.parse_args()
    inputs = list(corpus())
    data = json.dumps(inputs, ensure_ascii=False).encode()
    output = "".join(line + "\n" for value in inputs for line in expected(value)).encode()
    with build(args.panda, "url", PROGRAM) as check:
        check(data, output, "components and queries")
    print(f"{len(inputs)} URL inputs passed on all three hosts")
    if args.limits:
        with build(args.panda, "url", LIMITS) as check:
            check(b"", b"16777216\ntrue\n16777216\ntrue\ntrue\n131069\n65535\ntrue\n",
                  label="limits", timeout=360)
        print("URL size and parameter limits passed on all three hosts")


if __name__ == "__main__":
    main()
