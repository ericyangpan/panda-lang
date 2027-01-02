//! Array methods use ordinary generic Panda code and the shared storage model.
use super::{Code, Program, check, fs, trace};
use panda_lang::project::{capabilities, create, edit_dependency};
use serde_json::json;
use std::fmt::Write;

#[test]
fn search_specializes_across_packages_and_hosts() {
    let work = tempfile::tempdir().unwrap();
    let app = work.path().join("app");
    let lib = work.path().join("search");
    create(&app, false).unwrap();
    create(&lib, true).unwrap();
    fs::write(
        lib.join("src/query.panda"),
        r#"pub type Matches
  pub found: Bool
  pub position: Option[Int]
  pub last: Option[Int]
  pub total: Int

pub fn query[T](items: Array[T], needle: T) -> Matches
  forbids HeapAlloc

  Matches(found: items.contains?(needle), position: items.index_of(needle), last: items.last_index_of(needle), total: items.count(needle))

pub fn edges[T](items: Array[T], part: Array[T]) -> Int
  forbids HeapAlloc

  let first = items.starts_with?(part)
  let last = items.ends_with?(part)
  if first and last
    3
  else
    if first
      1
    else
      if last
        2
      else
        0
"#,
    )
    .unwrap();
    edit_dependency(&app, "search", Some(("../search", "*"))).unwrap();
    fs::write(
        app.join("src/main.panda"),
        r#"use search.query
use search.edges
use std.text

type Status
  Open
  Closed

type Id = Int
type Label = String
alias Pixel = Int[0..=255]

fn report[T](items: Array[T], needle: T)
  uses Console

  let hits = query(items, needle)
  if hits.found
    do print(1)
  else
    do print(0)
  match hits.position
    Some(index) -> do print(index)
    None -> do print(-1)
  match hits.last
    Some(index) -> do print(index)
    None -> do print(-1)
  do print(hits.total)

fn change(mut items: Array[String]) -> Array[String]
  items.fill!("new")
  ["old"]

fn rewrite(mut items: Array[String]) -> String
  items.fill!("new")
  "old"

fn main()
  fails InputError, text.TextError
  uses Console

  mut items = ["old", "old", "other"]
  do print(items.count(rewrite(mut items)))
  if items.contains?("new") and "older".contains?("old")
    do print("old".scalars().count())
  mut changed = ["old", "x"]
  if changed.starts_with?(change(mut changed)) and changed.ends_with?(["new"])
    do print(4)
  let nans = [0.0 / 0.0]
  do print(edges(nans, nans))
  do print(edges([1.0, -0.0], [0.0]))
  do print(edges([0.10d, 0.2d], [0.1d]))
  do print(edges([Closed, Open, Closed], [Closed]))
  do print(edges([Id(3)], [Id(3)]))
  do report(nans, 0.0 / 0.0)
  do report(Array[String](), "")
  do report(["", "x", ""], "")
  do report([Int.min, 0, Int.max, Int.max], Int.max)
  do report([1.25, -0.0, 0.0], 0.0)
  do report([0.1d, 0.01d, 0.10d], 0.10d)
  do report([false, true, false], false)
  do report([Closed, Open, Open], Open)
  do report([Id(8), Id(7)], Id(7))
  do report([Label("a"), Label("b")], Label("b"))
  let pixels: Array[Pixel] = [0, 255, 255]
  do report(pixels, 255)
  for row in try text.lines(try do read_stdin())
    let words = row.words()
    for needle in ["a", "aa", "🐼", "é", "é", "a\0b", ""]
      do report(words, needle)
    for pattern in [Array[String](), ["a"], ["aa", "🐼"], ["🐼", "aa"], ["a", "aa", "🐼"], ["é"], ["é"], ["a\0b"], words]
      do print(edges(words, pattern))
"#,
    )
    .unwrap();
    let program = Program::build(work, app);
    let mut expected = String::from("2\n3\n4\n0\n2\n1\n3\n3\n");
    let report = |out: &mut String, first: i64, last: i64, count: usize| {
        writeln!(out, "{}\n{first}\n{last}\n{count}", u8::from(first >= 0)).unwrap();
    };
    // First and last index and count for each fixed example.
    for (first, last, count) in [
        (-1, -1, 0),
        (-1, -1, 0),
        (0, 2, 2),
        (2, 3, 2),
        (1, 2, 2),
        (0, 2, 2),
        (0, 2, 2),
        (1, 2, 2),
        (1, 1, 1),
        (1, 1, 1),
        (1, 2, 2),
    ] {
        report(&mut expected, first, last, count);
    }
    // Every sequence of up to four tokens, plus exact UTF-8 edge cases.
    let alphabet = ["a", "aa", "🐼"];
    let mut input = String::from("e\u{301} é a\0b 🐼 A 熊🐼 👩‍💻 a\n");
    for len in 0..=4 {
        for mut n in 0..alphabet.len().pow(len) {
            for _ in 0..len {
                input.push_str(alphabet[n % alphabet.len()]);
                input.push(' ');
                n /= alphabet.len();
            }
            input.push('\n');
        }
    }
    for row in input.lines() {
        let words: Vec<_> = row.split_whitespace().collect();
        for needle in ["a", "aa", "🐼", "é", "e\u{301}", "a\0b", ""] {
            let first = words.iter().position(|&word| word == needle);
            let last = words.iter().rposition(|&word| word == needle);
            let count = words.iter().filter(|&&word| word == needle).count();
            report(
                &mut expected,
                first.map_or(-1, |i| i as i64),
                last.map_or(-1, |i| i as i64),
                count,
            );
        }
        for pattern in [
            &[][..],
            &["a"],
            &["aa", "🐼"],
            &["🐼", "aa"],
            &["a", "aa", "🐼"],
            &["é"],
            &["e\u{301}"],
            &["a\0b"],
            &words,
        ] {
            let flags =
                u8::from(words.starts_with(pattern)) + 2 * u8::from(words.ends_with(pattern));
            writeln!(expected, "{flags}").unwrap();
        }
    }
    program.verify(input.as_bytes(), &expected, None);
}

