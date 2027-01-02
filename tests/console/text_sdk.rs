use super::Program;
use panda_lang::{Code, INPUT_LIMIT, check, project::capabilities, trace};
use serde_json::json;

#[test]
fn text_classification_and_one_sided_trim_use_unicode_whitespace_on_every_host() {
    let program = Program::new(
        r#"use std.text

fn main()
  fails InputError
  uses Console

  let value = try do read_stdin()
  do print(text.ascii?(value))
  do print(text.blank?(value))
  do print(text.trim_start(value))
  do print(text.trim_end(value))
  do print(text.trim(value))
"#,
    );
    // All White_Space scalars, plus negative controls for JS trim and ASCII tests.
    let spaces = "\t\n\u{b}\u{c}\r \u{85}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
    let mixed = format!("{spaces}🐼\0e\u{301} {spaces}");
    for input in [
        "", " \r\n\t", "\0\u{7f}", spaces, "\u{feff}", "\u{200b}", &mixed,
    ] {
        let expected = format!(
            "{}\n{}\n{}\n{}\n{}\n",
            input.is_ascii(),
            input.trim().is_empty(),
            input.trim_start(),
            input.trim_end(),
            input.trim()
        );
        program.verify(input.as_bytes(), &expected, None);
    }
}

#[test]
fn ascii_classes_require_a_nonempty_whole_match_on_all_hosts() {
    let program = Program::new(
        r#"use std.text

fn main()
  fails InputError, text.TextError
  uses Console

  let input = try do read_stdin()
  for value in try text.split(input, by: "🐼🐼")
    do print(text.ascii_digits?(value))
    do print(text.ascii_letters?(value))
    do print(text.ascii_alphanumeric?(value))
"#,
    );
    let mut cases: Vec<_> = (0..=127u8)
        .map(|byte| char::from(byte).to_string())
        .collect();
    cases.extend(
        [
            "", "009", "AZaz", "A9z", "+1", "1_2", "x-y", " 12", "a\n", "1\x009", "a\0b", "１２",
            "٣", "Aé", "e\u{301}", "中", "a🐼b",
        ]
        .map(String::from),
    );
    cases.push("9".repeat(65_536));
    cases.push(format!("{}\0", "A".repeat(65_536)));
    let mut expected = String::new();
    for value in &cases {
        for matches in [
            value.as_bytes().iter().all(u8::is_ascii_digit),
            value.as_bytes().iter().all(u8::is_ascii_alphabetic),
            value.as_bytes().iter().all(u8::is_ascii_alphanumeric),
        ] {
            expected.push_str(if !value.is_empty() && matches {
                "true\n"
            } else {
                "false\n"
            });
        }
    }
    program.verify(cases.join("🐼🐼").as_bytes(), &expected, None);
}

#[test]
fn ascii_classes_link_only_the_requested_pure_predicate() {
    for name in ["ascii_digits?", "ascii_letters?", "ascii_alphanumeric?"] {
        let id = format!("std.text.{name}");
        let answer = capabilities(Some(&id));
        let item = &answer.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(item["signature"], format!("{name}(text: String) -> Bool"));
        assert_eq!(item["fails"], json!([]));
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));

        let source =
            format!("use {id}\nfn probe(s: String) -> Bool\n  forbids HeapAlloc\n\n  {name}(s)");
        let checked = check(&source).unwrap();
        assert!(checked.hosts.is_empty());
        assert_eq!(checked.functions.len(), 2);
        for (args, code) in [
            ("", Code::ARITY),
            ("s, s", Code::ARITY),
            ("42", Code::TYPE),
            ("input: s", Code::LABEL),
        ] {
            let invalid = source.replace("(s)", &format!("({args})"));
            assert_eq!(check(&invalid).unwrap_err().code, code, "{invalid}");
        }
        let propagated = source.replace(&format!("  {name}("), &format!("  try {name}("));
        assert_eq!(check(&propagated).unwrap_err().code, Code::PROPAGATION);
    }
}

