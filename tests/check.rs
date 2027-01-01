use panda_lang::{check, ir::Ty, ir::Type};

#[path = "check/costs.rs"]
mod costs;

fn rejected(source: &str, reason: &str) {
    let e = check(source).unwrap_err();
    assert!(
        e.message.contains(reason),
        "{}",
        e.render("test.panda", source)
    );
}

#[test]
fn result_storage_names_the_innermost_container_and_position() {
    for (ty, container, position) in [
        ("Array[R]", "Array", "element"),
        ("Map[String, Array[R]]", "Array", "element"),
        ("Map[String, R]", "Map", "value"),
        ("Map[R, String]", "Map", "key"),
        ("Buffer[R]", "Buffer", "element"),
        ("View[R]", "View", "element"),
        ("Option[R]", "Option", "argument"),
        ("R", "record", "field"),
    ] {
        let ty = ty.replace('R', "Result[Int, Overflow]");
        let source = format!("type Row\n  data: {ty}\n");
        let issue = check(&source).unwrap_err();
        let item = issue.json("row.panda");
        assert_eq!(item["code"], "E0301", "{ty}: {issue:?}");
        assert_eq!(item["container"], container, "{ty}");
        assert_eq!(item["position"], position);
        assert_eq!(item["constraint"], "storableValue");
        assert_eq!(item["requested"], "Result");
        assert_eq!(item["primary"]["startByte"], source.find("Result").unwrap());
        assert!(issue.message.contains(container) && issue.message.contains("Match"));
    }
    let issue = check("fn main()\n  let table = Map[String, Result[Int, Overflow]]()\n")
        .unwrap_err()
        .json("map.panda");
    assert_eq!(issue["container"], "Map");
    assert_eq!(issue["position"], "value");
}

#[test]
fn map_storage_is_private_and_key_constraints_survive_specialization() {
    rejected(
        "fn main()\n  let t = Map[Int, Bool]()\n  discard t.keys",
        "map storage is private",
    );
    rejected(
        "fn main()\n  let t = Map[Int, Bool]()\n  discard t.probe(1)",
        "unknown method",
    );
    rejected("fn main()\n  let t = Map[Array[Int], String]()", "map key");
    rejected(
        "fn main()\n  let t = Map[String, View[Int]]()",
        "cannot own a view",
    );
    rejected(
        "fn build[K](_ key: K) -> Map[K, Int] => Map[K, Int]()\nfn main()\n  discard build(2.5)",
        "map key",
    );
    rejected(
        "fn store(mut _ m: Map[String, Decimal])\n  forbids HeapAlloc\n  m.set!(\"x\", 1d)",
        "HeapAlloc",
    );
    check("fn get[K,V](_ m: Map[K,V], _ k: K) -> Option[V]\n  forbids HeapAlloc\n  m.get(k)")
        .unwrap();
}

#[test]
fn library_growth_is_checked_before_storage_optimizations() {
    rejected(
        "fn update(mut _ items: Array[Int])\n  forbids HeapAlloc\n  items.append!(4)",
        "HeapAlloc",
    );
    rejected(
        "fn main()\n  mut data = [1]\n  data.append!(false)",
        "expected Int",
    );
    rejected(
        "fn main()\n  let data = [1]\n  data.append!(2)",
        "immutable",
    );
    rejected(
        "fn main()\n  mut data = [1]\n  data.write_next!(2, -1)",
        "unknown method",
    );
    check("fn one[T](_ a: Array[T]) -> Option[T]\n  forbids HeapAlloc\n  a.first()").unwrap();
}

#[test]
fn arrays_enforce_their_element_and_ownership_contracts() {
    rejected(
        "fn bad(_ values: Array[View[Int]]) => ()",
        "cannot own a view",
    );
    rejected(
        "fn bad(_ values: Array[Array[Buffer[Byte]]]) => ()",
        "nested exclusive",
    );
    rejected(
        "fn bad(_ values: Array[Int, Int]) => ()",
        "one type argument",
    );
    rejected(
        "fn bad(_ values: Array[Decimal])\n  discard values.get(true)",
        "expected Int",
    );
    rejected(
        "type Point\n  n: Int\nfn bad(mut _ p: Array[Point])\n  fails Bounds\n  try p.set!(0, false)",
        "expected Point, found Bool",
    );
    rejected(
        "fn add[T](mut _ a: Array[T], _ v: T)\n  fails Bounds\n  try a.set!(0, v)\nfn main()\n  fails Bounds\n  mut a = [true]\n  try add(mut a, 1)",
        "expected Bool",
    );
    rejected(
        "fn bad(_ values: Array[Bool])\n  forbids HeapAlloc\n  let b = [values]",
        "HeapAlloc",
    );
    check("fn front[T](_ a: Array[T]) -> Option[T]\n  forbids HeapAlloc\n  a.get(0)").unwrap();
}

#[test]
fn signatures_cover_mutual_recursion_and_forward_calls() {
    let source = "fn main()
  uses Console

  do print(first(12))
fn first(_ x: Int) -> Int
  second(x)
fn second(_ x: Int) -> Int
  if x == 0
    first(1)
  else
    x";
    let module = check(source).unwrap();
    assert_eq!(module.functions[2].body[0].ty, Ty::Value(Type::Int));
    assert_eq!(module.functions[1].locals, [Type::Int]);
}