#[test]
fn searches_preserve_borrowed_snapshots_without_allocating() {
    let source = r#"fn main()
  fails Bounds, InputError
  uses Console

  let needle = try do read_stdin()
  let items = Array(1024, needle)
  let before = items.view()
  if items.contains?(needle)
    do print(try items.index_of(needle).require(Bounds))
  do print(items.count(needle))
  do print(items.count("absent"))
  if items.starts_with?(items) and items.ends_with?(items)
    do print(try items.last_index_of(needle).require(Bounds))
  do print(try before.get(1023).require(Bounds))
"#;
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "search.panda", last_use)
            .unwrap()
            .execute_with_input("🐼".as_bytes(), &mut output)
            .unwrap();
        assert_eq!(output, "0\n1024\n0\n1023\n🐼\n".as_bytes());
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 2, "{report}");
        for metric in ["copiedBytes", "liveBlocks", "liveBytes"] {
            assert_eq!(memory[metric], 0, "{report}");
        }
    }
}

#[test]
fn integer_scans_borrow_the_array_without_retaining_it() {
    let source = "fn main()
  fails Bounds
  uses Console

  let items = Array(1024, 2)
  if items.contains?(2)
    do print(try items.index_of(2).require(Bounds))
  do print(items.count(2))
  let edge = Array(128, 2)
  if items.starts_with?(edge) and items.ends_with?(edge)
    do print(try items.last_index_of(2).require(Bounds))
  discard items.last_index_of(1)
  do print(edge.length())
  do print(items.length())";
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "search.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"0\n1024\n1023\n128\n1024\n");
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 2, "{report}");
        assert_eq!(memory["copiedBytes"], 0, "{report}");
        assert_eq!(memory["retains"], 0, "{report}");
        assert_eq!(memory["liveBytes"], 0, "{report}");
    }
}