#[test]
fn ascii_classes_scan_without_heap_storage() {
    let source = r#"use std.text

fn main()
  uses Console

  do print(text.ascii_digits?("0123456789"))
  do print(text.ascii_letters?("aAzZ"))
  do print(text.ascii_alphanumeric?("a0Z9"))
  do print(text.ascii_alphanumeric?("AB\0CD"))
"#;
    for optimized in [false, true] {
        let mut output = Vec::new();
        let report = trace(source, "ascii.panda", optimized)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"true\ntrue\ntrue\nfalse\n");
        for counter in ["allocations", "poolHits", "copiedBytes", "heapBytes"] {
            assert_eq!(report["memory"][counter], 0, "{counter}");
        }
    }
}

#[test]
fn text_predicates_and_trim_publish_the_checked_allocation_costs() {
    for (name, result) in [
        ("ascii?", "Bool"),
        ("blank?", "Bool"),
        ("trim_start", "String"),
        ("trim_end", "String"),
    ] {
        let id = format!("std.text.{name}");
        let answer = capabilities(Some(&id));
        let single = &answer.json["symbols"][0];
        assert_eq!(single["name"], id);
        assert_eq!(
            single["signature"],
            format!("{name}(text: String) -> {result}")
        );
        assert_eq!(single["fails"], json!([]));
        assert_eq!(single["uses"], json!([]));
        let code = format!("use {id}\nfn main()\n  forbids HeapAlloc\n\n  discard {name}(\"a\")");
        if result == "Bool" {
            assert_eq!(single["forbids"], json!(["HeapAlloc"]));
            check(&code).unwrap();
        } else {
            assert_eq!(single["forbids"], json!([]));
            assert_eq!(check(&code).unwrap_err().code, Code::ALLOCATION);
        }
    }
}

#[test]
fn text_removes_one_exact_prefix_or_suffix_on_all_hosts() {
    let program = Program::new(
        r#"use std.text

fn show(value: String, pattern: String)
  uses Console

  do print(text.remove_prefix(value, pattern))
  do print(text.remove_suffix(value, pattern))

fn main()
  fails InputError
  uses Console

  let sample = try do read_stdin()
  do show(sample, "🐼\0")
  do show(sample, "")
  do show(sample, sample)
  do show("", "x")
  do show("x", "xx")
  do show("AbAb", "ab")
  do show("aXb", "X")
  do show("é", "é")
  do show("é", "́")
  do show("aaaaa", "aa")
  do print(text.remove_suffix(text.remove_prefix(sample, "🐼\0"), "🐼\0"))
  do print(sample)
"#,
    );
    let sample = "🐼\0🐼\0e\u{301}🐼\0";
    let mut expected = [
        ["🐼\0e\u{301}🐼\0", "🐼\0🐼\0e\u{301}"],
        [sample, sample],
        ["", ""],
        ["", ""],
        ["x", "x"],
        ["AbAb", "AbAb"],
        ["aXb", "aXb"],
        ["e\u{301}", "e\u{301}"],
        ["e\u{301}", "e"],
        ["aaa", "aaa"],
        ["🐼\0e\u{301}", sample],
    ]
    .concat()
    .join("\n");
    expected.push('\n');
    program.verify(sample.as_bytes(), &expected, None);
}

