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
        let report = trace(source, "math.panda", last_use)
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

#[test]
fn scalar_integer_contracts_link_only_the_required_panda_functions() {
    for (name, result, linked) in [
        ("midpoint", "Int", 2),
        ("clamp", "Int", 1),
        ("sign", "Int", 1),
        ("even?", "Bool", 1),
        ("odd?", "Bool", 2),
        ("gcd", "Int", 2),
        ("lcm", "Int", 3),
        ("ceil_div", "Int", 1),
        ("round_div_even", "Int", 2),
        ("pow", "Int", 2),
    ] {
        let id = format!("std.math.{name}");
        let catalog = capabilities(Some(&id));
        let symbols = catalog.json["symbols"].as_array().unwrap();
        assert_eq!(symbols.len(), 1);
        let item = &symbols[0];
        let (params, args, fails, marker) = if name == "pow" {
            assert_eq!(
                item["fails"],
                json!(["DivisionByZero", "InexactDivision", "Overflow"])
            );
            (
                "_ base: Int, _ exponent: Int",
                "base, exponent",
                "  fails DivisionByZero, InexactDivision, Overflow\n",
                "try ",
            )
        } else if matches!(name, "ceil_div" | "round_div_even") {
            assert_eq!(item["fails"], json!(["DivisionByZero", "Overflow"]));
            (
                "_ dividend: Int, _ divisor: Int",
                "dividend, divisor",
                "  fails DivisionByZero, Overflow\n",
                "try ",
            )
        } else if name == "midpoint" {
            assert_eq!(item["fails"], json!([]));
            ("_ a: Int, _ b: Int", "a, b", "", "")
        } else if name == "clamp" {
            assert_eq!(item["fails"], json!(["Bounds"]));
            (
                "_ value: Int, min: Int, max: Int",
                "value, min: min, max: max",
                "  fails Bounds\n",
                "try ",
            )
        } else if matches!(name, "gcd" | "lcm") {
            assert_eq!(item["fails"], json!(["Overflow"]));
            (
                "_ left: Int, _ right: Int",
                "left, right",
                "  fails Overflow\n",
                "try ",
            )
        } else {
            assert_eq!(item["fails"], json!([]));
            ("_ value: Int", "value", "", "")
        };
        assert_eq!(item["name"], id);
        assert_eq!(item["kind"], "function");
        assert_eq!(item["signature"], format!("{name}({params}) -> {result}"));
        assert_eq!(item["uses"], json!([]));
        assert_eq!(item["forbids"], json!(["HeapAlloc"]));

        let source = format!(
            "use {id}
fn scalar({params}) -> {result}
{fails}  forbids HeapAlloc

  discard {marker}{name}({args})
  {marker}{name}({args})"
        );
        let checked = check(&source).unwrap();
        assert!(checked.hosts.is_empty());
        assert_eq!(checked.functions.len(), linked + 1, "{id}");
    }
}

#[test]
fn scalar_integer_math_rejects_wrong_types_labels_and_failure_handling() {
    for (call, code) in [
        ("math.midpoint(1, 2.0)", Code::TYPE),
        ("math.midpoint(1)", Code::ARITY),
        ("math.midpoint(a: 1, b: 2)", Code::LABEL),
        ("try math.midpoint(1, 2)", Code::PROPAGATION),
        ("math.clamp(0, min: 1, max: false)", Code::TYPE),
        ("math.clamp(0, min: 1)", Code::ARITY),
        ("math.clamp(0, 1, 2)", Code::LABEL),
        ("math.clamp(0, max: 1, min: 2)", Code::LABEL),
        ("math.clamp(0, min: 1, max: 2)", Code::UNHANDLED),
        ("try math.clamp(0, min: 1, max: 2)", Code::PROPAGATION),
        ("math.sign(true)", Code::TYPE),
        ("math.even?(1.0)", Code::TYPE),
        ("math.odd?(1d)", Code::TYPE),
        ("math.gcd(1, false)", Code::TYPE),
        ("math.ceil_div(1, 2.0)", Code::TYPE),
        ("math.round_div_even(1d, 2)", Code::TYPE),
        ("math.ceil_div(1, 2)", Code::UNHANDLED),
        ("math.round_div_even(1, 2)", Code::UNHANDLED),
        ("math.pow(1.0, 2)", Code::TYPE),
        ("math.pow(2, 3d)", Code::TYPE),
        ("math.pow(2)", Code::ARITY),
        ("math.pow(base: 2, exponent: 3)", Code::LABEL),
        ("math.pow(2, 3)", Code::UNHANDLED),
        ("math.lcm(1)", Code::ARITY),
        ("math.even?(value: 2)", Code::LABEL),
        ("math.gcd(left: 1, right: 2)", Code::LABEL),
        ("math.gcd(6, 3)", Code::UNHANDLED),
        ("math.lcm(6, 3)", Code::UNHANDLED),
        ("try math.sign(2)", Code::PROPAGATION),
        ("try math.lcm(2, 3)", Code::PROPAGATION),
    ] {
        let source = format!("use std.math\nfn main()\n  discard {call}");
        assert_eq!(check(&source).unwrap_err().code, code, "{call}");
    }
    for fails in [
        "Overflow, DivisionByZero",
        "Overflow, InexactDivision",
        "DivisionByZero, InexactDivision",
    ] {
        let source =
            format!("use std.math\nfn main()\n  fails {fails}\n\n  discard try math.pow(2, 3)");
        assert_eq!(
            check(&source).unwrap_err().code,
            Code::PROPAGATION,
            "{fails}"
        );
    }
    for name in ["ceil_div", "round_div_even"] {
        for fails in ["DivisionByZero", "Overflow"] {
            let source = format!(
                "use std.math\nfn main()\n  fails {fails}\n\n  discard try math.{name}(1, 2)"
            );
            assert_eq!(
                check(&source).unwrap_err().code,
                Code::PROPAGATION,
                "{source}"
            );
        }
    }
}