#[test]
fn unsupported_equality_reports_the_call_without_widening_user_generics() {
    for (expression, element) in [
        ("[[1]].contains?([1])", "Array[Int]"),
        ("[[1]].last_index_of([1])", "Array[Int]"),
        ("[[1]].starts_with?([])", "Array[Int]"),
        ("[Some(1)].ends_with?([None])", "Option[Int]"),
        ("[Row(x: 1)].starts_with?([Row(x: 1)])", "Row"),
        ("ends?([[1]], [[1]])", "Array[Int]"),
        ("[Some(1)].index_of(None)", "Option[Int]"),
        ("[Row(x: 1)].count(Row(x: 1))", "Row"),
        ("occurrences([Row(x: 1)], Row(x: 1))", "Row"),
    ] {
        let source = format!(
            "type Row\n  x: Int\n\nfn occurrences[T](items: Array[T], value: T) -> Int\n  items.count(value)\n\nfn ends?[T](items: Array[T], part: Array[T])\n  items.ends_with?(part)\n\nfn main()\n  discard {expression}\n"
        );
        let err = check(&source).unwrap_err();
        let issue = err.json("search.panda");
        assert_eq!(err.code, Code::TYPE, "{issue}");
        assert_eq!(issue["constraint"], "equality", "{issue}");
        assert_eq!(issue["requested"], element, "{issue}");
        assert!(source[err.span.start..err.span.end].contains('.'));
        assert!(!issue.to_string().contains("$std"), "{issue}");
    }
    let err = check("fn equal?[T](a: T, b: T) => a == b\n").unwrap_err();
    assert_eq!(err.code, Code::TYPE);
}

#[test]
fn searches_infer_the_receiver_and_require_one_read() {
    for (call, code) in [
        ("items.count()", Code::ARITY),
        ("items.last_index_of()", Code::ARITY),
        ("items.starts_with?([1], [2])", Code::ARITY),
        ("items.ends_with?[Int]([1])", Code::ARITY),
        ("items.last_index_of(other_value: 1)", Code::LABEL),
        ("items.starts_with?(other_prefix: [1])", Code::LABEL),
        ("items.ends_with?(other_suffix: [1])", Code::LABEL),
        ("items.starts_with?([true])", Code::TYPE),
        ("items.ends_with?(1)", Code::TYPE),
        ("items.ends_with?(items.view())", Code::TYPE),
        ("items.starts_with?(mut items)", Code::MUTATION),
        ("items.ends_with?(take items)", Code::TAKE),
        ("items.index_of(1, 2)", Code::ARITY),
        ("items.index_of[Int](1)", Code::ARITY),
        ("items.contains?(other_value: 1)", Code::LABEL),
        ("items.count(\"abc\")", Code::TYPE),
        ("items.contains?(mut value)", Code::MUTATION),
        ("items.count(take value)", Code::TAKE),
        ("do items.count(1)", Code::PURE),
        ("items.view().count(1)", Code::UNKNOWN),
        ("Buffer(1, 1).index_of(1)", Code::UNKNOWN),
    ] {
        let source = format!("fn main()\n  mut items = [1]\n  mut value = 1\n  discard {call}\n");
        let err = check(&source).unwrap_err();
        assert_eq!(err.code, code, "{call}: {err:?}");
    }
    for (method, argument, result) in [
        ("contains?", "value: T", "Bool"),
        ("index_of", "value: T", "Option[Int]"),
        ("last_index_of", "value: T", "Option[Int]"),
        ("count", "value: T", "Int"),
        ("starts_with?", "prefix: Array[T]", "Bool"),
        ("ends_with?", "suffix: Array[T]", "Bool"),
    ] {
        let response = capabilities(Some(&format!("Array.{method}")));
        let item = &response.json["symbols"][0];
        assert_eq!(item["receiver"], "Array[T]");
        assert_eq!(
            item["signature"],
            format!("{method}({argument}) -> {result}")
        );
        assert_eq!(item["constraints"], json!(["T supports =="]));
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["fails"], json!([]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));
    }
}