#[test]
fn text_removal_takes_two_strings_and_can_allocate() {
    for (name, label) in [("remove_prefix", "prefix"), ("remove_suffix", "suffix")] {
        let id = format!("std.text.{name}");
        let answer = capabilities(Some(&id));
        let item = &answer.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(
            item["signature"],
            format!("{name}(text: String, {label}: String) -> String")
        );
        for field in ["fails", "uses", "forbids"] {
            assert_eq!(item[field], json!([]));
        }
        let source =
            format!("use {id}\nfn main()\n  let s = \"a\"\n  let result: String = {name}(s, s)\n");
        check(&source).unwrap();
        let blocked = source.replace("fn main()", "fn main()\n  forbids HeapAlloc\n");
        assert_eq!(check(&blocked).unwrap_err().code, Code::ALLOCATION);
        for (args, code) in [
            ("s", Code::ARITY),
            ("s, s, s", Code::ARITY),
            ("1, s", Code::TYPE),
            ("s, 1", Code::TYPE),
            ("s: s, s", Code::LABEL),
            (&format!("s, bad_{label}: s"), Code::LABEL),
        ] {
            let invalid = source.replace("(s, s)", &format!("({args})"));
            assert_eq!(check(&invalid).unwrap_err().code, code, "{invalid}");
        }
        let propagated = source.replace(&format!("= {name}("), &format!("= try {name}("));
        assert_eq!(check(&propagated).unwrap_err().code, Code::PROPAGATION);
    }
}

#[test]
fn text_replace_first_and_last_select_one_literal_match_on_every_host() {
    let program = Program::new(
        r#"use std.text

fn show(s: String, pattern: String, replacement: String)
  uses Console

  match text.replace_first(s, pattern, with: replacement)
    Ok(value) -> do print(value)
    Err(_) -> do print("empty pattern")
  match text.replace_last(s, pattern, with: replacement)
    Ok(value) -> do print(value)
    Err(_) -> do print("empty pattern")

fn main()
  fails InputError, text.TextError
  uses Console

  let sample = try do read_stdin()
  do show("ababa", "aba", "X")
  do show("🐼🐼🐼", "🐼🐼", "é")
  do show(sample, "🐼\0", "$&$$$`$'$1\0")
  do show(sample, "🐼\0", "")
  do show(sample, sample, "")
  do show("", "x", "y")
  do show("a", "aa", "x")
  do show("é", "é", "x")
  do show("A", "a", "x")
  do show("", "", "x")
  do show(sample, "", "")
  do print(try text.replace_last(try text.replace_first("aba", "a", with: "aa"), "a", with: "X"))
  do print(sample)
  discard try text.replace_first(sample, "", with: "x")
"#,
    );
    let sample = "a🐼\0b🐼\0c";
    let expected = concat!(
        "Xba\nabX\né🐼\n🐼é\n",
        "a$&$$$`$'$1\0b🐼\0c\na🐼\0b$&$$$`$'$1\0c\n",
        "ab🐼\0c\na🐼\0bc\n",
        "\n\n\n\na\na\ne\u{301}\ne\u{301}\nA\nA\n",
        "empty pattern\nempty pattern\nempty pattern\nempty pattern\n",
        "aabX\na🐼\0b🐼\0c\n",
    );
    program.verify(sample.as_bytes(), expected, Some("std.text.TextError"));
}

#[test]
fn text_replace_calls_share_labels_failures_and_allocation_costs() {
    for name in ["replace", "replace_first", "replace_last"] {
        let id = format!("std.text.{name}");
        let answer = capabilities(Some(&id));
        let item = &answer.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(
            item["signature"],
            format!("{name}(text: String, pattern: String, *, with: String) -> String")
        );
        assert_eq!(item["fails"], json!(["std.text.TextError"]));
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!([]));
        let source = format!(
            "use std.text\n  TextError\n  {name}\nfn edit(s: String) -> String\n  fails TextError\n\n  try {name}(s, s, with: s)"
        );
        check(&source).unwrap();
        let blocked = source.replace(
            "  fails TextError",
            "  fails TextError\n  forbids HeapAlloc",
        );
        assert_eq!(check(&blocked).unwrap_err().code, Code::ALLOCATION);
        let unhandled = source.replace("  fails TextError\n", "");
        assert_eq!(check(&unhandled).unwrap_err().code, Code::PROPAGATION);
        for (args, code) in [
            ("s, s", Code::ARITY),
            ("s, s, with: s, s", Code::ARITY),
            ("1, s, with: s", Code::TYPE),
            ("s, 1, with: s", Code::TYPE),
            ("s, s, with: 1", Code::TYPE),
            ("input: s, s, with: s", Code::LABEL),
            ("s, needle: s, with: s", Code::LABEL),
            ("s, s, s", Code::LABEL),
            ("s, s, by: s", Code::LABEL),
        ] {
            let invalid = source.replace("(s, s, with: s)", &format!("({args})"));
            assert_eq!(check(&invalid).unwrap_err().code, code, "{invalid}");
        }
    }
}