#[test]
fn integer_quotients_match_wide_arithmetic_on_all_hosts() {
    use std::fmt::Write;
    let values = [
        i64::MIN,
        i64::MIN + 1,
        -(1 << 62) - 1,
        -(1 << 62),
        -(1 << 62) + 1,
        -(1 << 53) - 1,
        -7,
        -5,
        -3,
        -2,
        -1,
        0,
        1,
        2,
        3,
        5,
        7,
        (1 << 53) + 1,
        (1 << 62) - 1,
        1 << 62,
        (1 << 62) + 1,
        i64::MAX - 1,
        i64::MAX,
    ];
    let program = Program::new(&format!(
        r#"use std.math
  ceil_div
  round_div_even

fn even?(_ n: Int) => false

fn show(_ result: Result[Int, DivisionByZero | Overflow])
  uses Console

  match result
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
    Err(DivisionByZero) -> do print("DivisionByZero")

fn main()
  uses Console

  let values = {values:?}
  for a in values
    for b in values
      do show(ceil_div(a, b))
      do show(round_div_even(a, b))
"#,
    ));
    let mut expected = String::new();
    for a in values {
        for b in values {
            if b == 0 {
                expected.push_str("DivisionByZero\nDivisionByZero\n");
                continue;
            }
            // Work on unsigned magnitudes in a wider type. Doubling the
            // remainder and negating either signed limit are both exact.
            let n = i128::from(a).abs();
            let d = i128::from(b).abs();
            let negative = (a < 0) != (b < 0);
            let (q, r) = (n / d, n % d);
            let ceil = if negative { -q } else { q + i128::from(r != 0) };
            let nearest = q + i128::from(2 * r > d || 2 * r == d && q % 2 == 1);
            for value in [ceil, if negative { -nearest } else { nearest }] {
                match i64::try_from(value) {
                    Ok(value) => writeln!(expected, "{value}").unwrap(),
                    Err(_) => expected.push_str("Overflow\n"),
                }
            }
        }
    }
    program.verify(b"", &expected, None);
}

