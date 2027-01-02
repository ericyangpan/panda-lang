use super::{check, rejected};
use panda_lang::Code;

#[test]
fn the_separator_is_unique_nonempty_and_local_to_the_declaration() {
    for (params, reason) in [
        ("*", "followed by a parameter"),
        ("x: Int, *,", "followed by a parameter"),
        ("* x: Int", "followed by a parameter"),
        ("*, a: Int, *, b: Int", "one '*'"),
        ("_ data: Int", "remove '_'"),
        ("mut _ data: Int", "remove '_'"),
        (
            "id first: Int, *, id last: Int",
            "duplicate parameter label",
        ),
        ("mut x: Int = 0", "read-only"),
        ("*, take x: Int = 0", "read-only"),
        ("x: Int = 0, y: Int", "after a default"),
        ("x: Int = 0, *, y: Int", "after a default"),
    ] {
        rejected(&format!("fn f({params}) => ()\n"), reason);
    }
    for (call, reason) in [
        ("f(1, *, size: 2)", "belongs in a declaration"),
        ("f(1, _, size: 2)", "skip defaults"),
        ("f(1,, size: 2)", "skip defaults"),
        ("f(1, size: _)", "skip defaults"),
    ] {
        rejected(
            &format!("fn f(x: Int, step: Int = 1, *, size: Int = 10) => ()\nfn main()\n  {call}\n"),
            reason,
        );
    }
    check("fn main()\n  let pair = fn(named, other) => named > 0 and other > 0\n  discard pair(named: 1, 2)\n").unwrap();
}

#[test]
fn arguments_advance_in_order_and_never_guess_a_parameter_by_type() {
    let source = "fn copy(from source: Int, to target: Int, offset: Int = 0, *, safe: Bool = true) => ()\nfn main()\n  ";
    for call in [
        "copy(1, 2)",
        "copy(1, to: 2, 3)",
        "copy(from: 1, 2, safe: false)",
        "copy(from: 1, to: 2, offset: 3, safe: true)",
    ] {
        check(&format!("{source}{call}\n")).unwrap();
    }
    for (call, code) in [
        ("copy(1)", Code::ARITY),
        ("copy(1, 2, 3, safe: true, 4)", Code::ARITY),
        ("copy(1, 2, false)", Code::TYPE),
        ("copy(1, 2, 3, false)", Code::LABEL),
        ("copy(1, 2, missing: 3)", Code::LABEL),
        ("copy(1, 2, safe: true, offset: 3)", Code::LABEL),
        ("copy(1, 2, safe: true, safe: true)", Code::LABEL),
        ("copy(source: 1, 2)", Code::LABEL),
        ("copy(to: 2, from: 1)", Code::LABEL),
        ("copy(1, safe: true)", Code::LABEL),
    ] {
        let err = check(&format!("{source}{call}\n")).unwrap_err();
        assert_eq!(err.code, code, "{call}: {err:?}");
    }
    check("fn f(a: Int = 1, b: Int = 2, c: Int = 3) => ()\nfn main()\n  f(b: 5, 6)\n").unwrap();
    rejected("fn f(x: Option[Int]) => ()\nfn main()\n  f()", "expects 1");
}

#[test]
fn defaults_are_checked_at_definition_even_without_omissions_or_instantiations() {
    for (source, reason) in [
        (
            "fn f(x: Int, y: Int = x) => ()",
            "not a compile-time constant",
        ),
        (
            "fn get() -> Int => 3\nfn f(x: Int = get()) => ()",
            "constant",
        ),
        ("fn f(x: Int = 1 / 2) => ()\nfn main()\n  f(1)", "inexact"),
        ("fn f[T](value: T = 1) => ()", "default for"),
        ("fn f[T](value: T, *, x: Bool = 1) => ()", "must be Bool"),
        (
            "fn f(x: Float = 9007199254740993) => ()",
            "represented exactly",
        ),
        (
            "alias Pixel = Int[0..=255]\nfn f(x: Pixel = 256) => ()",
            "outside",
        ),
        (
            "fn main()\n  let x = 1\n  let f = fn(y = x) => y",
            "not a compile-time constant",
        ),
        (
            "fn main()\n  let f = fn(*, x: Bool = 1) => x",
            "must be Bool",
        ),
        ("type E\n  A(n: Int = 2)\n  B", "without defaults"),
    ] {
        rejected(source, reason);
    }
    check("alias Pixel = Int[0..=255]\nfn f(x: Pixel = 255, y: Decimal = 7, z: Float = 2, u: Unit = ()) => ()\nfn main()\n  f()\n").unwrap();
}