#[test]
fn edits_preserve_nested_snapshots_and_roll_back_generic_calls_on_all_hosts() {
    let source = include_str!("../fixtures/array_edits.panda");
    let expected = concat!(
        "pear\n-1\n0.5\nplum\n4\n2\n",
        "2\ntea\n8\n1.25\ntea\n8\n1.25\n0\n",
        "plum\n4\n2\ntea\n8\n1.25\npear\n-1\n0.5\n",
        "tea\n8\n1.25\npear\n-1\n0.5\nplum\n4\n2\n",
        "present\n9\nempty\n1\n0\n",
    );
    Program::new(source).verify(b"", expected, None);
    for last_use in [false, true] {
        let mut output = Vec::new();
        let report = trace(source, "edits.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        // The saved order, the first rollback and the iterator copy 3,
        // 2 and 1 surviving rows. Reversing a snapshot and rolling back another
        // reorder each copy 3 rows. The tree retains one single-word row.
        assert_eq!(
            memory["copiedBytes"],
            ((3 + 2 + 1 + 3 + 3) * 5 + 1) * 8,
            "{report}"
        );
        assert_eq!(memory["liveBlocks"], 0, "{report}");
        assert_eq!(memory["liveBytes"], 0, "{report}");
    }
}

#[test]
fn shortening_preserves_snapshots_iterators_and_rollback_on_all_hosts() {
    let source = include_str!("../fixtures/array_shrink.panda");
    let input = "🐼".as_bytes();
    let expected = concat!(
        "2\ntea\n2\ntea\n",
        "🐼\n7\n1.25\ntea\n9\n2.5\n",
        "0\ntea\n0\n",
        "🐼\ntea\n🐼\n",
        "1\n2\n9\n",
    );
    Program::new(source).verify(input, expected, None);
    for last_use in [false, true] {
        let mut output = Vec::new();
        let report = trace(source, "shrink.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        // Keep two four-word rows, then one in the cancelled edit. The
        // literal detaches two integers and copies them again on growth.
        assert_eq!(memory["copiedBytes"], ((2 + 1) * 4 + 2 + 2) * 8, "{report}");
        assert_eq!(memory["liveBlocks"], 0, "{report}");
        assert_eq!(memory["liveBytes"], 0, "{report}");
    }
}

#[test]
fn rotate_handles_signed_distances_snapshots_and_rollback_on_all_hosts() {
    let source = r#"type Order
  mut rows: Array[Array[String]]

fn cancel[T](mut items: Array[T])
  fails Bounds

  items.rotate!(1)
  fail Bounds

fn main()
  fails Bounds
  uses Console

  mut items = Array[Int](capacity: 13)
  while items.length() <= 12
    for distance in [Int.min, -19, -8, -6, -2, -1, 0, 1, 2, 4, 6, 19, Int.max]
      mut shifted = items
      shifted.rotate!(distance)
      do print(shifted.length())
      for value in shifted
        do print(value)
    items.append!(items.length())

  mut order = Order(rows: [["tea"], ["pear"], ["plum"]])
  let saved = order.rows
  order.rows.rotate!(-1)
  match cancel(mut order.rows)
    Ok(_) -> do print("unexpected")
    Err(_) -> ()
  for row in order.rows
    do print(try row.first().require(Bounds))
  for row in saved
    do print(try row.first().require(Bounds))
"#;
    let mut expected = String::new();
    for size in 0..=12 {
        for distance in [i64::MIN, -19, -8, -6, -2, -1, 0, 1, 2, 4, 6, 19, i64::MAX] {
            writeln!(expected, "{size}").unwrap();
            let mut values: Vec<_> = (0..size).collect();
            if size > 0 {
                values.rotate_left(distance.rem_euclid(size) as usize);
            }
            for value in values {
                writeln!(expected, "{value}").unwrap();
            }
        }
    }
    expected.push_str("plum\ntea\npear\ntea\npear\nplum\n");
    Program::new(source).verify(b"", &expected, None);
    for last_use in [false, true] {
        let mut output = Vec::new();
        let report = trace(source, "rotate.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0, "{report}");
        assert_eq!(report["memory"]["liveBytes"], 0, "{report}");
    }
}

#[test]
fn edits_check_permissions_bounds_obligations_and_argument_labels() {
    for (call, code) in [
        ("items.reverse!(1)", Code::ARITY),
        ("items.rotate!()", Code::ARITY),
        ("items.rotate!(1, 2)", Code::ARITY),
        ("items.rotate![Int](1)", Code::ARITY),
        ("items.rotate!(other_distance: 1)", Code::LABEL),
        ("items.rotate!(true)", Code::TYPE),
        ("items.rotate!(mut other)", Code::MUTATION),
        ("items.rotate!(take other)", Code::TAKE),
        ("items.rotate!(try items.remove!(0))", Code::MUTATION),
        ("try items.rotate!(1)", Code::PROPAGATION),
        ("do items.rotate!(1)", Code::PURE),
        ("[1].rotate!(1)", Code::MUTATION),
        (
            "mut fixed = Buffer(2, 0)\n  fixed.rotate!(1)",
            Code::UNKNOWN,
        ),
        ("try items.swap!(0)", Code::ARITY),
        ("try items.swap!(other_first: 0, 0)", Code::LABEL),
        ("try items.swap!(0, other_second: 0)", Code::LABEL),
        ("try items.swap!(false, 0)", Code::TYPE),
        ("try items.swap!(0, true)", Code::TYPE),
        ("items.swap!(0, 1)", Code::UNHANDLED),
        ("try items.reverse!()", Code::PROPAGATION),
        ("try items.swap!(0, try items.remove!(0))", Code::MUTATION),
        (
            "mut fixed = Buffer(2, 0)\n  fixed.reverse!()",
            Code::UNKNOWN,
        ),
        ("discard items.pop!(1)", Code::ARITY),
        ("discard items.pop![Int]()", Code::ARITY),
        ("try items.truncate!()", Code::ARITY),
        ("try items.truncate!(0, 1)", Code::ARITY),
        ("try items.truncate![Int](1)", Code::ARITY),
        ("try items.truncate!(other_length: 0)", Code::LABEL),
        ("try items.truncate!(false)", Code::TYPE),
        ("try items.truncate!(mut other)", Code::MUTATION),
        ("try items.truncate!(take other)", Code::TAKE),
        ("items.truncate!(0)", Code::UNHANDLED),
        ("try items.truncate!(try items.remove!(0))", Code::MUTATION),
        ("items.clear!(0)", Code::ARITY),
        ("items.clear![Int]()", Code::ARITY),
        ("try items.clear!()", Code::PROPAGATION),
        ("do items.clear!()", Code::PURE),
        ("[1].clear!()", Code::MUTATION),
        ("try [1].truncate!(0)", Code::MUTATION),
        ("items.trim_last!(1)", Code::UNKNOWN),
        ("mut fixed = Buffer(2, 0)\n  fixed.clear!()", Code::UNKNOWN),
        ("try items.view().truncate!(0)", Code::MUTATION),
        (
            "mut fixed = Buffer(2, 0)\n  try fixed.truncate!(0)",
            Code::UNKNOWN,
        ),
        (
            "mut map = Map[Int, Int]()\n  try map.truncate!(0)",
            Code::UNKNOWN,
        ),
        ("discard try items.remove!()", Code::ARITY),
        ("try items.insert!(0)", Code::ARITY),
        ("discard try items.remove!(other_index: 0)", Code::LABEL),
        ("try items.insert!(other_index: 0, 1)", Code::LABEL),
        ("try items.insert!(0, other_value: 1)", Code::LABEL),
        ("discard try items.remove!(false)", Code::TYPE),
        ("try items.insert!(0, true)", Code::TYPE),
        ("try items.insert!(0, mut other)", Code::MUTATION),
        ("try items.insert!(0, take other)", Code::TAKE),
        ("discard items.remove!(0)", Code::UNHANDLED),
        ("items.insert!(0, 1)", Code::UNHANDLED),
        ("discard try items.pop!()", Code::PROPAGATION),
        ("items.trim_last!()", Code::UNKNOWN),
        ("discard [1].pop!()", Code::MUTATION),
        (
            "try items.insert!(0, try items.pop!().require(Bounds))",
            Code::MUTATION,
        ),
        (
            "discard try items.remove!(try items.remove!(0))",
            Code::MUTATION,
        ),
        ("mut bytes: Array[Byte] = []", Code::TYPE),
        (
            "mut bytes = Buffer[Byte](1, 0)\n  try bytes.insert!(0, 1)",
            Code::UNKNOWN,
        ),
    ] {
        let source =
            format!("fn main()\n  fails Bounds\n\n  mut items = [1]\n  mut other = 2\n  {call}\n");
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, code, "{source} {error:?}");
        assert!(!error.message.contains("$std"), "{error:?}");
    }
    for call in [
        "discard items.pop!()",
        "try items.truncate!(0)",
        "items.clear!()",
        "discard try items.remove!(0)",
        "try items.insert!(1, 2)",
        "items.reverse!()",
        "items.rotate!(1)",
        "try items.swap!(0, 0)",
    ] {
        let body = format!("fn main()\n  fails Bounds\n\n  let items = [1]\n  {call}\n");
        assert_eq!(check(&body).unwrap_err().code, Code::MUTATION);
        let borrowed = body.replace(
            "let items = [1]",
            "mut items = [1]\n  let view = items.view()",
        );
        let source = format!("{borrowed}  discard view.length()\n");
        assert_eq!(check(&source).unwrap_err().code, Code::BORROW, "{source}");
    }
}

#[test]
fn slice_checks_half_open_bounds_and_preserves_values_on_all_hosts() {
    let source = include_str!("../fixtures/array_slice.panda");
    let points = [i64::MIN, -1, 0, 1, 2, 3, 4, 5, 1 << 32, i64::MAX];
    let mut expected = String::new();
    for values in [&[][..], &[10, 20, 30, 40]] {
        for start in points {
            for end in points {
                if start < 0 || start > end || end > values.len() as i64 {
                    expected.push_str("-1\n");
                } else {
                    let part = &values[start as usize..end as usize];
                    writeln!(expected, "{}", part.len()).unwrap();
                    for value in part {
                        writeln!(expected, "{value}").unwrap();
                    }
                }
            }
        }
    }
    expected.push_str("🐼\nlast\nnew\n🐼\nfull\npart\n2\n");
    let input = "🐼".as_bytes();
    Program::new(source).verify(input, &expected, None);
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "slice.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        assert_eq!(report["memory"]["liveBlocks"], 0, "{report}");
        assert_eq!(report["memory"]["liveBytes"], 0, "{report}");
    }
}

#[test]
fn slice_infers_the_element_and_requires_two_labeled_indices() {
    for (call, code) in [
        ("items.slice()", Code::ARITY),
        ("items.slice(from: 0)", Code::ARITY),
        ("items.slice[Int](from: 0, to: 1)", Code::ARITY),
        ("items.slice(0, 1)", Code::LABEL),
        ("items.slice(to: 1, from: 0)", Code::LABEL),
        ("items.slice(from: 0, end: 1)", Code::LABEL),
        ("items.slice(from: false, to: 1)", Code::TYPE),
        ("items.slice(from: 0, to: true)", Code::TYPE),
        ("items.slice(from: mut i, to: 1)", Code::MUTATION),
        ("items.slice(from: 0, to: take i)", Code::TAKE),
        ("do items.slice(from: 0, to: 1)", Code::PURE),
        ("items.view().slice(from: 0, to: 1)", Code::UNKNOWN),
        ("Buffer(1, 0).slice(from: 0, to: 1)", Code::UNKNOWN),
    ] {
        let source = format!(
            "fn main()\n  fails Bounds\n\n  let items = [1]\n  mut i = 0\n  discard try {call}\n"
        );
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, code, "{call}: {error:?}");
        assert!(!error.message.contains("$std"), "{error:?}");
    }
    let error = check("fn main()\n  discard [1].slice(from: 0, to: 1)\n").unwrap_err();
    assert_eq!(error.code, Code::UNHANDLED);
    let report = capabilities(Some("Array.slice"));
    let item = &report.json["symbols"][0];
    assert_eq!(item["receiver"], "Array[T]");
    assert_eq!(
        item["signature"],
        "slice(*, from: Int, to: Int) -> Array[T]"
    );
    assert_eq!(item["fails"], json!(["Bounds"]));
    assert_eq!(item["uses"], json!([]));
    assert_eq!(item["forbids"], json!([]));
}