#[test]
fn text_transfer_limits_count_pieces_and_utf8_bytes_on_all_hosts() {
    let program = Program::new(
        r#"use std.text

fn count(result: Result[Array[String], text.TextError])
  uses Console

  match result
    Ok(items) -> do print(items.length())
    Err(_) -> do print("too many")

fn size(result: Result[String, text.TextError])
  uses Console

  match result
    Ok(value) -> do print(value.bytes().length())
    Err(_) -> do print("too large")

fn main()
  fails InputError, text.TextError
  uses Console

  let input = try do read_stdin()
  let terminated = try text.concat(input, "\n")
  do count(text.split(input, by: "\n"))
  do count(text.lines(terminated))
  do count(text.split(terminated, by: "\n"))
  do count(text.lines(try text.concat(terminated, "\n")))
  do size(text.join(Array(65536, ""), with: ""))
  let block = try text.replace(input, "🐼", with: "é")
  let blocks = Array(256, block)
  let limit = try text.join(blocks, with: "")
  do print(limit.bytes().length())
  do size(text.concat(limit, "\0"))
  do size(text.replace(limit, "é", with: "🐼"))
  do size(text.replace_first(limit, "é", with: "XY"))
  do size(text.replace_last(limit, "é", with: "XY"))
  do size(text.replace_first(limit, "é", with: "é\0"))
  do size(text.replace_last(limit, "é", with: "é\0"))
  do size(text.join(blocks, with: "\0"))
  do print(try text.join(["still", "ready"], with: "-"))
"#,
    );
    // The final LF produces an extra split field but no extra line.
    // After replacing the last scalar, each block occupies 65,536 bytes.
    let input = format!("{}🐼", "\n".repeat(65_534));
    let expected = format!(
        "65535\n65535\ntoo many\ntoo many\ntoo large\n{INPUT_LIMIT}\ntoo large\ntoo large\n{INPUT_LIMIT}\n{INPUT_LIMIT}\ntoo large\ntoo large\ntoo large\nstill-ready\n"
    );
    program.verify(input.as_bytes(), &expected, None);
}

