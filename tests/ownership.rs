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