#[test]
fn slice_checks_bounds_before_reserving_and_shares_only_full_ranges() {
    let source = r#"fn main()
  fails Bounds
  uses Console

  let items = Array(1024, "row")
  match items.slice(from: Int.min, to: Int.max)
    Ok(_) -> do print(-1)
    Err(_) -> ()
  let full = try items.slice(from: 0, to: 1024)
  let part = try items.slice(from: 256, to: 768)
  do print(part.length())
  do print(full.length())
  do print(items.length())
"#;
    for last_use in [true, false] {
        let mut output = vec![];
        let report = trace(source, "slice.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"512\n1024\n1024\n");
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 2, "{report}");
        for key in ["poolHits", "copiedBytes", "liveBlocks", "liveBytes"] {
            assert_eq!(memory[key], 0, "{report}");
        }
    }
}

#[test]
fn optional_lookups_keep_full_width_rows_usable_across_collections() {
    let source = include_str!("../fixtures/wide_lookups.panda");
    let program = Program::new(source);
    program.verify("键🐼".as_bytes(), "2\n键🐼\ntrue\ntrue\n", None);

    // Both a user field and an embedded Option tag count toward the layout
    // budget of an enclosing record, including when that record is optional.
    let declarations = source.split_once("fn pair").unwrap().0;
    for fields in ["item: Wide\n  extra: Int", "item: Option[Wide]"] {
        let invalid = format!(
            "{declarations}type TooWide\n  {fields}\n\nfn read(x: Option[TooWide]) => ()\n"
        );
        let error = check(&invalid).unwrap_err();
        assert_eq!(error.code, Code::TYPE);
        assert!(error.message.contains("128-scalar"), "{error:?}");
    }
}

