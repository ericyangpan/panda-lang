use super::Program;
use panda_lang::{Code, check, project::capabilities, trace};
use serde_json::json;

#[test]
fn reduction_contracts_match_the_calls_and_catalog() {
    for (name, output, fails) in [
        ("sum", "Int", json!(["Overflow"])),
        ("product", "Int", json!(["Overflow"])),
        ("minimum", "Option[Int]", json!([])),
        ("maximum", "Option[Int]", json!([])),
    ] {
        let id = format!("std.math.{name}");
        let catalog = capabilities(Some(&id));
        let symbols = &catalog.json["symbols"];
        assert_eq!(symbols.as_array().unwrap().len(), 1);
        let item = &symbols[0];
        assert_eq!(item["name"], id);
        assert_eq!(item["kind"], "function");
        assert_eq!(
            item["signature"],
            format!("{name}(_ items: Array[Int]) -> {output}")
        );
        assert_eq!(item["fails"], fails);
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));

        let (failure, marker) = if output == "Int" {
            ("  fails Overflow\n", "try ")
        } else {
            ("", "")
        };
        let source = format!(
            "use {id}
fn reduce(_ xs: Array[Int]) -> {output}
{failure}  forbids HeapAlloc

  discard {marker}{name}(xs)
  {marker}{name}(xs)"
        );
        let checked = check(&source).unwrap();
        assert!(checked.hosts.is_empty());
        assert_eq!(checked.functions.len(), 2, "link just one copy of {id}");
    }
}

#[test]
fn reductions_reject_implicit_imports_bad_inputs_and_unhandled_failures() {
    for (call, code) in [
        ("math.sum([true])", Code::TYPE),
        ("math.product([1.0])", Code::TYPE),
        ("math.minimum(items.view())", Code::TYPE),
        ("math.maximum(3, 4)", Code::ARITY),
        ("math.minimum(items: [1])", Code::LABEL),
        ("math.min([1])", Code::ARITY),
        ("math.sum([1])", Code::UNHANDLED),
        ("math.product([1])", Code::UNHANDLED),
        ("try math.maximum([1])", Code::PROPAGATION),
    ] {
        let source = format!("use std.math\nfn main()\n  let items = [1]\n  discard {call}");
        let error = check(&source).unwrap_err();
        assert_eq!(error.code, code, "{call}: {error:?}");
    }
    for (source, code) in [
        ("fn main()\n  discard minimum([1])", Code::UNKNOWN),
        (
            "use std.math.sum\nuse std.math.sum\nfn main() => ()",
            Code::DUPLICATE,
        ),
        (
            "use std.math\nfn main()\n  let n: Int = math.minimum([1])",
            Code::TYPE,
        ),
        (
            "use std.math\nfn main()\n  discard try math.sum([1])",
            Code::PROPAGATION,
        ),
    ] {
        assert_eq!(check(source).unwrap_err().code, code, "{source}");
    }
}

#[test]
fn ordered_reductions_match_checked_integer_folds_on_all_hosts() {
    let program = Program::new(
        r#"use std.json
use std.math
  sum
  product
  minimum
  maximum

fn main()
  fails InputError, json.DecodeError
  uses Console

  let rows = try json.decode[Array[Array[Int]]](try do read_stdin())
  for row in rows
    match sum(row)
      Ok(value) -> do print(value)
      Err(_) -> do print("Overflow")
    match product(row)
      Ok(value) -> do print(value)
      Err(_) -> do print("Overflow")
    match minimum(row)
      Some(value) -> do print(value)
      None -> do print("None")
    match maximum(row)
      Some(value) -> do print(value)
      None -> do print("None")
"#,
    );
    let values = [i64::MIN, -2, -1, 0, 1, 2, i64::MAX];
    // Cover every input of at most three elements, including cancellation
    // after overflow and zero factors on either side of a failing product.
    let mut rows = vec![vec![]];
    for a in values {
        rows.push(vec![a]);
        for b in values {
            rows.push(vec![a, b]);
            for c in values {
                rows.push(vec![a, b, c]);
            }
        }
    }
    rows.extend([
        (-128..=128).collect(),
        (1..=20).collect(),
        (1..=21).collect(),
        vec![-2; 63],
        vec![2; 63],
    ]);
    let mut expected = String::new();
    for row in &rows {
        for (result, absent) in [
            (
                row.iter().copied().try_fold(0i64, i64::checked_add),
                "Overflow",
            ),
            (
                row.iter().copied().try_fold(1i64, i64::checked_mul),
                "Overflow",
            ),
            (row.iter().copied().min(), "None"),
            (row.iter().copied().max(), "None"),
        ] {
            match result {
                Some(n) => expected.push_str(&n.to_string()),
                None => expected.push_str(absent),
            }
            expected.push('\n');
        }
    }
    program.verify(&serde_json::to_vec(&rows).unwrap(), &expected, None);
}

#[test]
fn try_propagates_the_first_overflow_on_all_hosts() {
    let program = Program::new(
        r#"use std.math
use std.json

fn main()
  fails InputError, json.DecodeError, Overflow
  uses Console

  let items = try json.decode[Array[Int]](try do read_stdin())
  do print(try math.sum(items))
  do print(try math.product(items))
"#,
    );
    let failure = Some("main failed: Overflow");
    program.verify(b"[9223372036854775807,1,-1]", "", failure);
    program.verify(
        b"[4611686018427387904,2,0]",
        "4611686018427387906\n",
        failure,
    );
    program.verify(
        b"[0,4611686018427387904,2]",
        "4611686018427387906\n0\n",
        None,
    );
}

#[test]
fn reductions_leave_storage_unique_on_success_and_overflow() {
    let source = r#"use std.math

fn main()
  fails Bounds, Overflow
  uses Console

  mut items = Array(4096, 1)
  do print(try math.sum(items))
  do print(try math.product(items))
  do print(try math.minimum(items).require(Bounds))
  do print(try math.maximum(items).require(Bounds))
  try items.set!(0, Int.max)
  try items.set!(1, 2)
  match math.sum(items)
    Ok(_) -> do print("bad")
    Err(_) -> do print("Overflow")
  match math.product(items)
    Ok(_) -> do print("bad")
    Err(_) -> do print("Overflow")
  do print(try items.get(1).require(Bounds))
"#;
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "math.pnd", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, b"4096\n1\n1\n1\nOverflow\nOverflow\n2\n");
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 1);
        assert_eq!(memory["poolHits"], 0);
        assert_eq!(memory["copiedBytes"], 0);
        assert_eq!(memory["retains"], 0);
        assert_eq!(memory["inPlaceWrites"], 2);
        assert_eq!(memory["liveBlocks"], 0);
        assert_eq!(memory["liveBytes"], 0);
    }
}
