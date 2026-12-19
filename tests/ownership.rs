use panda_lang::{Code, check, compile, execute};

fn rejected(program: &str, code: Code) {
    let issue = check(program).unwrap_err();
    assert_eq!(issue.code, code, "{}", issue.render("input.panda", program));
}

fn output(program: &str) -> String {
    let bytes = compile(program).unwrap_or_else(|d| panic!("{}", d.render("input.panda", program)));
    let mut text = vec![];
    execute(&bytes, &mut text).unwrap();
    String::from_utf8(text).unwrap()
}

#[test]
fn take_requires_explicit_permission_and_preserves_the_moved_value() {
    let prefix = "fn consume(take data: Array[Int])
  uses Console
  for n in data
    do print(n)
a = [9, 7]
";
    assert_eq!(output(&format!("{prefix}do consume(take a)")), "9\n7\n");
    rejected(&format!("{prefix}do consume(a)"), Code::TAKE);
    rejected("a = 1\ndo print(take a)", Code::TAKE);
    rejected("fn invalid(mut v: Int) -> Int\n  take v", Code::TAKE);
    rejected("x = take 1", Code::TAKE);
    rejected("type Box\n  n: Int\nb = Box(2)\nx = take b.n", Code::TAKE);

    let program = format!("{prefix}do consume(take a)\nfor n in a\n  do print(n)");
    let issue = check(&program).unwrap_err();
    assert_eq!(issue.code, Code::MOVE);
    assert_eq!(&program[issue.span.start..issue.span.end], "a");
    let origin = issue.related.unwrap().0;
    assert_eq!(&program[origin.start..origin.end], "take");
}

#[test]
fn move_checks_follow_argument_order_and_active_mutable_loans() {
    let decl = "fn f(mut a: Int, take b: Int)\n  ()\nmut x = 3\n";
    rejected(&format!("{decl}f(mut x, take x)"), Code::BORROW);
    rejected(
        "fn f(take a: Int, mut b: Int)\n  ()\nmut x = 3\nf(take x, mut x)",
        Code::MOVE,
    );
    rejected(
        "fn f(take a: Int, take b: Int)\n  ()\nx = 3\nf(take x, take x)",
        Code::MOVE,
    );
    check("fn f(a: Int, take b: Int)\n  ()\nx = 3\nf(x, take x)").unwrap();
}

#[test]
fn disjoint_paths_and_whole_value_reinitialization() {
    let branch = "fn choose(x: Int, yes: Bool) -> Int
  if yes
    take x
  else
    take x
do print(choose(7, true))";
    assert_eq!(output(branch), "7\n");
    let conditional = "mut x = 1\nif true\n  y = take x\n";
    rejected(&format!("{conditional}do print(x)"), Code::MOVE);
    assert_eq!(output(&format!("{conditional}x = 5\ndo print(x)")), "5\n");
    rejected(
        "type Point\n  x: Int\nmut p = Point(0)\nq = take p\np.x = 1",
        Code::MOVE,
    );
    check("fn f(x: Int, bad: Bool) -> Int\n  fails Overflow\n  if bad\n    y = take x\n    fail Overflow\n  x").unwrap();
}

#[test]
fn loops_account_for_back_edges_break_continue_and_rebinding() {
    rejected("x = 1\nwhile true\n  y = take x\n  continue", Code::MOVE);
    rejected(
        "x = 1\nfor n in [1, 2]\n  y = take x\nelse\n  do print(x)",
        Code::MOVE,
    );
    rejected(
        "x = 1\nloop\n  y = take x\n  break\ndo print(x)",
        Code::MOVE,
    );
    check("x = 1\nloop\n  break take x").unwrap();
    check("x = [1, 2]\nfor n in take x\n  item = take n").unwrap();
    let loop_reinit = "mut n = 1
for value in [2,3]
  old = take n
  do print(old)
  n = value
do print(n)";
    assert_eq!(output(loop_reinit), "1\n2\n3\n");
}

#[test]
fn taking_an_argument_is_permanent_even_if_the_call_fails() {
    let source = "fn consume(take data: Array[Int])
  fails Overflow
  fail Overflow
input = [1]
match consume(take input)
  Ok(_) -> ()
  Err(_) ->
    for n in input
      do print(n)";
    rejected(source, Code::MOVE);
}