#[test]
fn text_boundaries_keep_scalars_fields_and_integer_signs_on_all_hosts() {
    let source = r#"use std.text

fn show(pieces: Array[String])
  fails text.TextError
  uses Console

  do print(pieces.length())
  do print(try text.join(pieces, with: "|"))

fn main()
  fails InputError, text.TextError, Bounds
  uses Console

  let sample = text.trim(try do read_stdin())
  do print(text.lower_ascii(sample))
  do print(text.upper_ascii(sample))
  do print(text.compare("🐼", sample))
  do print(text.compare("a\0", "a\0b"))
  do print(text.compare(sample, sample))
  if text.starts_with?(sample, "") and text.ends_with?(sample, "")
    do print("empty matches")
  if text.starts_with?(sample, "A") or text.ends_with?(sample, "z")
    do print("unexpected match")

  try do show(try text.lines(""))
  try do show(try text.split("", by: "🐼"))
  try do show(try text.lines("\n\r\nA\r\r\nB\rC\n\n"))
  try do show(try text.split("中\0中\0🐼中\0", by: "中\0"))
  do print(try text.replace("aaaaa", "aa", with: "b"))
  do print(try text.replace("a中\0b中\0", "中\0", with: ""))
  match text.replace("a", "", with: "x")
    Ok(value) -> do print(value)
    Err(_) -> do print("empty pattern")

  mut raw = Buffer[Byte](4, 191)
  try raw.set!(0, 244)
  try raw.set!(1, 143)
  do print(try text.from_utf8(raw.view()))
  try raw.set!(1, 144)
  match text.from_utf8(raw.view())
    Ok(value) -> do print(value)
    Err(_) -> do print("out of range")

  for token in ["+0009223372036854775807", "-0009223372036854775808", "-0", "9007199254740993"]
    do print(text.from_int(try text.parse_int(token)))
  for token in ["", "+", "-", " 7", "7\n", "3\0", "１２", "−1", "1_0", "1.0", "1e2", "0x10", "-9223372036854775809", "+9223372036854775808"]
    match text.parse_int(token)
      Ok(wrong) -> do print(wrong)
      Err(_) -> ()
"#;
    // Unicode White_Space includes NEL. A BOM and a zero-width space are data.
    // U+1F43C sorts after the BOM in UTF-8 and before it in UTF-16.
    let space = "\t\u{85}\u{a0}\u{1680}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
    let input = format!("{space}\u{feff}AKßİ\0z\u{200b}{space}");
    let expected = concat!(
        "\u{feff}aKßİ\0z\u{200b}\n\u{feff}AKßİ\0Z\u{200b}\n",
        "1\n-1\n0\nempty matches\n",
        "0\n\n1\n\n5\n||A\r|B\rC|\n4\n||🐼|\n",
        "bba\nab\nempty pattern\n",
        "\u{10ffff}\nout of range\n",
        "9223372036854775807\n-9223372036854775808\n0\n9007199254740993\n",
    );
    Program::new(source).verify(input.as_bytes(), expected, None);
}