#[test]
fn label_requirements_and_evaluated_defaults_are_interface_contracts() {
    let decl = "interface Reader\n  fn read(*, at index: Int = 1 + 2) -> Int\ntype Page\n  n: Int\nextend Page as Reader\n  fn read(";
    let source = |params: &str| format!("{decl}{params}) -> Int => position\n");
    check(&source("*, at position: Int = 3")).unwrap();
    for params in [
        "at position: Int = 3",
        "*, position: Int = 3",
        "*, at position: Int = 4",
        "*, at position: Int",
    ] {
        rejected(&source(params), "preserve parameter labels");
    }
}

#[test]
fn access_markers_and_labels_are_independent() {
    let head = "fn write(*, mut to target: Int, take from input: Int, count: Int = 1)\n  target = input\nfn main()\n  mut x = 1\n  let y = 2\n  ";
    check(&format!("{head}write(to: mut x, from: take y)\n")).unwrap();
    for call in [
        "write(to: x, from: take y)",
        "write(to: mut x, from: y)",
        "write(mut x, from: take y)",
        "write(to: mut x, take y)",
    ] {
        assert!(check(&format!("{head}{call}\n")).is_err(), "{call}");
    }
}

#[test]
fn scalar_collection_and_variant_inputs_have_stable_external_labels() {
    let source = r#"type Pixel = Int[0..=255]

type Shape
  Circle(*, radius: Int)
  Square(side: Int)
  Point(x: Int, y: Int)

fn area(shape: Shape) -> Int
  match shape
    Circle(radius: r) -> r
    Square(side: s) -> s
    Point(x: n, y: _) -> n

fn read(data: Result[Int, Bounds]) -> Int
  match data
    Ok(value: n) -> n
    Err(error: _) -> 0

fn main()
  discard Pixel(value: 42)
  discard Decimal(value: 2)
  let zeros = Array(count: 3, initial: 0)
  let buf = Buffer(items: zeros)
  let items = Array(buffer: take buf)
  discard items.get(index: 0)
  discard area(Circle(radius: 3))
  discard area(Square(2))
  discard area(Square(side: 2))
  discard area(Point(x: 1, y: 2))
  discard read(Ok(value: 3))
  discard read(Err(error: Bounds))
  let n = Some(value: 1)
  match n
    Some(value: _) -> ()
    None -> ()
"#;
    check(source).unwrap();
    rejected(
        &source.replace("Point(x: Int, y: Int)", "Point(x: Int, *, y: Int)"),
        "multi-field variant",
    );
    for (valid, invalid) in [
        ("radius: 3", "3"),
        ("radius: r", "r"),
        ("side: s", "radius: s"),
        ("x: 1, y: 2", "1, 2"),
        ("value: 3", "error: 3"),
        ("error: _", "value: _"),
        ("initial: 0", "items: 0"),
        ("value: 42", "channel: 42"),
        ("value: 2", "integer: 2"),
        ("index: 0", "item: 0"),
    ] {
        let err = check(&source.replace(valid, invalid)).unwrap_err();
        assert_eq!(err.code, Code::LABEL, "{invalid}: {err:?}");
    }
}

#[test]
fn diagnostics_for_defaults_use_supplied_indices_and_eligible_labels() {
    let head = "fn f(a: Int = 1, b: Int = 2, *, c: Int = 3) => ()\nfn main()\n  ";
    let error = |call: &str| {
        check(&format!("{head}{call}\n"))
            .unwrap_err()
            .json("test.panda")
    };
    let report = error("f(b: 4, d: 5)");
    assert_eq!(report["argument"], 1);
    assert_eq!(report["actual"], "d");
    assert_eq!(report["remainingLabels"], serde_json::json!(["c"]));
    assert_eq!(error("f(c: mut 1)")["argument"], 0);
}

#[test]
fn allocation_costs_belong_to_the_call_that_materializes_the_default() {
    let signature =
        "fn width(items: Array[Int] = [1, 2]) -> Int\n  forbids HeapAlloc\n\n  items.length()\n";
    let caller = "fn size(row: Array[Int]) -> Int\n  forbids HeapAlloc\n\n  ";
    check(&format!("{signature}{caller}width(row)\n")).unwrap();
    rejected(
        &format!("{signature}{caller}width()\n"),
        "array literal may allocate",
    );
}