#[test]
fn scalar_integer_edges_and_sdk_names_are_consistent_on_all_hosts() {
    use std::fmt::Write;
    // These application names must not capture calls inside the library.
    let mut source = String::from(
        r#"use std.math

type abs = Int

type gcd
  value: Int

fn even?(_ n: Int) => false

fn power(_ base: Int, _ exponent: Int)
  uses Console

  match math.pow(base, exponent)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")
    Err(DivisionByZero) -> do print("DivisionByZero")
    Err(InexactDivision) -> do print("InexactDivision")

fn show(_ result: Result[Int, Overflow])
  uses Console

  match result
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("Overflow")

fn sample(_ a: Int, _ b: Int)
  uses Console

  match math.clamp(math.midpoint(a, b), min: a, max: b)
    Ok(value) -> do print(value)
    Err(Bounds) -> do print("Bounds")
  do print(math.sign(a))
  do print(math.even?(a))
  do print(math.odd?(a))
  do show(math.gcd(a, b))
  do show(math.lcm(a, b))

fn main()
  uses Console

"#,
    );
    let mut expected = String::new();
    let (low, high) = (i64::MIN, i64::MAX);
    for (a, b, gcd, lcm) in [
        (0, 0, Some(0), Some(0)),
        (0, low, None, Some(0)),
        (low, 0, None, Some(0)),
        (low, low, None, None),
        (low, -1, Some(1), None),
        (low, 1, Some(1), None),
        (low, -6, Some(2), None),
        (high, low, Some(1), None),
        (high, high, Some(high), Some(high)),
        (-high, high, Some(high), Some(high)),
        (-21, 6, Some(3), Some(42)),
        (21, -6, Some(3), Some(42)),
        (-21, -6, Some(3), Some(42)),
        (
            3_037_000_499,
            3_037_000_500,
            Some(1),
            Some(9_223_372_033_963_249_500),
        ),
        (3_037_000_501, 3_037_000_500, Some(1), None),
        // Consecutive Fibonacci numbers exercise a long remainder chain.
        (
            7_540_113_804_746_346_429,
            4_660_046_610_375_530_309,
            Some(1),
            None,
        ),
    ] {
        writeln!(source, "  do sample({a}, {b})").unwrap();
        if a <= b {
            let mean = (i128::from(a) + i128::from(b)).div_euclid(2);
            writeln!(expected, "{mean}").unwrap();
        } else {
            expected.push_str("Bounds\n");
        }
        writeln!(expected, "{}\n{}\n{}", a.signum(), a % 2 == 0, a % 2 != 0).unwrap();
        for value in [gcd, lcm] {
            match value {
                Some(n) => writeln!(expected, "{n}").unwrap(),
                None => expected.push_str("Overflow\n"),
            }
        }
    }
    for (base, exponent, result) in [
        (0, 0, "1"),
        (0, high, "0"),
        (0, low, "DivisionByZero"),
        (1, low, "1"),
        (-1, low, "1"),
        (-1, low + 1, "-1"),
        (-1, high, "-1"),
        (-2, -2, "InexactDivision"),
        (low, low, "InexactDivision"),
        (low, 0, "1"),
        (low, 1, "-9223372036854775808"),
        (high, 1, "9223372036854775807"),
        (low, 2, "Overflow"),
        (-2, 63, "-9223372036854775808"),
        (2, 63, "Overflow"),
        (-2, 64, "Overflow"),
        (2, high, "Overflow"),
        (-3, 5, "-243"),
        (-3, 6, "729"),
        (3_037_000_499, 2, "9223372030926249001"),
        (3_037_000_500, 2, "Overflow"),
    ] {
        writeln!(source, "  do power({base}, {exponent})").unwrap();
        writeln!(expected, "{result}").unwrap();
    }
    Program::new(&source).verify(b"", &expected, None);
    for optimized in [false, true] {
        let mut output = Vec::new();
        let profile = trace(&source, "math.panda", optimized)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        for counter in [
            "allocations",
            "poolHits",
            "heapBytes",
            "copiedBytes",
            "retains",
        ] {
            assert_eq!(profile["memory"][counter], 0, "{counter}");
        }
    }
}

#[test]
fn midpoint_and_clamp_match_wide_arithmetic_and_propagate_bounds_on_all_hosts() {
    use std::fmt::Write;
    let values = [
        i64::MIN,
        i64::MIN + 1,
        -3,
        -2,
        -1,
        0,
        1,
        2,
        3,
        i64::MAX - 1,
        i64::MAX,
    ];
    let program = Program::new(&format!(
        r#"use std.math
  midpoint
  clamp

fn main()
  fails Bounds
  uses Console

  let values = {values:?}
  for a in values
    for b in values
      do print(midpoint(a, b))
      for n in values
        match clamp(n, min: a, max: b)
          Ok(value) -> do print(value)
          Err(Bounds) -> do print("Bounds")
  do print(try clamp(0, min: Int.max, max: Int.min))
"#,
    ));
    let mut expected = String::new();
    for a in values {
        for b in values {
            let mean = (i128::from(a) + i128::from(b)).div_euclid(2);
            writeln!(expected, "{mean}").unwrap();
            for n in values {
                if a <= b {
                    writeln!(expected, "{}", n.clamp(a, b)).unwrap();
                } else {
                    expected.push_str("Bounds\n");
                }
            }
        }
    }
    program.verify(b"", &expected, Some("main failed: Bounds"));
}