#[test]
fn private_collection_reads_preserve_the_public_nesting_limit() {
    let source = format!(
        "alias Item = {}String{}\n\n{}",
        "Option[".repeat(64),
        "]".repeat(64),
        r#"fn probe[T](rows: Array[T])
  discard rows.get(0)

fn main()
  uses Console

  let absent: Item = None
  let nested: Item = Some(None)
  mut items = [absent, nested]
  let original = items
  items.rotate!(1)
  for item in items
    do print(item.some?())
  for item in original
    do print(item.some?())
  mut table = Map[Int, Item]()
  table.set!(1, nested)
  let before = table
  table.set!(1, absent)
  for item in before.values()
    do print(item.some?())
  for item in table.values()
    do print(item.some?())
"#,
    );
    Program::new(&source).verify(b"", "true\nfalse\nfalse\ntrue\ntrue\nfalse\n", None);
    // The private 65th tag must never escape as a source-level Option.
    for call in [
        "items.get(0)",
        "items.first()",
        "table.value_at(0)",
        "table.get(1)",
        "table.replace!(1, absent)",
    ] {
        let invalid = format!("{source}  discard {call}\n");
        let error = check(&invalid).unwrap_err();
        assert_eq!(error.code, Code::TYPE);
        assert!(error.message.contains("nesting limit"), "{error:?}");
        assert!(error.span.start >= source.len(), "{call}: {error:?}");
    }
    // The generic body is checked again after the private lookup was interned.
    let error = check(&format!("{source}  probe(items)\n")).unwrap_err();
    assert!(error.message.contains("nesting limit"), "{error:?}");
    assert_eq!(&source[error.span.start..error.span.end], "get");
}

#[test]
fn exclusive_arrays_transfer_buffers_through_generics_and_options_on_all_hosts() {
    Program::new(include_str!("../fixtures/owned_array.panda")).verify(
        b"",
        "9\n9\n42\n2\n0\n255\nsame\n",
        None,
    );
}

#[test]
fn popping_a_buffer_can_test_the_tag_without_copying_the_payload() {
    let source = r#"fn main()
  uses Console

  let head = Buffer(2, "value")
  mut stack = [take head, Buffer(1, "end")]
  let top = stack.pop!()
  do print((take top).some?())
  do print(stack.pop!().none?())
  do print(stack.pop!().none?())
"#;
    Program::new(source).verify(b"", "true\nfalse\ntrue\n", None);
    for optimize in [true, false] {
        let report = trace(source, "popping.panda", optimize)
            .unwrap()
            .execute(Vec::new())
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["retains"], 0);
    }
}
