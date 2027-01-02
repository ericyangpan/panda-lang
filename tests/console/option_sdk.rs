use super::{Program, check, trace};

#[test]
fn option_queries_inspect_only_the_outer_variant_and_evaluate_the_fallback_once() {
    let source = r#"fn fallback(mut calls: Array[Int]) -> Int
  calls.append!(1)
  calls.length()

fn reject() -> Int
  fails Bounds

  fail Bounds

fn strict(item: Option[Int]) -> Int
  fails Bounds

  item.value_or(try reject())

fn main()
  uses Console

  mut calls: Array[Int] = []
  let present = Some(0)
  let absent: Option[Int] = None
  do print(present.value_or(fallback(mut calls)))
  do print(absent.value_or(fallback(mut calls)))
  do print(calls.length())
  match strict(present)
    Ok(_) -> do print("skipped")
    Err(_) -> do print("failed")
  let nested: Option[Option[Int]] = Some(None)
  do print(nested.some?())
  do print(nested.none?())
  let inner = nested.value_or(Some(7))
  do print(inner.some?())
  do print(inner.none?())
  do print(inner.value_or(8))
  let missing: Option[Option[Int]] = None
  do print(missing.value_or(Some(7)).value_or(8))
  do print(missing.value_or(None).none?())
"#;
    let expected = "0\n2\n2\nfailed\ntrue\nfalse\nfalse\ntrue\n8\n7\ntrue\n";
    Program::new(source).verify(b"", expected, None);
}

#[test]
fn option_defaults_share_nested_storage_until_either_result_is_written() {
    let source = r#"fn select[T](item: Option[T], fallback: T) -> T
  forbids HeapAlloc

  discard item.some?()
  discard item.none?()
  item.value_or(fallback)

fn main()
  fails Bounds, InputError
  uses Console

  let input = try do read_stdin()
  let items: Array[Option[Array[String]]] = [Some([input])]
  let fallback = ["spare"]
  mut hit = select(items.get(0), None).value_or(fallback)
  mut miss = select(items.get(1), Some(fallback)).value_or([])
  try hit.set!(0, "changed hit")
  try miss.set!(0, "changed miss")
  do print(hit.first().value_or(""))
  do print(miss.first().value_or(""))
  do print(items.first().value_or(None).value_or([]).first().value_or(""))
  do print(fallback.first().value_or(""))
"#;
    let input = "🐼".as_bytes();
    let expected = "changed hit\nchanged miss\n🐼\nspare\n";
    Program::new(source).verify(input, expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "option.panda", last_use)
            .unwrap()
            .execute_with_input(input, &mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        assert_eq!(memory["liveBlocks"], 0);
        assert_eq!(memory["liveBytes"], 0);
    }
}

#[test]
fn option_reads_keep_the_receiver_snapshot_without_allocating_or_copying() {
    let source = r#"fn clear(mut item: Option[Array[String]], other: Array[String]) -> Array[String]
  forbids HeapAlloc

  item = None
  other

fn main()
  uses Console

  mut item = Some(Array(128, "saved"))
  let other = Array(256, "default")
  do print(item.some?())
  let selected = item.value_or(clear(mut item, other))
  do print(item.none?())
  do print(selected.length())
  do print(item.value_or(other).length())
"#;
    let expected = "true\ntrue\n128\n256\n";
    Program::new(source).verify(b"", expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "snapshot.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 2, "{memory}");
        for metric in ["poolHits", "copiedBytes", "liveBlocks", "liveBytes"] {
            assert_eq!(memory[metric], 0, "{memory}");
        }
    }
}

#[test]
fn option_methods_enforce_receiver_payload_labels_arity_and_costs() {
    for (expr, reason) in [
        ("item.value_or(false)", "expected Int"),
        ("item.value_or(Some(2))", "expected Int"),
        ("item.value_or(other_fallback: 3)", "argument label"),
        ("item.value_or()", "expects 1 argument"),
        ("item.value_or(1, 2)", "expects 1 argument"),
        ("item.some?(1)", "expects 0 argument"),
        ("item.none?(1)", "expects 0 argument"),
        ("item.value_or[Int](1)", "infer their types"),
        ("try item.value_or(1)", "requires a fallible expression"),
        ("do item.some?()", "pure call"),
        ("[1].none?()", "unknown method"),
        ("[1].value_or(2)", "unknown method"),
    ] {
        let source = format!("fn main()\n  let item = Some(1)\n  discard {expr}\n");
        let issue = check(&source).unwrap_err();
        assert!(issue.message.contains(reason), "{expr}: {issue:?}");
    }
    let bad = "fn f() -> Int\n  forbids HeapAlloc\n  Some(1).value_or([2].length())";
    let issue = check(bad).unwrap_err();
    assert!(issue.message.contains("HeapAlloc"), "{issue:?}");
}

#[test]
fn require_points_to_the_method_or_incorrect_argument_label() {
    for (args, blamed, expected, actual) in [
        ("", "require", serde_json::json!(1), serde_json::json!(0)),
        (
            "Bounds, Bounds",
            "require",
            serde_json::json!(1),
            serde_json::json!(2),
        ),
        (
            "reason: Bounds",
            "reason",
            serde_json::json!("error"),
            serde_json::json!("reason"),
        ),
    ] {
        let source =
            format!("fn unwrap(x: Option[Int]) -> Int\n  fails Bounds\n  try x.require({args})");
        let error = check(&source).unwrap_err();
        assert_eq!(&source[error.span.start..error.span.end], blamed);
        let report = error.json("option.panda");
        assert_eq!(report["expected"], expected);
        assert_eq!(report["actual"], actual);
        if blamed == "reason" {
            assert_eq!(report["argument"], 0);
        }
    }
}
