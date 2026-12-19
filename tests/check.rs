use panda_lang::{check, ir::Ty, ir::Type};

fn rejected(source: &str, reason: &str) {
    let e = check(source).unwrap_err();
    assert!(
        e.message.contains(reason),
        "{}",
        e.render("test.panda", source)
    );
}

#[test]
fn signatures_cover_mutual_recursion_and_forward_calls() {
    let source = "do print(first(12))
fn first(x: Int) -> Int
  second(x)
fn second(x: Int) -> Int
  if x == 0
    first(1)
  else
    x";
    let module = check(source).unwrap();
    assert_eq!(module.functions[1].body[0].ty, Ty::Value(Type::Int));
    assert_eq!(module.functions[0].locals, [Type::Int]);
}

#[test]
fn names_and_types() {
    for (source, reason) in [
        ("fn f()\n  ()\nfn f()\n  ()", "duplicate function"),
        ("fn f(a: Bool, a: Int)\n  ()", "duplicate binding"),
        ("fn print()\n  ()", "built-in"),
        ("do print(x)", "unknown binding"),
        ("fn f()\n  1", "must return Unit"),
        ("fn f() -> Int\n  true", "must return Int"),
        ("fn f(x: Int) -> Int\n  x\nf()", "expects 1 argument"),
        ("print", "requires parentheses"),
        ("f(1)", "unknown function"),
        ("fn f() -> Int\n  x\nx = 1", "unknown binding"),
        ("fn f(x: Int)\n  x = 5", "immutable binding"),
        ("mut x = 1\nx = false", "expected Int, found Bool"),
        ("mut x = 1\nif true\n  mut x = 2", "duplicate binding"),
        ("if true\n  a = 1\ndo print(a)", "unknown binding"),
        ("do print(false)", "expected Int, found Bool"),
        ("while 1\n  ()", "expected Bool"),
        ("if true\n  2", "requires else"),
        ("if false\n  true\nelse\n  1", "incompatible branch"),
        ("true == 1", "expected Bool"),
        ("1 < false", "expected Int"),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn immutable_write_links_to_declaration() {
    let source =
        "fn f()\n  fails Overflow\n  remaining = 3\n  while remaining > 0\n    try remaining -= 1";
    let d = check(source).unwrap_err().render("a.panda", source);
    assert!(
        d.contains("a.panda:5:9: error: cannot assign to immutable binding"),
        "{d}"
    );
    assert!(d.contains("a.panda:3:3: note: immutable binding"), "{d}");
}

#[test]
fn external_effects_are_checked_at_every_call_boundary() {
    check("fn show(x: Int)\n  uses Console\n  do print(x)\ndo show(1)").unwrap();
    rejected("print(2)", "requires do");
    rejected("fn f()\n  do print(1)\ndo print(7)", "uses Console");
    rejected(
        "fn show()\n  uses Console\n  do print(1)\nfn f()\n  do show()",
        "uses Console",
    );
    rejected("fn f(x: Int) -> Int\n  x\ndo print(do f(12))", "pure call");
    rejected("fn f()\n  uses Console\n  ()\nf()", "requires do");
}

#[test]
fn failure_is_distinct_from_console_access() {
    let source = "fn echo(n: Int) -> Int
  fails Overflow
  uses Console
  do print(n)
  try (n + 1)
fn forward() -> Int
  fails Overflow
  uses Console
  try do echo(1)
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
        ("1 + 1", "unhandled"),
        ("x = 1 - 1", "unhandled"),
        ("do print(1 * 1)", "unhandled"),
        ("fn f() -> Int\n  try (2 + 3)", "fails Overflow"),
        ("fn f()\n  fail Overflow", "fails Overflow"),
        ("try (1 + 1)", "fails Overflow"),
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
            "match 1\n  Ok(x) -> x\n  Err(_) -> 0",
            "requires a fallible",
        ),
        (
            "match 1 + 2\n  Ok(x) -> x\n  Err(_) -> true",
            "incompatible branch",
        ),
        (
            "fn f()\n  fails Overflow\n  fail Overflow\n  ()",
            "unreachable",
        ),
        ("fn f()\n  fails Overflow\n  ()\nf()", "unhandled"),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn a_failing_path_does_not_constrain_the_success_type() {
    let source = "fn checked(x: Int) -> Bool
  fails Overflow
  if x < 0
    fail Overflow
  else
    x == 0";
    check(source).unwrap();
    check("fn f() -> Int\n  fails Overflow\n  fail Overflow").unwrap();
}

#[test]
fn loop_exits_are_typed_and_scoped() {
    for (source, reason) in [
        ("break", "outside a loop"),
        ("continue", "outside a loop"),
        ("loop\n  break\nelse\n  ()", "no natural exit"),
        ("while true\n  break 1", "requires an else"),
        ("for i in [1]\n  break i\nelse\n  true", "incompatible loop"),
        (
            "loop\n  if true\n    break true\n  break 4",
            "incompatible break",
        ),
        ("for i in []\n  ()\nelse\n  do print(i)", "unknown binding"),
        ("for i in [1]\n  i = 2", "immutable binding"),
        ("for i in 1\n  ()", "expected Array"),
        ("a = [1, true]", "integer literals"),
        ("while false\n  continue\n  do print(1)", "unreachable"),
    ] {
        rejected(source, reason);
    }
}

#[test]
fn arguments_grant_non_overlapping_write_permission() {
    let swap = "fn swap(mut a: Int, mut b: Int)\n  ()\nmut x = 1\nmut y = 2\nz = 3\n";
    for (call, reason) in [
        ("swap(x, mut y)", "requires mut"),
        ("swap(mut z, mut y)", "immutable binding"),
        ("swap(mut x, mut x)", "overlapping mutable"),
        ("swap(mut x, mut 2)", "writable binding"),
        ("do print(mut x)", "unexpected mut"),
    ] {
        rejected(&format!("{swap}{call}"), reason);
    }
    rejected(
        "fn f(mut a: Int, n: Int) -> Int\n  n\nmut x = 0\nf(mut x, f(mut x, 1))",
        "overlapping mutable",
    );
}

#[test]
fn record_and_receiver_constraints() {
    let record = "type Pair\n  x: Int\n  y: Int\nextend Pair\n  fn set!()\n    @x = 0\n";
    for (rest, reason) in [
        ("p = Pair(1,2)\np.set!()", "immutable"),
        ("p = Pair(1,2)\np.x = 0", "immutable"),
        ("Pair(1,2).set!()", "writable binding"),
        ("extend Pair\n  fn f()\n    @x = 3", "immutable"),
        ("extend Pair\n  fn f()\n    @set!()", "immutable"),
        ("extend Pair\n  fn f() -> Int\n    x", "unknown binding"),
        ("extend Pair\n  fn f?() -> Int\n    1", "predicate"),
        ("Pair(1,2).missing", "unknown field"),
        ("Pair(1,2).missing()", "unknown method"),
        ("set!(Pair(1,2))", "unknown function"),
        ("Pair(1)", "expects 2"),
        ("Pair(true,2)", "expected Int"),
        (
            "fn f(mut p: Pair, mut a: Int)\n  ()\nmut p = Pair(1,2)\nf(mut p, mut p.x)",
            "overlapping mutable",
        ),
        (
            "type Other\n  x: Int\n  y: Int\nfn f(p: Pair)\n  ()\nf(Other(1,2))",
            "expected Pair, found Other",
        ),
    ] {
        rejected(&format!("{record}{rest}"), reason);
    }
    rejected("type Bad\n  x: Bad", "recursive record");
    rejected("type A\n  b: B\ntype B\n  a: A", "recursive record");
    rejected("type Bad\n  x: Int\n  x: Bool", "duplicate field");
    rejected("fn f(v: Absent)\n  ()", "unknown type");
}

#[test]
fn enum_exhaustiveness_and_failure_sets() {
    let source =
        "type Problem\n  Missing\n  Invalid\nfn lookup() -> Int\n  fails Problem\n  fail Invalid\n";
    for (suffix, message) in [
        ("match Missing\n  Missing -> 0", "missing Invalid"),
        (
            "match Invalid\n  Invalid -> 1\n  Invalid -> 2",
            "duplicate pattern",
        ),
        (
            "match Invalid\n  Invalid -> 1\n  Missing -> true",
            "incompatible branch",
        ),
        (
            "match Invalid\n  _ -> 1\n  Missing -> 2",
            "unreachable pattern",
        ),
        (
            "match Invalid\n  Overflow -> 1",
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
        &format!("{module}\ndo job()"),
        "uses Clock, FileSystem.Read, FileSystem.Write",
    );
    rejected("effects A = B\neffects B = A", "cyclic effect alias");
    rejected(
        "effects A = Console\neffects A = Network",
        "duplicate effect",
    );
    rejected("fn f()\n  uses Consol\n  ()", "unknown effect");
    rejected(
        "effects Output = Console\nfn f()\n  uses Output\n  ()\nf()",
        "requires do",
    );
}

#[test]
fn stored_results_require_explicit_handling() {
    for (program, reason) in [
        ("r = 1 + 2\ndo print(2)", "never used"),
        ("r = 1 + 2\ndo print(r)", "unhandled"),
        ("mut r = 1 + 2", "immutable"),
        ("fn ignore(x: Result[Int, Overflow])\n  ()", "never used"),
        (
            "fn bad() -> Result[Bool, Overflow]\n  1 + 3",
            "must return Result[Bool, Overflow]",
        ),
        ("while false\n  1 + 1", "unhandled"),
        (
            "fn f() -> Result[Int, Overflow]\n  fails Overflow\n  1 + 1\nmatch f()\n  Ok(_) -> ()\n  Err(_) -> ()",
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
  Item(5)
";
    for call in [
        "Item(3).show()",
        "do print(read().n)",
        "do read().show()",
        "do Item(1).update().show()",
        "do print((read()).n)",
        "(Item(4)).show()",
        "值 = Item(2)\n值.show()",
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
    let source = "值 = 2\ndo print(值 < 3)";
    let report = check(source).unwrap_err().render("input.panda", source);
    assert!(report.contains("input.panda:2:12:"));
    assert_eq!(report.lines().nth(2).unwrap().find('^'), Some(14));
}