#[test]
fn buffers_require_unique_ownership_or_a_bounded_loan() {
    let prefix = "fn inspect(b: Buffer[Int]) -> Int\n  b.length()\nmut a = Buffer(4, 1)\n";
    assert_eq!(
        output(&format!(
            "{prefix}do print(inspect(a))\nmut b = take a\nb.fill!(7)\ndo print(inspect(b))"
        )),
        "4\n4\n"
    );
    for (invalid, code) in [
        ("other = a", Code::TAKE),
        ("b = take a\ndo print(a.length())", Code::MOVE),
        (
            "fn steal(data: Buffer[Int]) -> Buffer[Int]\n  take data",
            Code::BORROW,
        ),
        (
            "fn replace(mut data: Buffer[Int])\n  data = Buffer(1, 2)",
            Code::BORROW,
        ),
        ("type Bad\n  field: Buffer[Int]", Code::ESCAPE),
        ("for n in a\n  a.fill!(1)", Code::BORROW),
        ("for n in a\n  b = take a", Code::BORROW),
        ("for n in a\n  a = Buffer(3, 1)", Code::BORROW),
        (
            "fn f(x: Buffer[Int], mut y: Buffer[Int])\n  ()\nf(a, mut a)",
            Code::BORROW,
        ),
        (
            "fn f(mut y: Buffer[Int], x: Buffer[Int])\n  ()\nf(mut a, a)",
            Code::BORROW,
        ),
        (
            "fn f(x: Buffer[Int], take y: Buffer[Int])\n  ()\nf(a, take a)",
            Code::BORROW,
        ),
        (
            "fn f(mut a: Buffer[Int], mut b: Buffer[Int])\n  ()\nf(mut a, mut a)",
            Code::MUTATION,
        ),
    ] {
        rejected(&format!("{prefix}{invalid}"), code);
    }
}

#[test]
fn no_failure_can_escape_after_an_in_place_write() {
    for body in [
        "  a.fill!(1)\n  fail Bounds",
        "  try a.set!(0, 1)\n  try b.set!(0, 2)",
        "  for i in [0, 1]\n    try a.set!(i, 1)",
        "  while true\n    try a.set!(0, 1)\n    continue",
        "  if flag\n    a.fill!(1)\n  try b.set!(0, 1)",
        "  loop\n    a.fill!(1)\n    break\n  fail Bounds",
        "  try change(mut a)\n  try change(mut b)",
        "  match change(mut a)\n    Ok(_) -> fail Bounds\n    Err(_) -> ()",
        "  a.fill!(1)\n  n = try (Int.max + 1)",
        "  if flag\n    try change(mut a)\n  fail Overflow",
    ] {
        let source = format!(
            "fn change(mut value: Buffer[Int])
  fails Bounds
  try value.set!(0, 1)
fn unsafe_order(mut a: Buffer[Int], mut b: Buffer[Int], flag: Bool)
  fails Bounds, Overflow
{body}"
        );
        let issue = check(&source).unwrap_err();
        assert_eq!(issue.code, Code::ATOMICITY, "{source}: {issue:?}");
        assert!(issue.related.is_some());
    }
}

#[test]
fn nested_recovery_preserves_changes_completed_before_a_failed_call() {
    let source = "fn change(mut target: Buffer[Int], index: Int)
  fails Bounds
  try target.set!(index, 9)
fn edit(mut data: Buffer[Int])
  fails Bounds
  match change(mut data, 0)
    Ok(_) -> ()
    Err(reason) -> fail reason
  match change(mut data, 10)
    Ok(_) -> ()
    Err(_) -> ()
mut data = Buffer(2, 3)
match edit(mut data)
  Ok(_) -> do print(1)
  Err(_) -> do print(0)
for n in data
  do print(n)";
    assert_eq!(output(source), "1\n9\n3\n");
    assert_eq!(
        output(&source.replace("Buffer(2, 3)", "Buffer(0, 3)")),
        "0\n"
    );
}

#[test]
fn preparing_both_buffers_and_local_drafts_before_committing_is_legal() {
    let source = "fn replace(mut a: Buffer[Int], mut b: Buffer[Int], n: Int)
  fails Bounds, Overflow
  mut draft = Buffer(1, 0)
  draft.fill!(7)
  value = try (n + 1)
  first = try draft.get(0)
  a.fill!(first)
  b.fill!(value)
mut left = Buffer(1, 1)
mut right = Buffer(1, 2)
match replace(mut left, mut right, Int.max)
  Ok(_) -> do print(1)
  Err(_) -> do print(0)
for n in left
  do print(n)
for n in right
  do print(n)";
    assert_eq!(output(source), "0\n1\n2\n");
    assert_eq!(output(&source.replace("Int.max", "4")), "1\n7\n5\n");
}

#[test]
fn stored_error_is_not_the_failure_of_the_mutating_call() {
    let source = "fn store(mut data: Buffer[Int]) -> Result[Int, Bounds]
  data.fill!(2)
  data.get(9)
fn propagate(mut data: Buffer[Int]) -> Int
  fails Bounds
  try store(mut data)";
    rejected(source, Code::ATOMICITY);
}