#[test]
fn node_text_limits_apply_to_actual_output_bytes() {
    // Large string literals can exceed the stdin bound. Feed the host directly
    // to avoid compiling a multi-megabyte program on each test run.
    let test = r#"
import assert from "node:assert/strict";
import { standard } from "./tools/standard.mjs";
const limit = 16 * 1024 * 1024;
const error = [0n, 12];
function invoke(name, ...args) {
  const host = standard(i => args[i]);
  const slices = args.flatMap((s, i) => [i, Buffer.byteLength(s)]);
  return host["std.text." + name](0n, 0n, ...slices);
}
const zeros = "0".repeat(limit);
const decimal = x => standard(() => x)["std.text.parse_decimal"](0, x.length);
assert.deepEqual(decimal(zeros), [0n, 0n, 0]);
assert.deepEqual(decimal(zeros + "0"), [0n, 0n, 12]);
assert.deepEqual(invoke("parse_float", zeros), [0n, 0]);
assert.deepEqual(invoke("parse_float", zeros + "0"), error);
const half = "é".repeat(limit / 4);
const lines = half + "\r\n" + half;
assert.deepEqual(invoke("lines", lines), [2n, 0]);
assert.deepEqual(invoke("lines", lines + "X"), error);
assert.deepEqual(invoke("split", lines, "\r\n"), [2n, 0]);
assert.deepEqual(invoke("split", lines, "\n"), error);
assert.deepEqual(invoke("replace", lines, "\r\n", "\n"), error);
const twice = half + "X" + half + "X";
assert.deepEqual(invoke("replace", twice, "X", ""), [BigInt(limit), 0]);
for (const name of ["replace_first", "replace_last"]) {
  assert.deepEqual(invoke(name, twice, "X", ""), error);
  assert.deepEqual(invoke(name, "a", "b", twice), [1n, 0]);
}
const large = half + half + "X";
assert.deepEqual(invoke("remove_prefix", "X" + large, "X"), [BigInt(limit + 1), 0]);
assert.deepEqual(invoke("remove_suffix", "X" + large, "X"), [BigInt(limit + 1), 0]);
for (const name of ["replace", "replace_first", "replace_last"]) {
  assert.deepEqual(invoke(name, large, "q", ""), error);
  assert.deepEqual(invoke(name, large, "X", "Y"), error);
  assert.deepEqual(invoke(name, large, "q", "qq"), error);
  assert.deepEqual(invoke(name, large, "X", ""), [BigInt(limit), 0]);
}
"#;
    let out = std::process::Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--input-type=module", "--eval", test])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn literal_counts_and_bounded_repetition_handle_nul_and_extreme_sizes() {
    let program = Program::new(
        r#"use std.text

fn occurrences(value: String, needle: String) -> Int
  fails text.TextError
  forbids HeapAlloc

  try text.count(value, needle)

fn show(outcome: Result[String, text.TextError])
  uses Console

  match outcome
    Ok(value) -> do print(value.bytes().length())
    Err(_) -> do print("rejected")

fn main()
  fails text.TextError
  uses Console

  do print(try occurrences("aaaaa", "aa"))
  do print(try occurrences("abaaba", "aba"))
  do print(try occurrences("", "x"))
  do print(try occurrences("a\0a\0a", "a\0"))
  do print(try occurrences("éé🐼🐼🐼", "é"))
  do print(try occurrences("🐼🐼🐼", "🐼🐼"))
  match text.count("abc", "")
    Ok(n) -> do print(n)
    Err(_) -> do print("empty pattern")
  do print(try text.repeat("🐼\0", times: 2))
  do print(try occurrences(try text.repeat("é", times: 65537), "é"))
  do show(text.repeat("x", times: 0))
  do show(text.repeat("", times: Int.max))
  do show(text.repeat("", times: -1))
  do show(text.repeat("🐼", times: Int.min))
  do show(text.repeat("🐼", times: Int.max))
  do show(text.repeat("🐼", times: 4194304))
  do show(text.repeat("🐼", times: 4194305))
  do show(text.repeat("x", times: 1))
"#,
    );
    program.verify(
        b"",
        "2\n2\n0\n2\n1\n1\nempty pattern\n🐼\0🐼\0\n65537\n0\n0\nrejected\nrejected\nrejected\n16777216\nrejected\n1\n",
        None,
    );
}

#[test]
fn text_operations_keep_argument_labels_and_failure_contracts() {
    for (name, expected, forbids) in [
        (
            "count",
            "count(text: String, pattern: String) -> Int",
            json!(["HeapAlloc"]),
        ),
        (
            "repeat",
            "repeat(text: String, *, times: Int) -> String",
            json!([]),
        ),
    ] {
        let answer = capabilities(Some(&format!("std.text.{name}")));
        let item = &answer.json["symbols"][0];
        assert_eq!(item["signature"], expected);
        assert_eq!(item["fails"], json!(["std.text.TextError"]));
        assert_eq!(item["forbids"], forbids);
        assert_eq!(item["uses"], json!([]));
    }
    for call in [
        r#"text.repeat("x", 3)"#,
        r#"text.repeat("x", times: "3")"#,
        r#"text.count("x", by: "x")"#,
    ] {
        let code =
            format!("use std.text\nfn main()\n  fails text.TextError\n\n  discard try {call}");
        assert!(check(&code).is_err(), "{call}");
    }
    let code = "use std.text\nfn main()\n  fails text.TextError\n  forbids HeapAlloc\n\n  discard try text.repeat(\"a\", times: 1)";
    assert_eq!(check(code).unwrap_err().code, Code::ALLOCATION);
    let code = "use std.text\nfn main()\n  discard try text.count(\"x\", \"x\")";
    assert_eq!(check(code).unwrap_err().code, Code::PROPAGATION);
}