#[test]
fn names_and_types() {
    for (source, reason) in [
        ("fn f()\n  ()\nfn f()\n  ()", "duplicate function"),
        ("fn f(_ a: Bool, _ a: Int)\n  ()", "duplicate binding"),
        ("fn print()\n  ()", "built-in"),
        (
            "fn main()\n  uses Console\n\n  do print(x)",
            "unknown binding",
        ),
        ("fn f()\n  1", "must return Unit"),
        ("fn f() -> Int\n  true", "must return Int"),
        (
            "fn f(_ x: Int) -> Int\n  x\nfn main()\n  f()",
            "expects 1 argument",
        ),
        ("fn main()\n  print", "requires parentheses"),
        ("fn main()\n  f(1)", "unknown function"),
        (
            "fn f() -> Int\n  x\nfn main()\n  let x = 1",
            "unknown binding",
        ),
        ("fn f(_ x: Int)\n  x = 5", "immutable binding"),
        (
            "fn main()\n  mut x = 1\n  x = false",
            "expected Int, found Bool",
        ),
        (
            "fn main()\n  mut x = 1\n  if true\n    mut x = 2",
            "duplicate binding",
        ),
        (
            "fn main()\n  uses Console\n\n  if true\n    let a = 1\n  do print(a)",
            "unknown binding",
        ),
        (
            "fn main()\n  uses Console\n\n  do print([false])",
            "expected Int, Float, Decimal, Bool or String, found Array[Bool]",
        ),
        ("fn main()\n  while 1\n    ()", "expected Bool"),
        ("fn main()\n  if true\n    2", "requires else"),
        (
            "fn main()\n  if false\n    true\n  else\n    1",
            "incompatible branch",
        ),
        ("fn main()\n  true == 1", "expected Bool"),
        ("fn main()\n  1 < false", "expected Int"),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn immutable_write_links_to_declaration() {
    let source = "fn f()\n  fails Overflow\n  let remaining = 3\n  while remaining > 0\n    try remaining -= 1";
    let d = check(source).unwrap_err().render("a.panda", source);
    assert!(
        d.contains("a.panda:5:9: error: cannot assign to immutable binding"),
        "{d}"
    );
    assert!(d.contains("a.panda:3:7: note: immutable binding"), "{d}");
}

#[test]
fn external_effects_are_checked_at_every_call_boundary() {
    check(
        "fn show(_ x: Int)\n  uses Console\n  do print(x)\nfn main()\n  uses Console\n\n  do show(1)",
    )
    .unwrap();
    rejected("fn main()\n  uses Console\n\n  print(2)", "requires do");
    rejected(
        "fn f()\n  do print(1)\nfn main()\n  uses Console\n\n  do print(7)",
        "uses Console",
    );
    rejected(
        "fn show()\n  uses Console\n  do print(1)\nfn f()\n  do show()",
        "uses Console",
    );
    rejected(
        "fn f(_ x: Int) -> Int\n  x\nfn main()\n  uses Console\n\n  do print(do f(12))",
        "pure call",
    );
    rejected(
        "fn f()\n  uses Console\n  ()\nfn main()\n  f()",
        "requires do",
    );
}

#[test]
fn failure_is_distinct_from_console_access() {
    let source = "fn echo(_ n: Int) -> Int
  fails Overflow
  uses Console
  do print(n)
  try (n + 1)
fn forward() -> Int
  fails Overflow
  uses Console
  try do echo(1)
fn main()
  uses Console

  match do forward()
    Err(_) -> do print(-1)
    Ok(n) -> do print(n)";
    check(source).unwrap();
    rejected(&source.replace("try do echo", "try echo"), "requires do");
    rejected(&source.replace("try do echo", "do echo"), "unhandled");
    rejected(&source.replace("match do", "match"), "requires do");
    rejected(
        &source.replace("Err(_) -> do print(-1)", "Err(_) -> do print(n)"),
        "unknown binding",
    );
}

#[test]
fn overflow_cannot_be_ignored_or_implicitly_propagated() {
    for (source, reason) in [
        ("fn main()\n  1 + 1", "unhandled"),
        ("fn main()\n  let x = 1 - 1", "unhandled"),
        (
            "fn main()\n  uses Console\n\n  do print(1 * 1)",
            "unhandled",
        ),
        ("fn f() -> Int\n  try (2 + 3)", "fails Overflow"),
        ("fn f()\n  fail Overflow", "fails Overflow"),
        ("fn main()\n  try (1 + 1)", "fails Overflow"),
        (
            "fn f() -> Int\n  fails Overflow\n  try (1 * 2 + 3)",
            "unhandled",
        ),
        (
            "fn f()\n  fails Overflow\n  try do print(1)",
            "uses Console",
        ),
        ("fn f()\n  fails Overflow\n  try ()", "requires a fallible"),
        (
            "fn main()\n  match 1\n    Ok(x) -> x\n    Err(_) -> 0",
            "requires a fallible",
        ),
        (
            "fn main()\n  match 1 + 2\n    Ok(x) -> x\n    Err(_) -> true",
            "incompatible branch",
        ),
        (
            "fn f()\n  fails Overflow\n  fail Overflow\n  ()",
            "unreachable",
        ),
        (
            "fn f()\n  fails Overflow\n  ()\nfn main()\n  f()",
            "unhandled",
        ),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn a_failing_path_does_not_constrain_the_success_type() {
    let source = "fn checked(_ x: Int) -> Bool
  fails Overflow
  if x < 0
    fail Overflow
  else
    x == 0";
    check(source).unwrap();
    check("fn f() -> Int\n  fails Overflow\n  fail Overflow").unwrap();
}

#[test]
fn loop_hints_keep_exit_types_and_error_handling_local() {
    check("fn find(_ ready: Bool) -> Option[Int]\n  loop\n    if ready\n      break None\n    break Some(2)").unwrap();
    check("fn lookup(_ ready: Bool)\n  let answer = while ready\n    break Some(1)\n  else\n    None\n  discard answer").unwrap();
    check("fn integers() -> Array[Int]\n  for n in [1]\n    break []\n  else\n    []").unwrap();
    rejected("fn bad() -> Int\n  loop\n    break 1 + 1", "unhandled");
    rejected(
        "fn bad() -> Option[Int]\n  loop\n    if true\n      break None\n    break false",
        "incompatible break",
    );
    rejected(
        "fn bad()\n  let missing = loop\n    break None\n  discard missing",
        "cannot infer",
    );
}

#[test]
fn loop_exits_are_typed_and_scoped() {
    for (source, reason) in [
        ("fn main()\n  break", "outside a loop"),
        ("fn main()\n  continue", "outside a loop"),
        (
            "fn main()\n  loop\n    break\n  else\n    ()",
            "no natural exit",
        ),
        ("fn main()\n  while true\n    break 1", "requires an else"),
        (
            "fn main()\n  for i in [1]\n    break i\n  else\n    true",
            "incompatible loop",
        ),
        (
            "fn main()\n  loop\n    if true\n      break true\n    break 4",
            "incompatible break",
        ),
        (
            "fn main()\n  uses Console\n\n  for i in []\n    ()\n  else\n    do print(i)",
            "unknown binding",
        ),
        ("fn main()\n  for i in [1]\n    i = 2", "immutable binding"),
        ("fn main()\n  for i in 1\n    ()", "expected Array"),
        ("fn main()\n  let a = [1, true]", "expected Int, found Bool"),
        (
            "fn main()\n  uses Console\n\n  while false\n    continue\n    do print(1)",
            "unreachable",
        ),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn arguments_grant_non_overlapping_write_permission() {
    let swap = "fn swap(mut _ a: Int, mut _ b: Int)\n  ()\nfn main()\n  uses Console\n\n  mut x = 1\n  mut y = 2\n  let z = 3\n";
    for (call, reason) in [
        ("swap(x, mut y)", "requires mut"),
        ("swap(mut z, mut y)", "immutable binding"),
        ("swap(mut x, mut x)", "overlapping mutable"),
        ("swap(mut x, mut 2)", "writable binding"),
        ("do print(mut x)", "unexpected mut"),
    ] {
        rejected(&format!("{swap}  {call}"), reason);
    }
    rejected(
        "fn f(mut _ a: Int, _ n: Int) -> Int\n  n\nfn main()\n  mut x = 0\n  f(mut x, f(mut x, 1))",
        "overlapping mutable",
    );
}

#[test]
fn record_and_receiver_constraints() {
    let record = "type Pair\n  mut x: Int\n  y: Int\nextend Pair\n  fn set!()\n    @x = 0\n";
    for (rest, reason) in [
        (
            "fn main()\n  let p = Pair(x: 1,y: 2)\n  p.set!()",
            "immutable",
        ),
        (
            "fn main()\n  let p = Pair(x: 1,y: 2)\n  p.x = 0",
            "immutable",
        ),
        ("fn main()\n  Pair(x: 1,y: 2).set!()", "writable binding"),
        ("extend Pair\n  fn f()\n    @x = 3", "immutable"),
        ("extend Pair\n  fn f()\n    @set!()", "immutable"),
        ("extend Pair\n  fn f() -> Int\n    x", "unknown binding"),
        ("extend Pair\n  fn f?() -> Int\n    1", "predicate"),
        ("fn main()\n  Pair(x: 1,y: 2).missing", "unknown field"),
        ("fn main()\n  Pair(x: 1,y: 2).missing()", "unknown method"),
        ("fn main()\n  set!(Pair(x: 1,y: 2))", "unknown function"),
        ("fn main()\n  Pair(x: 1)", "expects 2"),
        ("fn main()\n  Pair(x: true,y: 2)", "expected Int"),
        (
            "fn f(mut _ p: Pair, mut _ a: Int)\n  ()\nfn main()\n  mut p = Pair(x: 1,y: 2)\n  f(mut p, mut p.x)",
            "overlapping mutable",
        ),
        (
            "type Other\n  x: Int\n  y: Int\nfn f(_ p: Pair)\n  ()\nfn main()\n  f(Other(x: 1, y: 2))",
            "expected Pair, found Other",
        ),
    ] {
        rejected(&format!("{record}{rest}"), reason);
    }
    rejected("type Bad\n  x: Bad", "recursive record");
    rejected("type A\n  b: B\ntype B\n  a: A", "recursive record");
    rejected("type Bad\n  x: Int\n  x: Bool", "duplicate field");
    rejected("fn f(_ v: Absent)\n  ()", "unknown type");
}

#[test]
fn enum_exhaustiveness_and_failure_sets() {
    let source =
        "type Problem\n  Missing\n  Corrupt\nfn lookup() -> Int\n  fails Problem\n  fail Corrupt\n";
    for (suffix, message) in [
        (
            "fn main()\n  match Missing\n    Missing -> 0",
            "missing Corrupt",
        ),
        (
            "fn main()\n  match Corrupt\n    Corrupt -> 1\n    Corrupt -> 2",
            "duplicate pattern",
        ),
        (
            "fn main()\n  match Corrupt\n    Corrupt -> 1\n    Missing -> true",
            "incompatible branch",
        ),
        (
            "fn main()\n  match Corrupt\n    _ -> 1\n    Missing -> 2",
            "no wildcard",
        ),
        (
            "fn main()\n  match Corrupt\n    Overflow -> 1",
            "unexpected or duplicate pattern",
        ),
        (
            "fn bad() -> Int\n  fails Overflow\n  try lookup()",
            "fails Problem",
        ),
        (
            "fn bad() -> Int\n  fails Problem\n  try (1 + 2)",
            "fails Overflow",
        ),
        (
            "fn bad()\n  fails Problem\n  fail Overflow",
            "fails Overflow",
        ),
        ("fn bad()\n  fails Missing\n  ()", "error enum"),
        ("fn bad()\n  fail 1", "error enum"),
        ("type Other\n  Missing", "duplicate variant"),
        ("type Problem\n  Again", "duplicate type"),
    ] {
        rejected(&format!("{source}{suffix}"), message);
    }
}

#[test]
fn capability_sets_expand_recursively_at_each_call() {
    let module = "effects Backup = Storage, Clock, FileSystem.Read
effects Storage = FileSystem.Read, FileSystem.Write
fn backup()
  uses Backup
  ()
fn job()
  uses Clock, Storage
  do backup()";
    check(module).unwrap();
    let bad = module.replace("uses Clock, Storage", "uses Storage");
    let issue = check(&bad).unwrap_err();
    let d = issue.json("bad.panda");
    assert_eq!(d["code"], "E0501");
    assert_eq!(d["missingEffects"], serde_json::json!(["Clock"]));
    assert_eq!(
        d["requiredEffects"],
        serde_json::json!(["Clock", "FileSystem.Read", "FileSystem.Write"])
    );
    assert!(issue.related.is_some());
    rejected(
        &format!("{module}\nfn main()\n  do job()"),
        "uses Clock, FileSystem.Read, FileSystem.Write",
    );
    rejected("effects A = B\neffects B = A", "cyclic effect alias");
    rejected(
        "effects A = Console\neffects A = Network",
        "duplicate effect",
    );
    rejected("fn f()\n  uses Consol\n  ()", "unknown effect");
    rejected(
        "effects Output = Console\nfn f()\n  uses Output\n  ()\nfn main()\n  f()",
        "requires do",
    );
}

#[test]
fn stored_results_require_explicit_handling() {
    for (program, reason) in [
        (
            "fn main()\n  uses Console\n\n  let r = 1 + 2\n  do print(2)",
            "never used",
        ),
        (
            "fn main()\n  uses Console\n\n  let r = 1 + 2\n  do print(r)",
            "unhandled",
        ),
        ("fn main()\n  mut r = 1 + 2", "immutable"),
        ("fn ignore(_ x: Result[Int, Overflow])\n  ()", "never used"),
        (
            "fn bad() -> Result[Bool, Overflow]\n  1 + 3",
            "must return Result[Bool, Overflow]",
        ),
        ("fn main()\n  while false\n    1 + 1", "unhandled"),
        (
            "fn f() -> Result[Int, Overflow]\n  fails Overflow\n  1 + 1\nfn main()\n  match f()\n    Ok(_) -> ()\n    Err(_) -> ()",
            "nested Result",
        ),
    ] {
        rejected(program, reason);
    }
}

#[test]
fn review_edit_precedes_the_entire_method_receiver() {
    let prefix = "type Item
  n: Int
extend Item
  fn show()
    uses Console
    do print(@n)
  fn update() -> Item
    uses Console
    @
fn read() -> Item
  uses Console
  Item(n: 5)
";
    for call in [
        "fn main()\n  uses Console\n\n  Item(n: 3).show()",
        "fn main()\n  uses Console\n\n  do print(read().n)",
        "fn main()\n  uses Console\n\n  do read().show()",
        "fn main()\n  uses Console\n\n  do Item(n: 1).update().show()",
        "fn main()\n  uses Console\n\n  do print((read()).n)",
        "fn main()\n  uses Console\n\n  (Item(n: 4)).show()",
        "fn main()\n  uses Console\n\n  let 值 = Item(n: 2)\n  值.show()",
        "extend Item\n  fn emit()\n    uses Console\n    @show()",
    ] {
        let mut source = format!("{prefix}{call}");
        let report = check(&source).unwrap_err().json("input.panda");
        for edit in report["suggestions"][0]["edits"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
        {
            let offset = edit["startByte"].as_u64().unwrap() as usize;
            source.insert_str(offset, edit["text"].as_str().unwrap());
        }
        check(&source).unwrap_or_else(|e| panic!("{}", e.render("input.panda", &source)));
    }
}

#[test]
fn caret_uses_terminal_width_while_columns_count_scalars() {
    let source = "fn main()\n  uses Console\n\n  let 值 = 2\n  do print(值 + 3)";
    let report = check(source).unwrap_err().render("input.panda", source);
    assert!(report.contains("input.panda:5:14:"));
    assert_eq!(report.lines().nth(2).unwrap().find('^'), Some(16));
}

#[test]
fn only_declarations_bind_and_lexically_disjoint_names_are_independent() {
    check("fn f(_ ready: Bool)\n  if ready\n    let x = 1\n  else\n    mut x = 2\n  let x = 3")
        .unwrap();
    for (source, reason) in [
        ("fn f()\n  totla = 4", "unknown binding 'totla'"),
        ("fn f()\n  let x = 4\n  x = 5", "immutable"),
        ("fn f()\n  mut x = 4\n  let x = 5", "duplicate binding"),
        (
            "fn f(_ x: Int)\n  if true\n    let x = 5",
            "duplicate binding",
        ),
        ("fn f()\n  let mut x = 4", "reserved"),
        ("fn f()\n  let x! = 4", "plain name"),
        ("fn f()\n  _ = 4", "reserved"),
        ("fn f()\n  let x.y = 4", "plain name"),
        (
            "fn f()\n  let x = 4\n  match 1 + 1\n    Ok(x) -> ()\n    Err(_) -> ()",
            "duplicate binding",
        ),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn successful_results_require_consumption_and_discard_cannot_mask_a_failure() {
    for value in ["false", "4", "if true\n    1\n  else\n    2", "[5]"] {
        let source = format!("fn f()\n  {value}\n  ()");
        let issue = check(&source).unwrap_err();
        assert_eq!(issue.code, panda_lang::Code::UNUSED_VALUE);
        assert_eq!(issue.span.start, "fn f()\n  ".len());
        check(&source.replace("fn f()\n  ", "fn f()\n  discard ")).unwrap();
    }
    rejected("fn f()\n  while true\n    3", "unused Int");
    rejected("fn f()\n  discard (1 + 1)", "unhandled");
    rejected("fn f()\n  discard ()", "non-Unit");
    rejected("fn f()\n  discard try (1 + 1)", "fails Overflow");
    rejected("fn f()\n  discard do read_stdin()", "uses Console");
    rejected(
        "fn f()\n  uses Console\n  discard do read_stdin()",
        "unhandled",
    );
    check("fn f()\n  fails Overflow\n  discard try (1 + 1)").unwrap();
}

#[test]
fn predicates_and_single_expression_bodies_obey_their_contracts() {
    check("fn ready?() => true\nfn flag() -> Bool => ready?()\nfn noop() => ()").unwrap();
    rejected("fn ready?() -> Bool => true", "predicate");
    rejected("fn ready?() => 0", "must return Bool");
    rejected("fn ready() => true", "must return Unit");
    rejected("fn bad!() => ()", "only a method");
    rejected(
        "type Flag\n  on: Bool\nextend Flag\n  fn bad!?() => true",
        "unexpected character",
    );
    rejected(
        "type Signal\n  Wait\n  Go\nfn f() -> Int\n  match Go\n    Wait -> 1\n    _ -> 2",
        "no wildcard",
    );
}

#[test]
fn constant_expressions_keep_numeric_rules_and_literal_storage_limits() {
    check(
        r#"const fraction = 1.5 + 1
const price = 1.25d + whole
const whole = 2
const rate = price / 2d
const exact = rate == 1.625d
const values = [-1, 2, Int.max]
const label = "Panda" == "Panda"
const empty = ()

fn amount() -> Decimal
  const local = rate * whole
  local
"#,
    )
    .unwrap();
    for expression in [
        "1 / 2",
        "1d / 3d",
        "Some(1)",
        "[1.25]",
        "[\"text\"]",
        "[value]",
        "Tag(1)",
        "value + 0.5",
        "0.5 + 0.5d",
    ] {
        let source = format!("type Tag = Int\nconst value = 2\nconst invalid = {expression}\n");
        assert!(check(&source).is_err(), "{source}");
    }
}

#[test]
fn constants_require_known_values_and_never_run_initializers() {
    for (source, reason) in [
        ("const x = y\nconst y = x", "cyclic"),
        ("const x = Int.max + 1", "overflow"),
        ("const x = true * 3", "invalid constant operands"),
        ("const x = do read_stdin()", "constant"),
        ("fn value() -> Int => 1\nconst x = value()", "constant"),
        ("fn f(_ x: Int)\n  const a = x", "constant"),
        ("fn f()\n  let x = 2\n  const a = x", "constant"),
        ("const x = 1\nfn f()\n  let x = 2", "shadows"),
        ("const x = 4\nconst x = 3", "duplicate constant"),
        ("fn f()\n  const x = 1\n  x = 3", "immutable"),
        ("const n = 1\nfn n() => ()", "conflicts"),
    ] {
        rejected(source, reason);
    }
    let mut source = String::from("const x0 = 1\n");
    for i in 1..=4096 {
        source.push_str(&format!("const x{i} = x{} + 1\n", i - 1));
    }
    source.push_str("fn answer() -> Int => x4096");
    let checked = check(&source).unwrap();
    assert!(matches!(
        checked.functions[0].body[0].kind,
        panda_lang::ir::Kind::Int(4097)
    ));
}

#[test]
fn labels_are_checked_by_position_and_never_inferred() {
    let api = "type Point\n  x: Int\n  y: Int\nfn copy(from source: Int, to target: Int) => ()\nfn choose(_ first: Int, _b: Int) => ()\nfn main()\n  let x = 1\n  let y = 2\n";
    for (call, expected, actual) in [
        ("copy(to: y, from: x)", "from", "to"),
        ("copy(source: x, target: y)", "from", "source"),
        ("copy(from: x, from: y)", "to", "from"),
        ("choose(first: x, _b: y)", "_", "first"),
        ("choose(x, y)", "_b", "_"),
        ("discard Point(x, y)", "x", "_"),
        ("discard Point(x: x, y)", "y", "_"),
        ("discard Point(y: y, x: x)", "x", "y"),
    ] {
        let source = format!("{api}  {call}");
        let issue = check(&source).unwrap_err();
        assert_eq!(issue.code, panda_lang::Code::LABEL, "{source}");
        let report = issue.json("test.panda");
        assert_eq!(report["expected"], expected);
        assert_eq!(report["actual"], actual);
        assert!(report.get("suggestions").is_none());
        assert!(issue.related.is_some());
    }
    check(&format!(
        "{api}  copy(from: x, to: y)\n  choose(x, _b: y)\n  discard Point(x: x, y: y)"
    ))
    .unwrap();
    rejected(&format!("{api}  discard Point(x:, y:)"), "expression");
    rejected(
        "fn f(a x: Int, a y: Int) => ()",
        "duplicate parameter label",
    );
    rejected("fn f(_ x: Int, other x: Int) => ()", "duplicate binding");
    rejected("fn f() => [1].length(value: 1)", "expects 0 argument");
}

#[test]
fn mutation_hints_follow_the_label_and_precede_the_argument() {
    let src = "fn set(mut to target: Int)\n  target = 4\nfn main()\n  mut n = 0\n  set(to: (n))";
    let issue = check(src).unwrap_err();
    assert_eq!(issue.code, panda_lang::Code::MUTATION);
    let suggestion = &issue.json("demo.panda")["suggestions"][0]["edits"][0];
    assert_eq!(suggestion["text"], "mut ");
    let mut fixed = src.to_string();
    let at = src.rfind("(n)").unwrap();
    assert_eq!(suggestion["startByte"], at);
    fixed.insert_str(at, "mut ");
    check(&fixed).unwrap();
}

#[test]
fn pipeline_placeholders_are_unique_and_obey_call_contracts() {
    for (bad, reason) in [
        ("1 |> id(2)", "exactly one"),
        ("1 |> id($, $)", "exactly one"),
        ("1 |> id(_)", "reserved"),
        ("1 |> $", "call argument"),
        ("1 |> id($ + 1)", "call argument"),
        ("id($)", "only valid in a pipeline"),
        ("1 |> id(x: $)", "unexpected argument label"),
        ("1 |> id($) |> id(2)", "exactly one"),
        ("1 |> print($)", "requires do"),
        ("1 |> do print($)", "uses Console"),
    ] {
        rejected(
            &format!("fn id(_ n: Int) -> Int => n\nfn f()\n  discard {bad}"),
            reason,
        );
    }
    let issue = check("fn f() => 5 |> add($, $)").unwrap_err();
    assert_eq!(issue.span.start, "fn f() => 5 |> add($, ".len());
    assert!(issue.related.is_some());
    check("fn id(_ x: Int) -> Int => x\nfn f(_ n: Int) -> Int => n\n  |> id($)").unwrap();
}

#[test]
fn closures_check_even_unused_bodies_and_cannot_capture_loans() {
    for (bad, reason) in [
        ("let f = fn(_) => 1", "expected a name"),
        ("let f = fn(n) => n", "cannot infer"),
        (
            "let f = fn(n: Int) => n\n  discard f(2)",
            "expected argument label",
        ),
        (
            "let f = fn(n: Int) => n\n  discard f(n: true)",
            "expected Int",
        ),
        ("let f = fn() => unknown", "unknown binding"),
        ("let f = fn() => do print(1)", "uses Console"),
        ("mut x = 1\n  let f = fn(x: Int) => x", "shadows"),
        ("mut x = 1\n  let f = fn()\n    x = 7", "immutable"),
        (
            "let b = Buffer(2, 0)\n  let f = fn() => b.length()",
            "cannot capture",
        ),
        (
            "let a = [1]\n  let v = a.view()\n  let f = fn() => v.length()",
            "cannot capture",
        ),
        ("let a = [1]\n  let f = fn() => a.view()", "cannot escape"),
        ("let f = fn() => 1 + 1\n  discard f()", "unhandled"),
        (
            "let a = [1]\n  let b = take a\n  let f = fn() => a.length()",
            "use after move",
        ),
        ("let f = fn() => 1\n  discard f", "requires a call"),
    ] {
        rejected(&format!("fn main()\n  {bad}"), reason);
    }
    check("fn f()\n  let read = fn(text) => text == \"a\"\n  discard read(text: \"a\")").unwrap();
}

#[test]
fn every_field_and_binding_in_a_write_path_requires_permission() {
    let prefix = "type Leaf\n  mut n: Int\nextend Leaf\n  fn clear!() => ()\ntype Tree\n  leaf: Leaf\nfn reset(mut _ x: Int) => ()\nfn main()\n  mut tree = Tree(leaf: Leaf(n: 1))\n";
    for operation in [
        "tree.leaf.n = 2",
        "tree.leaf.clear!()",
        "reset(mut tree.leaf.n)",
    ] {
        let source = format!("{prefix}  {operation}");
        rejected(&source, "immutable field");
        let allowed = source.replace("  leaf: Leaf", "  mut leaf: Leaf");
        check(&allowed).unwrap();
        rejected(
            &allowed.replace("mut tree =", "let tree ="),
            "immutable binding",
        );
    }
    rejected(
        "type Item\n  x: Int\nextend Item\n  fn clear!()\n    @x = 1",
        "immutable field",
    );
}

#[test]
fn record_defaults_are_type_checked_constants_and_factories_have_no_receiver() {
    for (source, reason) in [
        ("type R\n  a: Int\n  b: Int = a", "compile-time constant"),
        (
            "type R\n  a: Int = read()\nfn read() -> Int => 4",
            "constant",
        ),
        ("type R\n  a: Int = Int.max + 1", "overflow"),
        ("type R\n  a: T = 1\ntype T\n  n: Int", "must be T"),
        ("type R\n  a: Int = false", "must be Int"),
        (
            "type R\n  pub init\n  pub init\n  a: Int",
            "declare init once",
        ),
        (
            "type R\n  a: Int\nextend type R\n  fn f() -> Int => @a",
            "unknown binding",
        ),
        (
            "type R\n  a: Int\nextend type R\n  fn mutate!() => ()",
            "mutable receiver",
        ),
        ("extend type Missing\n  fn make() => ()", "unknown type"),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn nested_coverage_reports_the_missing_path() {
    let program = "fn read(_ input: Result[Option[Int], Bounds]) -> Int
  match input
    Ok(Some(n)) -> n
    Err(_) -> -1";
    let error = check(program).unwrap_err();
    assert_eq!(
        error.json("nested.panda")["missingCases"],
        serde_json::json!(["Ok(None)"])
    );
    check(&format!("{program}\n    Ok(None) -> 0")).unwrap();
    rejected(
        &format!("{program}\n    Ok(Some(other)) -> other"),
        "duplicate",
    );
    rejected(&format!("{program}\n    _ -> 0"), "wildcard");
    rejected("type Pair[T]\n  Both(_ a: T, b: T)", "label");
    rejected(
        "type Pair[T]\n  Both(a: T, b: T)\nfn pair() -> Pair[Int] => Both(b: 2, a: 1)",
        "label",
    );
    rejected(
        "type Pair[T]\n  Both(a: T, b: T)\nfn first(_ p: Pair[Int]) -> Int\n  match p\n    Both(b: x, a: _) -> x",
        "label",
    );
    rejected("fn f() -> Option[Int] => Some(true)", "Int");
    rejected("fn f() -> Option[View[Int]] => None", "view");
    rejected("fn f() -> Option[Int] => Ok(2)", "Result");
}

#[test]
fn optional_lookup_does_not_grant_a_failure_policy() {
    check("fn read(_ a: Array[Int]) -> Option[Int] => a.get(0)").unwrap();
    rejected(
        "fn read(_ a: Array[Int]) -> Int\n  fails Bounds\n  try a.get(1)",
        "requires a fallible",
    );
    rejected(
        "fn read(_ a: Array[Int]) -> Int => try a.get(1).require(Bounds)",
        "fails Bounds",
    );
    rejected("fn f()\n  discard Some(1).require(0)", "error enum");
    rejected("fn f()\n  discard Some(1).require(Bounds)", "unhandled");
    rejected(
        "fn read(_ a: Array[Int]) -> Result[Int, Bounds] => a.get(1)",
        "Option[Int]",
    );
    rejected(
        "fn f(mut _ data: Array[Int]) => data.set!(3, 4)",
        "unhandled",
    );
}

#[test]
fn generic_contracts_are_checked_before_instantiation() {
    rejected("fn invalid[T](_ input: T) -> T => 42", "must return");
    rejected(
        "fn invalid[T](_ x: T) -> Int\n  fails Overflow\n  try (x + 1)",
        "operand",
    );
    rejected(
        "fn first[T](_ a: T, _ b: T) -> T => a\nfn bad() -> Int => first(1, true)",
        "Int",
    );
    rejected(
        "fn id[T](_ a: T) -> T => a\nfn f() -> Bool => id[Bool](1)",
        "Bool",
    );
    rejected(
        "fn id[T](_ a: T) -> T => a\nfn f() -> Int => id[Int, Bool](1)",
        "type argument",
    );
    rejected(
        "fn id(_ a: Int) -> Int => a\nfn f() -> Int => id[Int](1)",
        "type argument",
    );
    rejected("fn main[T]() => ()", "fn main");
    rejected("fn f()\n  let x: Option[Int] = Some(true)", "expected Int");
    rejected("fn f[T, T](_ a: T) -> T => a", "duplicate type");
}

#[test]
fn map_updates_respect_type_and_mutation_contracts() {
    rejected(
        "fn f()\n  let entries = Map[String, Int]()\n  entries.set!(\"a\", 1)",
        "immutable",
    );
    rejected("fn f()\n  let entries = Map[Float, Int]()", "map key");
    rejected(
        "fn f()\n  mut entries = Map[String, Int]()\n  entries.set!(\"a\", true)",
        "expected Int",
    );
    rejected(
        "fn f()\n  mut entries = Map[String, Option[Int]]()\n  entries.set!(\"a\", 0)",
        "Option[Int]",
    );
    rejected(
        "fn f()\n  let entries = Map[String, Int]()\n  discard entries.get(0)",
        "expected String",
    );
}

#[test]
fn scanned_views_cannot_claim_constant_time_length() {
    for receiver in ["text", "text.scalars()", "text.graphemes()"] {
        rejected(
            &format!("fn count(_ text: String) -> Int => {receiver}.length()"),
            "unknown method",
        );
    }
    rejected(
        "fn f(_ text: String) -> Int => text.bytes().count()",
        "unknown method",
    );
    rejected(
        "fn f(_ text: String) -> Int => text.graphemes().get(0)",
        "unknown method",
    );
}

#[test]
fn integer_operators_have_distinct_contracts_and_constant_diagnostics() {
    let code = |op: &str, errors: &str| {
        format!("fn op(_ x: Int, _ y: Int) -> Int\n  fails {errors}\n  try (x {op} y)")
    };
    for (op, errors, missing) in [
        ("/", "Overflow, DivisionByZero", "InexactDivision"),
        ("//", "DivisionByZero", "Overflow"),
        ("%", "Overflow", "DivisionByZero"),
    ] {
        rejected(&code(op, errors), missing);
        check(&code(op, &format!("{errors}, {missing}"))).unwrap();
    }
    for (value, issue) in [
        ("5 / 2", "inexact division"),
        ("1 / 0", "division by zero"),
        ("1 // 0", "division by zero"),
        ("1 % 0", "division by zero"),
        ("-9223372036854775808 / -1", "overflow"),
        ("-9223372036854775808 // -1", "overflow"),
    ] {
        rejected(&format!("const bad = {value}"), issue);
    }
    check("const ok = -9223372036854775808 % -1").unwrap();
}

#[test]
fn binary64_context_never_rounds_an_implicit_conversion() {
    for (body, problem) in [
        ("let n = 1\n  n + 0.5", "expected Int, found Float"),
        ("let n = 1\n  0.5 * n", "expected Float, found Int"),
        ("9007199254740993 + 0.5", "exactly as Float"),
        ("1.0 / 9007199254740993", "exactly as Float"),
        ("1.0 % 2", "require Int"),
        ("1.0 // 2", "require Int"),
        ("1e500", "finite Float"),
    ] {
        rejected(&format!("fn compute() -> Float\n  {body}"), problem);
    }
    check("fn x() -> Float => 9007199254740994").unwrap();
}

#[test]
fn decimal_domains_and_rounding_are_checked_before_lowering() {
    for (expr, reason) in [
        ("1e34d", "34 significant digits"),
        ("1e-35d", "34 significant digits"),
        (
            "12345678901234567890123456789012345d",
            "34 significant digits",
        ),
        ("1.0d + 0.25", "expected Decimal, found Float"),
        ("0.25 < 1.0d", "expected Decimal, found Float"),
        (
            "1d.divide(2, scale: -1, rounding: HalfEven)",
            "from 0 through 34",
        ),
        (
            "1d.divide(2, scale: 35, rounding: HalfEven)",
            "from 0 through 34",
        ),
        ("1d.divide(3, scale: 2)", "rounding: HalfEven"),
        ("Int(2d, rounding: Other)", "rounding: HalfEven"),
        ("Float(3, HalfEven)", "rounding: HalfEven"),
        ("Decimal(3, rounding: HalfEven)", "unsupported conversion"),
    ] {
        rejected(&format!("fn main()\n  discard {expr}"), reason);
    }
    rejected(
        "fn f() -> Decimal => 19.99",
        "must return Decimal, found Float",
    );
    rejected(
        "fn f(_ a: Decimal) -> Int\n  fails Overflow, DivisionByZero, InexactDivision\n  try Int(a)",
        "PrecisionLoss",
    );
    rejected(
        "fn f(_ a: Decimal) -> Decimal\n  fails PrecisionLoss, DivisionByZero, Overflow\n  try (a / 3)",
        "InexactDivision",
    );
    rejected("const third = 1d / 3", "inexact division");
    check("const boundary = 1e-34d\nconst whole = 10000000000000000000000000000000000e-1d\nfn f() -> Decimal => Int.max").unwrap();
}

#[test]
fn named_error_sets_expand_transitively_without_adding_identity() {
    let source = r#"errors All = Division, PrecisionLoss, Overflow
errors Division = DivisionByZero, InexactDivision, Overflow
fn quotient(_ x: Int, _ y: Int) -> Int
  fails Division
  try (x / y)
fn saved() -> Result[Int, Division] => quotient(2, 3)
fn convert(_ x: Int, _ y: Int) -> Float
  fails All
  let result = try saved()
  try Float(try quotient(result, y))"#;
    check(source).unwrap();
    rejected(
        &source.replace("fails All", "fails Division"),
        "PrecisionLoss",
    );
    rejected("errors A = B\nerrors B = Overflow, A", "cyclic error");
    rejected("errors A = Console", "error enum");
    rejected("errors Overflow = Bounds", "duplicate");
    rejected("errors E = Bounds\nerrors E = Overflow", "duplicate");
}

#[test]
fn aliases_preserve_nominal_identity_and_range_guarantees() {
    let defs = "alias IdNumber = Int[1..=1000000]\ntype UserId = IdNumber\ntype OrderId = IdNumber\nalias CustomerId = UserId\nalias Ids = Array[Int]\n";
    check(&format!("{defs}fn same?(_ user: UserId, _ other: CustomerId) => user == other\nfn convert(_ id: IdNumber) -> CustomerId => UserId(id)\nfn list() -> Ids => [1, 2]")).unwrap();
    for (body, reason) in [
        (
            "fn bad(_ x: OrderId) -> UserId => x",
            "UserId, found OrderId",
        ),
        ("fn bad() -> UserId => 42", "UserId, found Int"),
        (
            "fn bad(_ user: UserId) -> Int => user + 1",
            "expected Int operand",
        ),
        (
            "fn bad(_ order: OrderId) -> UserId => UserId(order)",
            "expected Int",
        ),
        ("fn bad() -> IdNumber => 0", "outside"),
        ("fn bad() -> CustomerId => CustomerId(0)", "outside"),
        (
            "fn bad(_ raw: Int) -> IdNumber => raw",
            "IdNumber, found Int",
        ),
        ("extend CustomerId\n  fn test() => ()", "alias"),
    ] {
        rejected(&format!("{defs}{body}"), reason);
    }
    rejected("alias A = B\nalias B = A", "cyclic type");
    rejected("alias Empty = Int[10..=9]", "empty interval");
    rejected(
        "alias Pixel = Int[0..=255]\nfn add(_ x: Pixel, _ y: Pixel) -> Pixel => x + y",
        "cannot prove 0..=510 lies in 0..=255",
    );
    check("alias Item = Sample\ntype Sample\n  x: Int\nfn demo() -> Sample => Item(x: 2)").unwrap();
    rejected("fn main()\n  let alias = 3", "reserved");
}

#[test]
fn validation_rejects_effects_mutation_fallibility_and_nominal_confusion() {
    for validator in [
        "fn valid?(mut _ s: String) => true",
        "fn valid?(s: String) => true",
        "fn valid?(_ s: String)\n  uses Console\n  do print(s)\n  true",
        "fn valid?(_ s: String)\n  fails Overflow\n  true",
        "fn valid?(_ s: Int) => true",
    ] {
        rejected(
            &format!("type Email = String where valid?(@)\n{validator}"),
            "validator must be a pure",
        );
    }
    let defs = "fn valid?(_ s: String) => s.contains?(\"@\")\ntype Email = String where valid?(@)\ntype Login = String where valid?(@)\nalias Contact = Email\n";
    rejected(
        &format!("{defs}fn wrong(_ s: String) -> Login\n  fails Invalid[Contact]\n  try Login(s)"),
        "Invalid[Login]",
    );
    rejected(
        &format!("{defs}fn bypass(_ s: String) -> Contact => s"),
        "Email, found String",
    );
    rejected(
        "alias Pixel = Int[0..=255]\nfn set(mut _ n: Int)\n  n = 256\nfn go()\n  mut p: Pixel = 10\n  set(mut p)",
        "writable binding",
    );
    rejected(
        "alias Pixel = Int[0..=255]\nfn go()\n  mut p: Pixel = 10\n  p = 256",
        "outside",
    );
    rejected(
        "alias Pixel = Int[0..=255]\ntype Point\n  x: Pixel = 256",
        "outside",
    );
    rejected(
        "alias Size = Int[1..=9223372036854775807]\nfn large(_ x: Size) -> Int => x * 2",
        "unhandled",
    );
    rejected(
        "alias Large = Int[1..=9223372036854775807]\nfn large(_ x: Large) -> Float => x",
        "must return",
    );
    check("alias Side = Int[1..=16384]\nfn buffer_size(_ w: Side, _ h: Side) -> Int => w * h * 4\nfn count(_ x: Int[-20..=20]) -> Int[-60..=60] => x * -3").unwrap();
}

#[test]
fn allocation_contract_checks_all_paths_generated_work_and_unknown_bounds() {
    use panda_lang::Code;
    let valid = r#"restrictions Fast = HeapAlloc
restrictions Realtime = Fast, HeapAlloc

fn first(_ view: View[Int]) -> Int
  fails Bounds
  try view.get(0).require(Bounds)
fn cycle(_ input: Bool) -> Bool
  if input
    cycle(false)
  else
    true
fn read(_ view: View[Int]) -> Int
  fails Bounds
  forbids Realtime

  if cycle(true)
    try first(view)
  else
    0
fn edit(mut _ values: Buffer[Int])
  fails Bounds
  forbids HeapAlloc

  try values.set!(0, 1)
fn count(_ text: String) -> Int
  forbids HeapAlloc
  text.graphemes().count()"#;
    check(valid).unwrap();
    for (body, code, site) in [
        (
            "fn update(mut _ a: Array[Int])\n  fails Bounds\n  forbids HeapAlloc\n  try a.set!(0, 4)",
            Code::ALLOCATION,
            "copy-on-write",
        ),
        (
            "fn helper() -> Int\n  [2].length()\nfn f() -> Int\n  forbids HeapAlloc\n  helper()",
            Code::ALLOCATION,
            "array",
        ),
        (
            "fn f(_ s: String)\n  forbids HeapAlloc\n  for c in s.scalars()\n    discard c.bytes().length()",
            Code::ALLOCATION,
            "segment",
        ),
        (
            "fn f(_ s: String)\n  uses Console\n  forbids HeapAlloc\n  do print(s)",
            Code::UNPROVEN,
            "print",
        ),
        (
            "fn f(_ s: String)\n  uses Console\n  forbids HeapAlloc\n  do print(s.words().length())",
            Code::ALLOCATION,
            "words",
        ),
        (
            "fn f(_ n: Bool) -> Int\n  forbids HeapAlloc\n  if n\n    g(n)\n  else\n    0\nfn g(_ x: Bool) -> Int\n  if x\n    f(false)\n  else\n    Buffer(1, 0).length()",
            Code::ALLOCATION,
            "collection",
        ),
        (
            "fn f(_ a: Int) -> Int\n  forbids HeapAlloc\n  let work = fn(x: Int) => Array(3, x).length()\n  work(x: a)",
            Code::ALLOCATION,
            "collection",
        ),
    ] {
        let issue = check(body).unwrap_err();
        assert_eq!(issue.code, code, "{issue:?}");
        assert!(issue.message.contains(site), "{issue:?}");
    }
    rejected(
        "restrictions A = B\nrestrictions B = A",
        "cyclic restriction",
    );
    rejected("fn f()\n  forbids Blocking\n  ()", "unknown restriction");
    rejected("restrictions HeapAlloc = HeapAlloc", "reserved");
    rejected("fn f()\n  uses HeapAlloc\n  ()", "unknown effect");
}

#[test]
fn logical_operators_require_bool_and_check_unreachable_calls() {
    rejected("fn f?() => 0 and true", "expected Bool");
    assert!(check("fn f?() => false and 3").is_err());
    rejected("fn f?() => true or missing()", "unknown");
}

#[test]
fn instance_fields_and_methods_share_one_name_per_owner() {
    for owner in ["Meter", "Meter[T]"] {
        let source = format!(
            "type {owner}\n  count: Int\nextend {owner}\n  fn count() -> String => \"method\"\n"
        );
        let error = check(&source).unwrap_err().json("meter.panda");
        assert_eq!(error["code"], "E0202", "{error}");
        assert_eq!(
            error["primary"]["startByte"],
            source.rfind("count").unwrap()
        );
        assert_eq!(
            error["related"][0]["location"]["startByte"],
            source.find("count").unwrap()
        );
        assert!(error["message"].as_str().unwrap().contains("field 'count'"));
    }
}

#[test]
fn interface_aliases_do_not_create_implementations_or_runtime_values() {
    let source = "interface Label\n  fn show() -> Int\nalias Face = Label\ntype Item\n  id: Int\n";
    let implementation = "extend Item as Label\n  fn show() -> Int => @id\n";
    let duplicate = format!(
        "{source}{implementation}{}",
        implementation.replace("Label", "Face")
    );
    let err = check(&duplicate).unwrap_err();
    assert_eq!(err.code, panda_lang::Code::DUPLICATE, "{err:?}");
    assert_eq!(err.span.start, duplicate.rfind("Face").unwrap());
    rejected(
        &format!("{source}fn f(_ x: Item) -> Face => x as Face"),
        "does not implement 'Face'",
    );
    rejected(
        &format!("{source}extend Face\n  fn other() => 0"),
        "a transparent alias cannot own",
    );
    rejected(
        &format!("{source}extend type Item as Face\n  fn show() -> Int => 0"),
        "wrong receiver kind",
    );
    let factory = "interface type Factory\n  fn make() -> Self\nalias Build = Factory\n";
    check(factory).unwrap();
    assert!(check(&format!("{factory}fn f(_ value: Build) => ()")).is_err());
    assert!(check(&format!("{factory}fn f() => 1 as Build")).is_err());
    rejected("alias A = B\nalias B = A\n", "cyclic type alias");
}

#[test]
fn instance_interfaces_require_intent_and_check_every_method_without_calls() {
    let source = "interface Label\n  fn show(prefix: String) -> String\ntype User\n  name: String\nextend User as Label\n  fn show(prefix: String) -> String => @name\n";
    check(source).unwrap();
    for bad in [
        source.replace("as Label", "as Other"),
        source.replace("as Label", "as User"),
        source.replace(
            "  fn show(prefix: String) -> String =>",
            "  fn show(_ prefix: String) -> String =>",
        ),
        source.replace(" -> String => @name", " -> Int => 1"),
        source.replace(
            " -> String => @name",
            " -> String\n    uses Console\n    @name",
        ),
        source.replace(
            " -> String => @name",
            " -> String\n    fails Bounds\n    @name",
        ),
        source.replace(
            "  fn show(prefix: String) -> String =>",
            "  fn missing(prefix: String) -> String =>",
        ),
        format!("{source}  fn more() => ()\n"),
        format!("{source}extend User as Label\n  fn show(prefix: String) -> String => @name"),
        format!("{source}fn f(_ user: User) -> String => user.show(prefix: \"\")"),
        format!("{source}fn f(_ user: User) -> Label => user as Label")
            .replace(" as Label\n", "\n"),
        format!("{source}fn f(_ user: User) -> Label => user as User"),
    ] {
        assert!(check(&bad).is_err(), "accepted: {bad}");
    }
}

#[test]
fn interface_members_do_not_create_ordinary_methods_or_grant_write_access() {
    use panda_lang::Code;
    let source = "interface A\n  fn key() -> Int\ninterface B\n  fn key() -> Int\ntype Item\n  id: Int\nextend Item as A\n  fn key() -> Int => @id\nextend Item as B\n  fn key() -> Int => 2\n";
    let error = check(&format!(
        "{source}fn show(_ item: Item) -> Int => item.key()"
    ))
    .unwrap_err();
    assert_eq!(error.code, Code::UNKNOWN);
    assert!(
        error.message.contains("as A") && error.message.contains("as B"),
        "{error:?}"
    );
    let read_only = "interface Set\n  fn set!(_ value: Int)\ntype Row\n  mut value: Int\nextend Row as Set\n  fn set!(_ value: Int)\n    @value = value\n";
    check(&format!(
        "{read_only}fn run()\n  mut view = Row(value: 1) as Set\n  view.set!(2)"
    ))
    .unwrap();
    for source in [
        "  let view = Row(value: 1) as Set\n  view.set!(2)",
        "  let item = Row(value: 1)\n  (item as Set).set!(2)",
    ] {
        let e = check(&format!("{read_only}fn run()\n{source}")).unwrap_err();
        assert_eq!(e.code, Code::MUTATION);
    }
    check("interface Abstract\n  fn get() -> Int\nfn read(_ v: Abstract) -> Int => v.get()")
        .unwrap();
}

#[test]
fn only_an_explicit_implementation_satisfies_a_generic_bound() {
    let base = "interface Read\n  fn get() -> Int\ntype Row\n  value: Int\nextend Row\n  fn get() -> Int => @value\nfn value[T: Read](_ x: T) -> Int => x.get()\n";
    check(base).unwrap();
    rejected(
        &format!("{base}fn bad() -> Int => value(Row(value: 1))"),
        "does not implement",
    );
    rejected(&base.replace("T: Read", "T: Row"), "interface");
    rejected(&base.replace("x.get()", "x.secret()"), "unknown");
    rejected(&base.replace("x.get()", "x.value"), "field");
    assert!(
        check(
            &base
                .replace("x.get()", "Row(value: 0)")
                .replace("-> Int => Row", "-> T => Row")
        )
        .is_err()
    );
    let factory = "interface type Factory\n  fn make() -> Self\ntype Row\n  value: Int\nextend type Row as Factory\n  fn make() -> Row => Row(value: 7)\nfn new[T: Factory]() -> T => T.make()\n";
    check(factory).unwrap();
    for invalid in [
        factory.replace("-> Row => Row(value: 7)", "-> Int => 1"),
        factory.replace("extend type", "extend"),
        factory.replace("interface type", "interface"),
        factory.replace("T.make()", "Factory.make()"),
        format!("{factory}fn bad(_ value: Factory) => ()"),
        format!("{factory}fn bad() -> Int => new[Int]()"),
        format!("{factory}fn bad(_ value: Self) => ()"),
        format!("{factory}type Factory\n  x: Int"),
        format!(
            "type Other\n  value: Int\n{}",
            factory.replace("-> Row => Row(value: 7)", "-> Other => Other(value: 7)")
        ),
    ] {
        assert!(check(&invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn associated_identities_are_required_and_cannot_escape_their_kind_or_bound() {
    let base = r#"interface Fetch
  alias Item
  errors Error

  fn get() -> Item
    fails Error

type Sample
  value: Int

extend Sample as Fetch
  alias Item = Int
  errors Error = Bounds, Overflow

  fn get() -> Item
    fails Error

    @value

fn first[C: Fetch](_ data: C) -> C.Item
  fails C.Error

  try data.get()
"#;
    check(base).unwrap();
    for bad in [
        base.replace("  alias Item = Int\n", ""),
        base.replace("  errors Error = Bounds, Overflow\n", ""),
        base.replace("alias Item = Int", "alias Other = Int"),
        base.replace("alias Item = Int", "errors Item = Bounds"),
        base.replace(
            "alias Item = Int",
            "alias Item = Int\n  errors Item = Bounds",
        ),
        base.replace(
            "  fn get() -> Item\n    fails Error\n\n    @value",
            "  fn get() -> String\n    fails Error\n\n    \"bad\"",
        ),
        base.replace("-> C.Item", "-> C.Error"),
        base.replace("fails C.Error", "fails C.Item"),
        base.replace("fails C.Error", "fails Bounds, Overflow"),
        base.replace("-> C.Item", "-> Int"),
        base.replace(
            "fails Error\n\n    @value",
            "fails InputError\n\n    @value",
        ),
        format!("{base}fn bad(_ x: Sample) -> Fetch => x as Fetch"),
        format!(
            "{base}fn wrong[T: Fetch, U: Fetch](_ left: T, _ right: U) -> U.Item\n  fails T.Error\n  try left.get()"
        ),
        format!(
            "{base}fn wrong[T: Fetch, U: Fetch](_ left: T, _ right: U) -> T.Item\n  fails U.Error\n  try left.get()"
        ),
    ] {
        assert!(check(&bad).is_err(), "accepted {bad}");
    }
    check(&format!(
        "{base}fn saved[T: Fetch](_ x: T) -> Result[T.Item, T.Error] => x.get()"
    ))
    .unwrap();
}

#[test]
fn authority_is_limited_to_approved_interface_operations() {
    use panda_lang::Code;
    let source = r#"effects Transport = Network
interface Payment
  within Transport

  fn name() -> String
  fn charge() -> Int
    uses Payment

type Local
  label: String
extend Local as Payment
  fn name() -> String => @label
  fn charge() -> Int
    uses Network

    do send()

fn send() -> Int
  uses Network
  1
fn pay(_ p: Payment) -> Int
  uses Payment
  do p.charge()
"#;
    check(source).unwrap();
    for problem in [
        source.replace("  do p.charge()", "  do send()"),
        source.replace("  do p.charge()", "  p.charge()"),
        source.replace(
            "  uses Payment\n  do p.charge()",
            "  uses Network\n  do p.charge()",
        ),
        source.replace(
            "    uses Network\n\n",
            "    uses FileSystem.Read, Network\n\n",
        ),
        source.replace(
            "fn name() -> String => @label",
            "fn name() -> String\n    uses Network\n    @label",
        ),
        source.replace("  within Transport", "  within Payment"),
        source.replace("  within Transport\n", ""),
        source.replace("  within Transport", "  within Unknown"),
        format!("{source}fn main()\n  within Network\n  ()"),
    ] {
        assert!(check(&problem).is_err(), "accepted: {problem}");
    }
    let err = check(&source.replace("  do p.charge()", "  do send()")).unwrap_err();
    assert_eq!(err.code, Code::EFFECT);
    assert_eq!(
        err.json("app.panda")["missingEffects"],
        serde_json::json!(["Network"])
    );
    check(&format!(
        "{source}fn pure(_ p: Payment) -> String => p.name()"
    ))
    .unwrap();
    check(&source.replace("    uses Network\n\n    do send()", "    0")).unwrap();
}

#[test]
fn an_associated_ceiling_does_not_grant_its_primitives() {
    use panda_lang::Code;
    let base = r#"interface Source
  effects Access within Network
  fn read() -> Int
    uses Access

type Memory
  value: Int
extend Memory as Source
  effects Access = ()
  fn read() -> Int => @value

fn raw() -> Int
  uses Network
  1

fn fetch[S: Source](_ source: S) -> Int
  uses S.Access
  do source.read()
"#;
    check(base).unwrap();
    let direct = base.replace("do source.read()", "do raw()");
    assert_eq!(check(&direct).unwrap_err().code, Code::EFFECT);
    for bad in [
        base.replace("Access = ()", "Access = Clock"),
        base.replace("Access = ()", "Access = Unknown"),
        base.replace("Access = ()", "Access = Network")
            .replace("=> @value", "\n    uses Console\n    @value"),
        base.replace("effects Access within Network", "effects Access"),
        base.replace("effects Access = ()", ""),
        base.replace("uses S.Access", "uses Network"),
        base.replace("uses S.Access", "uses S.Missing"),
        base.replace("do source.read()", "source.read()"),
        format!("{base}fn f() -> Int => do fetch(Memory(value: 1))"),
        format!(
            "{base}fn bad[S: Source,T: Source](_ s: S,_ t: T) -> Int\n  uses T.Access\n  do s.read()"
        ),
    ] {
        assert!(check(&bad).is_err(), "accepted {bad}");
    }
}

#[test]
fn prelude_and_source_bindings_have_one_visible_identity() {
    for source in [
        "type Network\n  Offline",
        "type Clock\n  ticks: Int",
        "alias FileSystem = Int",
        "type Mode\n  Network",
        "fn f(_ print: Int) => ()",
        "fn f()\n  let read_stdin = 0",
        "fn f()\n  let copy = fn(assert: Int) => assert",
        "fn f()\n  for print in [1]\n    ()",
        "fn f(_ n: Option[Int])\n  match n\n    Some(print) -> ()\n    None -> ()",
        "fn helper() => ()\nfn run()\n  let helper = 4\n  helper()",
        "fn f[Network](_ x: Network) => ()",
        "fn f[T](_ T: T) => ()",
        "type Meter\n  n: Int\nfn f(_ Meter: Int) => ()",
        "errors ReadError = Bounds\nfn f(_ ReadError: Int) => ()",
        "effects Logging = Console\nfn f()\n  let Logging = 5",
    ] {
        for prefix in ["", "use std.fs\n"] {
            let text = format!("{prefix}{source}");
            let issue = check(&text).expect_err(&text);
            assert_eq!(issue.code, panda_lang::Code::DUPLICATE, "{text}\n{issue:?}");
        }
    }
    let imported = "use std.fs.read\nfn f()\n  let read = 42";
    assert_eq!(
        check(imported).unwrap_err().code,
        panda_lang::Code::DUPLICATE
    );
    check("type Page\n  print: Int\nextend Page\n  fn read_stdin() -> Int => @print\nfn f(_ x: Page) -> Int => x.read_stdin()").unwrap();
}

#[test]
fn result_obligations_belong_to_the_implementation_body() {
    let source = "interface Receiver
  fn accept(_ value: Result[Int, Overflow])

interface type Build
  fn from(_ value: Result[Int, Overflow]) -> Self

type Boxed
  n: Int

extend type Boxed as Build
  fn from(_ value: Result[Int, Overflow]) -> Self
    match value
      Ok(n) -> Boxed(n: n)
      Err(_) -> Boxed(n: 0)

fn main()
  ()";
    check(source).unwrap();
    let body = source.split_once("    match value").unwrap().0;
    rejected(&format!("{body}    Boxed(n: 0)"), "never used");
}

#[test]
fn stored_results_must_reach_a_consumer_on_every_normal_path() {
    let prefix = "fn check_path(_ ready: Bool, _ items: Array[Int])
  let stored = Int.max + 1
";
    let handle = "match stored\n      Ok(_) -> ()\n      Err(_) -> ()";
    for body in [
        format!("if ready\n    {handle}"),
        format!("while ready\n    {handle}"),
        format!("for value in items\n    {handle}"),
        format!("loop\n    if ready\n      break\n    {handle}\n    break"),
    ] {
        let program = format!("{prefix}  {body}");
        let issue = check(&program).unwrap_err();
        assert_eq!(issue.code, panda_lang::Code::UNHANDLED, "{issue:?}");
        assert_eq!(&program[issue.span.start..issue.span.end], "stored");
        assert!(issue.message.contains("path"));
        let json = issue.json("check.panda");
        assert_eq!(json["failureTypes"], serde_json::json!(["Overflow"]));
        assert_eq!(json["canPropagate"], false);
    }
    let param = "fn check_path(_ ready: Bool, _ stored: Result[Int, Overflow])
  fails Overflow

  if ready
    discard try stored";
    assert_eq!(
        check(param).unwrap_err().json("check.panda")["canPropagate"],
        true
    );
    check(&format!(
        "{prefix}  if ready\n    {handle}\n  else\n    {handle}"
    ))
    .unwrap();
    check(&format!(
        "{prefix}  while ready\n    {handle}\n    break\n  else\n    {handle}"
    ))
    .unwrap();
    check(&format!("{param}\n  else\n    fail Overflow")).unwrap();
}

#[test]
fn stored_results_do_not_carry_over_to_a_new_iteration() {
    let source = "fn looped(_ ready: Bool)
  loop
    let stored = Int.max + 1
    if ready
      continue
    match stored
      Ok(_) -> break
      Err(_) -> break";
    rejected(source, "path");
    check(&source.replace("    if ready\n      continue\n", "")).unwrap();
}

#[test]
fn short_circuiting_can_skip_a_result_argument() {
    let source = "fn success?(_ value: Result[Int, Overflow])
  match value
    Ok(_) -> true
    Err(_) -> false

fn check_path?(_ ready: Bool)
  let stored = 1 + 2
  ready and success?(stored)";
    for op in ["and", "or"] {
        let source = source.replace(" and ", &format!(" {op} "));
        rejected(&source, "path");
        check(&source.replace(
            &format!("ready {op} success?(stored)"),
            &format!("success?(stored) {op} ready"),
        ))
        .unwrap();
    }
}

#[test]
fn mismatched_generic_arguments_point_to_the_value_without_losing_inference_hints() {
    let program = |call: &str| {
        format!(
            r#"use std.collections

fn empty[T]() -> Array[T]
  []

fn nested[T](_ items: Array[Array[T]]) -> Int
  items.length()

fn main()
  let numbers = [1, 2]
  discard {call}
"#
        )
    };
    for (call, at, expected, actual) in [
        (
            "collections.sorted(numbers.view())",
            "numbers.view",
            "Array[T]",
            "View[Int]",
        ),
        ("collections.unique(1)", "1", "Array[T]", "Int"),
        (
            "nested(numbers)",
            "numbers",
            "Array[Array[T]]",
            "Array[Int]",
        ),
    ] {
        let source = program(call);
        let error = check(&source).unwrap_err();
        let data = error.json("generic.panda");
        assert_eq!(data["code"], "E0301");
        assert_eq!(data["expected"], expected);
        assert_eq!(data["actual"], actual);
        assert_eq!(&source[error.span.start..error.span.end], at);
    }
    rejected(&program("collections.sorted(empty())"), "cannot infer 'T'");
    for call in [
        "collections.sorted([])",
        "collections.sorted[String](empty())",
        "nested([[1]])",
    ] {
        check(&program(call)).unwrap();
    }
}

#[test]
fn generic_records_check_unused_fields_inference_and_storage() {
    for (source, reason) in [
        ("type Bad[T]\n  value: Missing", "unknown type 'Missing'"),
        ("type Bad[T]\n  value: T = 0", "must be T"),
        ("type Bad[T]\n  value: Bad[T]", "recursive generic record"),
        (
            "type Bad[T]\n  value: Bad[Array[T]]",
            "recursive generic record",
        ),
        ("type Bad[T]\n  value: T\n  value: T", "duplicate field"),
        ("type Bad[T, T]\n  value: T", "duplicate type parameter"),
        (
            "type Bad[T]\n  value: T\nfn f(_ x: Bad) => ()",
            "requires type arguments",
        ),
        (
            "type Bad[T]\n  value: T\nfn f(_ x: Bad[Int, Bool]) => ()",
            "requires 1 type argument",
        ),
        (
            "type Bad[T]\n  value: T\nfn f(_ x: Bad[View[Int]]) => ()",
            "ordinary storable",
        ),
        (
            "type Bad[T]\n  value: T\nfn f(_ x: Bad[Buffer[Byte]]) => ()",
            "ordinary storable",
        ),
        (
            "type Bad[T]\n  value: T\nfn main()\n  discard Bad[Int](value: true)",
            "expected Int, found Bool",
        ),
        (
            "type Bad[T]\n  value: T\nfn main()\n  discard Bad[Int](1)",
            "label",
        ),
        (
            "type Bad[T]\n  a: T\n  b: T\nfn main()\n  discard Bad(a: 1, b: true)",
            "expected Int, found Bool",
        ),
        (
            "type Bad[T]\n  value: Int\nfn main()\n  discard Bad(value: 1)",
            "cannot infer 'T'",
        ),
        (
            "type Bad[T]\n  value: T\nfn consume(_ a: Bad[Int]) => ()\nfn main()\n  consume(Bad[String](value: \"x\"))",
            "expected Bad[Int], found Bad[String]",
        ),
        (
            "type Bad[T]\n  value: T\nalias Entry = Bad[Tag]\nalias Tag = Entry",
            "cyclic type alias",
        ),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn generic_extensions_bind_self_and_do_not_rebind_receiver_parameters() {
    let decl = r#"type Box[T]
  mut value: T

alias Label = Box[String]

extend type Box[T]
  fn make(_ value: T) -> Self
    Box(value: value)

extend Box[T]
  fn set!(_ value: T)
    @value = value

  fn append!(_ other: Self)
    @value = other.value

"#;
    for (call, reason) in [
        ("discard Label.make(3)", "expected String, found Int"),
        ("discard Label.make[Int](3)", "expected 0 type argument"),
        ("item.set![Int](4)", "expected 0 type argument"),
        ("item.set!(4)", "expected String, found Int"),
        (
            "item.append!(Box.make(4))",
            "expected Box[String], found Box[Int]",
        ),
    ] {
        rejected(
            &format!("{decl}fn main()\n  mut item = Label.make(\"label\")\n  {call}"),
            reason,
        );
    }
    for (block, reason) in [
        (
            "extend Box\n  fn read() -> Int => 1",
            "requires 1 type parameter",
        ),
        (
            "extend type Box[T, U]\n  fn create() -> Int => 1",
            "requires 1 type parameter",
        ),
        (
            "extend Box[T]\n  fn read[T]() -> Int => 1",
            "duplicate type parameter",
        ),
        (
            "extend Box[T]\n  fn invalid() -> T => 4",
            "must return T, found Int",
        ),
        (
            "extend Box[T]\n  fn invalid!(_ value: T)\n    @value = value\n    fail Bounds",
            "requires 'fails Bounds'",
        ),
    ] {
        rejected(&format!("{decl}{block}"), reason);
    }
}
