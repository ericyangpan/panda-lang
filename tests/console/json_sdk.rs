use super::{Code, Program, check, trace};

#[test]
fn empty_json_records_reject_empty_member_names_but_maps_preserve_them() {
    let source = r#"use std.json
use std.text

type Empty
  pub init

extend type Empty as json.Decodable
  derive

extend Empty as json.Encodable
  derive

fn main()
  fails InputError, text.TextError, json.EncodeError
  uses Console

  for line in try text.lines(try do read_stdin())
    match json.decode[Map[String, Empty]](line)
      Ok(value) -> do print(try json.encode(value))
      Err(problem) -> do print(problem.path())
"#;
    let input = br#"{"":{}}
{"":{"":42}}
{"first":{},"next":{"":null}}
{"":{}}"#;
    let expected = r#"{"":{}}
$[""][""]
$.next[""]
{"":{}}
"#;
    Program::new(source).verify(input, expected, None);
}

#[test]
fn nested_json_edits_keep_snapshots_and_recover_after_partial_failures() {
    let source = r#"use std.json
use std.text

type Row
  pub init
  pub mut tags: Array[String]
  pub mut score: Float = 1.0
  pub note: Option[String]

extend type Row as json.Decodable
  derive

extend Row as json.Encodable
  derive

alias Groups = Map[String, Array[Option[Row]]]

fn edit(_ original: Groups)
  fails Bounds, json.EncodeError, json.DecodeError
  uses Console

  mut groups = original
  let key = "a.\0🐼"
  mut rows = try groups.get(key).require(Bounds)
  mut row = try (try rows.get(1).require(Bounds)).require(Bounds)
  try row.tags.set!(0, "new")
  row.score = 1.0 / 0.0
  try rows.set!(1, Some(row))
  groups.set!(key, rows)
  let rejected = json.encode(groups)

  row.score = 0.25
  try rows.set!(1, Some(row))
  rows.append!(None)
  groups.set!(key, rows)
  let wire = try json.encode(groups)
  do print(try json.encode(original))
  let restored = try json.decode[Groups](wire)
  if wire == (try json.encode(restored))
    do print(wire)
  else
    fail Bounds
  match rejected
    Ok(_) -> fail Bounds
    Err(problem) -> do print(problem.path())

fn main()
  fails InputError, text.TextError, Bounds, json.DecodeError, json.EncodeError
  uses Console

  for line in try text.lines(try do read_stdin())
    match json.decode[Groups](line)
      Ok(groups) -> try do edit(groups)
      Err(problem) -> do print(problem.path())
"#;
    let valid = r#"{"first":[{"tags":[]}],"a.\u0000\ud83d\udc3c":[null,{"note":"x","tags":["old"]}],"last":[]}"#;
    let edited = r#"{"first":[{"tags":[],"score":1,"note":null}],"a.\u0000🐼":[null,{"tags":["old"],"score":1,"note":"x"}],"last":[]}
{"first":[{"tags":[],"score":1,"note":null}],"a.\u0000🐼":[null,{"tags":["new"],"score":0.25,"note":"x"},null],"last":[]}
$["a.\u0000🐼"][1].score
"#;
    // The 128-byte key limit applies to decoded UTF-8, not the escaped token.
    let escaped = r"\ud83d\udc3c".repeat(32);
    let key = "🐼".repeat(32);
    let input = [
        valid.to_owned(),
        valid.replace(r#""old""#, r#""old",42"#),
        // Validation finds the broken escape before decoding the earlier wrong type.
        valid.replace(r#""old""#, r#""old",42,"\ud800""#),
        format!(r#"{{"{escaped}":[null,{{"tags":["old",false]}}]}}"#),
        format!(r#"{{"{escaped}x":[null,{{"tags":["old",false]}}]}}"#),
        valid.to_owned(),
    ]
    .join("\n");
    let expected = format!(
        r#"{edited}$["a.\u0000🐼"][1].tags[1]
$["a.\u0000🐼"][1].tags[2]
$["{key}"][1].tags[1]
$[…][1].tags[1]
{edited}"#
    );
    Program::new(source).verify(input.as_bytes(), &expected, None);
    for last_use in [false, true] {
        let mut output = Vec::new();
        let report = trace(source, "groups.panda", last_use)
            .unwrap()
            .execute_with_input(input.as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
    }
}

#[test]
fn json_integer_widths_and_signs_count_toward_the_wire_limit() {
    // Leave 19 bytes for the integer and the closing brace. An 18-digit
    // value fits, Int.max fills the remaining space, and Int.min needs more.
    let padding = super::INPUT_LIMIT - r#"{"pad":"","n":}"#.len() - 18;
    let source = format!(
        r#"use std.json
use std.text

type Row
  pub pad: String
  pub n: Int

extend Row as json.Encodable
  derive

fn main()
  fails InputError, text.TextError, json.DecodeError, json.EncodeError
  uses Console

  let pad = try text.repeat("x", times: {padding})
  for n in [999999999999999999, Int.max, Int.min]
    match json.encode(Row(pad: pad, n: n))
      Ok(wire) -> do print(wire.bytes().length())
      Err(problem) -> do print(problem.path())
  let values = try json.decode[Array[Int]](try do read_stdin())
  do print(try json.encode(values))
"#
    );
    let mut values = vec![i64::MIN, 0, i64::MAX];
    for exponent in 0..=18 {
        let power = 10_i64.pow(exponent);
        for n in [power - 1, power, power + 1] {
            values.extend([n, -n]);
        }
    }
    let wire = serde_json::to_string(&values).unwrap();
    let expected = format!("{}\n$\n$\n{wire}\n", super::INPUT_LIMIT);
    Program::new(&source).verify(wire.as_bytes(), &expected, None);
}

#[test]
fn json_strings_preserve_utf8_escapes_and_error_paths_across_blocks() {
    let source = r#"use std.json
use std.text

fn main()
  fails InputError, text.TextError, json.EncodeError
  uses Console

  for line in try text.lines(try do read_stdin())
    match json.decode[Array[String]](line)
      Ok(values) -> do print(try json.encode(values))
      Err(problem) -> do print(problem.path())
"#;
    let mut input = String::new();
    let mut expected = String::new();
    for n in [7, 8, 9, 39, 40, 41, 71, 72, 73, 103, 104, 105] {
        let pad = "x".repeat(n);
        let values = [
            pad.clone(),
            format!("{pad}界{pad}🐼"),
            format!("{pad}\"\\\n\t\0{pad}🐼"),
        ];
        let wire = serde_json::to_string(&values).unwrap();
        input.push_str(&wire.replace('🐼', r"\ud83D\udC3c"));
        input.push('\n');
        expected.push_str(&wire);
        expected.push('\n');
        for bad in ["\u{1f}", r"\q", r"\ud800"] {
            input.push_str(&format!("[\"ok\",\"{pad}{bad}{pad}\"]\n"));
            expected.push_str("$[1]\n");
        }
    }
    Program::new(source).verify(input.as_bytes(), &expected, None);
}

#[test]
fn json_static_encoders_keep_full_width_records_independent() {
    let fields = (0..64)
        .map(|i| format!("  pub f{i}: Int = {i}\n"))
        .collect::<String>();
    let source = format!(
        r#"use std.json
  Encodable
  Decodable
  EncodeError
  DecodeError
  encode
  decode

type Half
  pub init
{fields}
type Row
  pub init
  pub left: Half
  pub right: Half

extend Half as Encodable
  derive

extend type Half as Decodable
  derive

extend Row as Encodable
  derive

extend type Row as Decodable
  derive

fn write[T: Encodable](_ input: T) -> String
  fails EncodeError

  try input.encode()

fn main()
  fails EncodeError, DecodeError, Bounds
  uses Console

  let row = Row(left: Half(), right: Half(f63: 99))
  let wire = try encode(Some(row))
  do print(wire == (try write(row)))
  let copy = try (try decode[Option[Row]](wire)).require(Bounds)
  do print(copy.left.f63)
  do print(copy.right.f63)
"#
    );
    let module = check(&source).unwrap();
    assert!(
        !module
            .records
            .iter()
            .any(|r| r.name == "std.json.Encodable")
    );
    Program::new(&source).verify(b"", "true\n63\n99\n", None);

    // Spelling a bound or an implementation via an alias still requires
    // only static dispatch. A value use through that same alias needs a view.
    let aliased = source
        .replace(
            "\ntype Half",
            "\nalias Write = Encodable\nalias Read = Decodable\n\ntype Half",
        )
        .replace("as Encodable", "as Write")
        .replace("as Decodable", "as Read")
        .replace("T: Encodable", "T: Write");
    check(&aliased).unwrap();
    let issue = check(&format!("{aliased}\nfn accept(_ item: Write) => ()\n")).unwrap_err();
    assert!(issue.message.contains("128-scalar"), "{issue:?}");

    // A genuine interface parameter still needs the combined tagged layout.
    let view = format!("{source}\nfn accept(_ item: Encodable) => ()\n");
    let issue = check(&view).unwrap_err();
    assert_eq!(issue.code, Code::TYPE);
    assert!(issue.message.contains("128-scalar"), "{issue:?}");
    let too_wide = source.replace(
        "  pub right: Half",
        "  pub right: Half\n  pub extra: Int = 0",
    );
    let issue = check(&too_wide).unwrap_err();
    assert_eq!(issue.code, Code::TYPE);
    assert!(issue.message.contains("128-scalar"), "{issue:?}");
}

#[test]
fn json_interface_values_dispatch_concrete_encoders_and_reject_recursion() {
    let source = r#"use std.json

type Row
  pub n: Int

extend Row as json.Encodable
  derive

fn main()
  fails json.EncodeError
  uses Console

  let items = [Row(n: 7) as json.Encodable, 2 as json.Encodable, "text" as json.Encodable]
  for item in items
    do print(try item.encode())
"#;
    Program::new(source).verify(b"", "{\"n\":7}\n2\n\"text\"\n", None);

    let recursive = r#"use std.json

type Node
  next: json.Encodable

extend Node as json.Encodable
  fn encode() -> String => "null"
"#;
    let issue = check(recursive).unwrap_err();
    assert_eq!(issue.code, Code::TYPE);
    assert!(issue.message.contains("recursive record"), "{issue:?}");
}

#[test]
fn derived_fields_select_nominal_codecs_before_the_scalar_representation() {
    let source = r#"use std.json

type Secret = String
alias Token = Secret

type Code = Int where positive?(@)
fn positive?(_ value: Int) => value > 0

type Packet
  pub init
  pub secret: Token
  pub code: Option[Code]
  pub codes: Array[Code]
  pub table: Map[String, Code]

extend Packet as json.Encodable
  derive

extend type Packet as json.Decodable
  derive

extend Secret as json.Encodable
  fn encode() -> String => "\"masked\""

extend type Secret as json.Decodable
  fn decode(_ input: String) -> Self => Secret("decoded")

extend Code as json.Encodable
  fn encode() -> String => "99"

extend type Code as json.Decodable
  fn decode(_ input: String) -> Self
    fails json.DecodeError

    match Code(77)
      Ok(code) -> code
      Err(_) -> fail json.DecodeError

fn main()
  fails InputError, json.DecodeError, json.EncodeError, Invalid[Code]
  uses Console

  let packet = try json.decode[Packet](try do read_stdin())
  let expected = try Code(77)
  do print(packet.secret == Secret("decoded"))
  do print(packet.code.value_or(expected) == expected)
  do print(packet.codes.first().value_or(expected) == expected)
  do print(packet.table.get("k").value_or(expected) == expected)
  do print(try json.encode(packet))
"#;
    let program = Program::new(source);
    for (token, encoded) in [("12", "99"), ("null", "null")] {
        let input =
            format!(r#"{{"secret":"sample","code":{token},"codes":[12],"table":{{"k":12}}}}"#);
        let wire =
            format!(r#"{{"secret":"masked","code":{encoded},"codes":[99],"table":{{"k":99}}}}"#);
        program.verify(
            input.as_bytes(),
            &format!("true\ntrue\ntrue\ntrue\n{wire}\n"),
            None,
        );
    }
}

#[test]
fn manual_nominal_codec_failures_keep_the_field_path_without_scalar_fallback() {
    let source = r#"use std.json

type Secret = String

extend Secret as json.Encodable
  fn encode() -> String
    fails json.EncodeError

    fail json.EncodeError

extend type Secret as json.Decodable
  fn decode(_ text: String) -> Self
    fails json.DecodeError

    fail json.DecodeError

type Row
  pub init
  pub key: Option[Secret]

extend Row as json.Encodable
  derive

extend type Row as json.Decodable
  derive

fn main()
  uses Console

  let row = Row(key: Some(Secret("sample")))
  match json.encode([row])
    Ok(_) -> do print("unexpected success")
    Err(problem) -> do print(problem.path())
  match json.decode[Array[Row]]("[{\"key\":null},{\"key\":\"sample\"}]")
    Ok(_) -> do print("unexpected success")
    Err(problem) -> do print(problem.path())
"#;
    Program::new(source).verify(b"", "$[0].key\n$[1].key\n", None);
    let invalid = source.replace("fail json.EncodeError", "\"invalid JSON\"");
    Program::new(&invalid).verify(b"", "$[0].key\n$[1].key\n", None);
}

#[test]
fn scalar_default_mapping_remains_available_in_the_other_direction() {
    let source = r#"use std.json

type Port = Int where valid?(@)
fn valid?(_ n: Int) => n > 0

extend Port as json.Encodable
  fn encode() -> String => "42"

type Flag = Int

extend type Flag as json.Decodable
  fn decode(_ text: String) -> Self => Flag(7)

type Config
  pub init
  pub port: Port
  pub flag: Flag

extend Config as json.Encodable
  derive

extend type Config as json.Decodable
  derive

fn main()
  fails InputError, json.EncodeError
  uses Console

  match json.decode[Config](try do read_stdin())
    Ok(config) -> do print(try json.encode(config))
    Err(problem) -> do print(problem.path())
"#;
    let program = Program::new(source);
    program.verify(
        br#"{"port":1,"flag":2}"#,
        "{\"port\":42,\"flag\":7}\n",
        None,
    );
    program.verify(br#"{"port":0,"flag":2}"#, "$.port\n", None);
}

#[test]
fn generic_json_counts_the_root_delimiters_and_separators_on_all_hosts() {
    // A custom encoder exercises the generic wire budget even where native
    // code would otherwise specialize an array of scalars. The root uses one
    // value. Each 65,535-byte fragment plus its separator costs 65,536 bytes,
    // with one extra byte for the outer brackets in place of a final comma.
    let source = r#"use std.json
use std.text

type Fragment
  wire: String

extend Fragment as json.Encodable
  fn encode() -> String => @wire

fn quoted(_ content: String) -> Fragment
  fails text.TextError

  let prefix = try text.concat("\"", content)
  Fragment(wire: try text.concat(prefix, "\""))

fn show(_ items: Array[Fragment])
  uses Console

  match json.encode(items)
    Ok(output) -> do print(output.bytes().length())
    Err(problem) -> do print(problem.path())

fn main()
  fails text.TextError, Bounds
  uses Console

  let digit = Fragment(wire: "0")
  do show(Array(65535, digit))
  do show(Array(65536, digit))
  let content = try text.repeat("x", times: 65533)
  let fragment = try quoted(content)
  mut items = Array(256, fragment)
  do show(items)
  let shorter = text.remove_suffix(content, "x")
  try items.set!(255, try quoted(shorter))
  do show(items)
  do show([digit])
"#;
    let expected = format!("131071\n$\n$\n{}\n3\n", super::INPUT_LIMIT);
    Program::new(source).verify(b"", &expected, None);
}