#[test]
fn text_int_radix_checks_base_label_failures_and_allocation() {
    for (name, input, result, value, wrong) in [
        ("parse_int_radix", "String", "Int", r#""ff""#, "1"),
        ("from_int_radix", "Int", "String", "255", r#""1""#),
    ] {
        let id = format!("std.text.{name}");
        let catalog = capabilities(Some(&id));
        let item = &catalog.json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(
            item["signature"],
            format!(
                "{name}({}: {input}, *, base: Int) -> {result}",
                if input == "String" { "text" } else { "value" }
            )
        );
        assert_eq!(item["fails"], json!(["std.text.TextError"]));
        assert_eq!(item["uses"], json!([]));
        let source = format!(
            "use {id}\nuse std.text.TextError\nfn main()\n  fails TextError\n\n  let n: {result} = try {name}({value}, base: 16)"
        );
        check(&source).unwrap();
        let blocked = source.replace("fails TextError", "fails TextError\n  forbids HeapAlloc");
        if result == "Int" {
            assert_eq!(item["forbids"], json!(["HeapAlloc"]));
            check(&blocked).unwrap();
        } else {
            assert_eq!(item["forbids"], json!([]));
            assert_eq!(check(&blocked).unwrap_err().code, Code::ALLOCATION);
        }
        for (args, code) in [
            (value.to_owned(), Code::ARITY),
            (format!("{value}, 16"), Code::LABEL),
            (format!("{value}, radix: 16"), Code::LABEL),
            (format!("{value}, base: true"), Code::TYPE),
            (format!("{wrong}, base: 16"), Code::TYPE),
        ] {
            let invalid = source.replace(&format!("{value}, base: 16"), &args);
            assert_eq!(check(&invalid).unwrap_err().code, code, "{invalid}");
        }
        let invalid = source.replace("  fails TextError\n", "");
        assert_eq!(check(&invalid).unwrap_err().code, Code::PROPAGATION);
    }
}

#[test]
fn text_int_radix_keeps_signed_limits_and_rejects_invalid_input_on_all_hosts() {
    let program = Program::new(
        r#"use std.text

fn main()
  fails InputError, text.TextError
  uses Console

  do print(try text.parse_int_radix(try do read_stdin(), base: 16))
  do print(try text.parse_int_radix("-8000000000000000", base: 16))
  do print(try text.parse_int_radix("+000Zz", base: 36))
  do print(try text.parse_int_radix("-000", base: 2))
  do print(try text.parse_int_radix("-0b10", base: 16))
  do print(try text.parse_int_radix("20000000000001", base: 16))
  do print(try text.from_int_radix(Int.min, base: 2))
  do print(try text.from_int_radix(Int.max, base: 16))
  do print(try text.from_int_radix(-1295, base: 36))
  do print(try text.from_int_radix(0, base: 8))
  for base in [Int.min, -2, 0, 1, 37, 4294967298, Int.max]
    match text.parse_int_radix("1", base: base)
      Ok(n) -> do print(n)
      Err(text.TextError) -> ()
    match text.from_int_radix(1, base: base)
      Ok(s) -> do print(s)
      Err(text.TextError) -> ()
  for token in ["", "+", "-", "+-1", " 7", "7\n", "3\0", "１２", "−1", "1_0", "1.0", "0x10", "g", "8000000000000000", "-8000000000000001"]
    match text.parse_int_radix(token, base: 16)
      Ok(n) -> do print(n)
      Err(text.TextError) -> ()
  do print(try text.from_int_radix(try text.parse_int_radix("101010", base: 2), base: 16))
  discard try text.parse_int_radix("2", base: 2)
"#,
    );
    let input = format!("+{}7FfFfFfFfFfFfFfF", "0".repeat(65536));
    let expected = format!(
        "9223372036854775807\n-9223372036854775808\n1295\n0\n-2832\n9007199254740993\n-1{}\n7fffffffffffffff\n-zz\n0\n2a\n",
        "0".repeat(63)
    );
    program.verify(input.as_bytes(), &expected, Some("std.text.TextError"));
}

#[test]
fn text_numeric_parsers_check_complete_tokens_and_preserve_precision_on_all_hosts() {
    let program = Program::new(
        r#"use std.text

fn main()
  fails InputError, text.TextError
  uses Console

  let invalid_tokens = ["", " ", "+", "-", " 1", "1 ", "1\n", "1\0", "２", "−1", "+-7", "++1"]
  let invalid_fractions = [".", ".4", "2.", "2.3.4"]
  let invalid_exponents = ["e5", "2e", "4.e3", "3e+", "1e--2", "1e2e3", "0.0e9x"]
  let unsupported = ["0xff", "1_000", "10d", "NaN", "-inf", "+Infinity", "1e9999"]
  for group in [invalid_tokens, invalid_fractions, invalid_exponents, unsupported]
    for token in group
      match text.parse_decimal(token)
        Ok(n) -> do print(n)
        Err(text.TextError) -> ()
      match text.parse_float(token)
        Ok(n) -> do print(n)
        Err(text.TextError) -> ()
  let padded = try do read_stdin()
  do print(try text.parse_decimal(padded))
  do print(try text.parse_float(padded))
  do print(try text.parse_decimal("+00004.200e-1"))
  do print(try text.parse_float("+00004.200e-1"))
  do print(try text.parse_decimal("-0E+99999999999"))
  do print(try text.parse_float("-1e-99999999999"))
  do print(try text.parse_decimal("9007199254740993"))
  do print(try text.parse_float("9007199254740993"))
  do print(try text.parse_decimal("-9999999999999999999999999999999999"))
  do print(try text.parse_decimal("10e-35"))
  do print(text.parse_decimal("1e-35").err?())
  do print(text.parse_decimal("1e34").err?())
  do print(text.parse_decimal("1.0000000000000000000000000000000001").err?())
  do print(text.parse_float("1.7976931348623159e308").err?())
  do print(text.parse_float("1.7976931348623157e308").ok?())
  do print(try text.parse_float("1.00000000000000011102230246251565404236316680908203125"))
  discard try text.parse_decimal("0.01 dollars")
"#,
    );
    let input = format!("-1{}e-65536", "0".repeat(65536));
    program.verify(
        input.as_bytes(),
        concat!(
            "-1\n-1\n0.42\n0.42\n0\n-0\n9007199254740993\n9007199254740992\n",
            "-9999999999999999999999999999999999\n0.0000000000000000000000000000000001\n",
            "true\ntrue\ntrue\ntrue\ntrue\n1\n",
        ),
        Some("std.text.TextError"),
    );
}

#[test]
fn text_numeric_parsers_allow_heap_free_calls_and_propagate_text_errors() {
    let source = r#"use std.text

fn main()
  fails text.TextError
  forbids HeapAlloc

  discard try text.parse_decimal("-123.45")
  discard try text.parse_float("+001.23E-3")
"#;
    for optimized in [false, true] {
        let report = trace(source, "numeric.panda", optimized)
            .unwrap()
            .execute(Vec::new())
            .unwrap();
        for counter in ["allocations", "poolHits", "copiedBytes", "heapBytes"] {
            assert_eq!(report["memory"][counter], 0, "{counter}");
        }
    }
    for name in ["parse_decimal", "parse_float"] {
        let id = format!("std.text.{name}");
        let item = &capabilities(Some(&id)).json["symbols"][0];
        assert_eq!(item["name"], id);
        assert_eq!(item["fails"], json!(["std.text.TextError"]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));
        assert_eq!(item["uses"], json!([]));
        let invalid = format!("use {id}\nfn main()\n  discard try {name}(\"2\")");
        assert_eq!(check(&invalid).unwrap_err().code, Code::PROPAGATION);
    }
}
