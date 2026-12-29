use panda_lang::{Code, check, compile, execute};

fn rejected(program: &str, code: Code) {
    let issue = check(program).unwrap_err();
    assert_eq!(issue.code, code, "{}", issue.render("input.pnd", program));
}

fn output(program: &str) -> String {
    let bytes = compile(program).unwrap_or_else(|d| panic!("{}", d.render("input.pnd", program)));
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
fn main()
  uses Console

  a = [9, 7]
";
    assert_eq!(output(&format!("{prefix}  do consume(take a)")), "9\n7\n");
    rejected(&format!("{prefix}  do consume(a)"), Code::TAKE);
    rejected(
        "fn main()\n  uses Console\n\n  a = 1\n  do print(take a)",
        Code::TAKE,
    );
    rejected("fn invalid(mut v: Int) -> Int\n  take v", Code::TAKE);
    rejected("fn main()\n  x = take 1", Code::TAKE);
    rejected(
        "type Box\n  n: Int\nfn main()\n  b = Box(2)\n  x = take b.n",
        Code::TAKE,
    );

    let program = format!("{prefix}  do consume(take a)\n  for n in a\n    do print(n)");
    let issue = check(&program).unwrap_err();
    assert_eq!(issue.code, Code::MOVE);
    assert_eq!(&program[issue.span.start..issue.span.end], "a");
    let origin = issue.related.unwrap().0;
    assert_eq!(&program[origin.start..origin.end], "take");
}

#[test]
fn move_checks_follow_argument_order_and_active_mutable_loans() {
    let decl = "fn f(mut a: Int, take b: Int)\n  ()\nfn main()\n  mut x = 3\n";
    rejected(&format!("{decl}  f(mut x, take x)"), Code::BORROW);
    rejected(
        "fn f(take a: Int, mut b: Int)\n  ()\nfn main()\n  mut x = 3\n  f(take x, mut x)",
        Code::MOVE,
    );
    rejected(
        "fn f(take a: Int, take b: Int)\n  ()\nfn main()\n  x = 3\n  f(take x, take x)",
        Code::MOVE,
    );
    check("fn f(a: Int, take b: Int)\n  ()\nfn main()\n  x = 3\n  f(x, take x)").unwrap();
}

#[test]
fn disjoint_paths_and_whole_value_reinitialization() {
    let branch = "fn choose(x: Int, yes: Bool) -> Int
  if yes
    take x
  else
    take x
fn main()
  uses Console

  do print(choose(7, true))";
    assert_eq!(output(branch), "7\n");
    let conditional = "fn main()\n  uses Console\n\n  mut x = 1\n  if true\n    y = take x\n";
    rejected(&format!("{conditional}  do print(x)"), Code::MOVE);
    assert_eq!(
        output(&format!("{conditional}  x = 5\n  do print(x)")),
        "5\n"
    );
    rejected(
        "type Point\n  x: Int\nfn main()\n  mut p = Point(0)\n  q = take p\n  p.x = 1",
        Code::MOVE,
    );
    check("fn f(x: Int, bad: Bool) -> Int\n  fails Overflow\n  if bad\n    y = take x\n    fail Overflow\n  x").unwrap();
}

#[test]
fn loops_account_for_back_edges_break_continue_and_rebinding() {
    rejected(
        "fn main()\n  x = 1\n  while true\n    y = take x\n    continue",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  uses Console\n\n  x = 1\n  for n in [1, 2]\n    y = take x\n  else\n    do print(x)",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  uses Console\n\n  x = 1\n  loop\n    y = take x\n    break\n  do print(x)",
        Code::MOVE,
    );
    check("fn main()\n  x = 1\n  result = loop\n    break take x").unwrap();
    check("fn main()\n  x = [1, 2]\n  for n in take x\n    item = take n").unwrap();
    let loop_reinit = "fn main()
  uses Console

  mut n = 1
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
fn main()
  uses Console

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
    let prefix = "fn inspect(b: Buffer[Int]) -> Int\n  b.length()\nfn main()\n  uses Console\n\n  mut a = Buffer(4, 1)\n";
    assert_eq!(
        output(&format!(
            "{prefix}  do print(inspect(a))\n  mut b = take a\n  b.fill!(7)\n  do print(inspect(b))"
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
        let (declarations, body) = if invalid.starts_with("fn f(") {
            invalid.rsplit_once('\n').unwrap()
        } else if invalid.starts_with("fn ") || invalid.starts_with("type ") {
            (invalid, "")
        } else {
            ("", invalid)
        };
        let body = body.replace('\n', "\n  ");
        rejected(&format!("{declarations}\n{prefix}  {body}"), code);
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
fn main()
  uses Console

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
fn main()
  uses Console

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

#[test]
fn view_lifetimes_end_at_last_read_including_aliases_and_checked_slices() {
    for ctor in ["Array", "Buffer"] {
        let example = |body: &str| {
            format!(
                "fn main()\n  uses Console\n\n  mut a = {ctor}(4, 3)\n  v = a.view()\n  {}",
                body.replace('\n', "\n  ")
            )
        };
        for change in ["a.fill!(8)", "a = Buffer(4, 1)", "other = take a"] {
            let change = change.replace("Buffer", ctor);
            let source = example(&format!("{change}\ndo print(v.length())"));
            let issue = check(&source).unwrap_err();
            assert_eq!(issue.code, Code::BORROW, "{source}");
            assert!(issue.related.is_some());
            let after = example(&format!("do print(v.length())\n{change}"));
            check(&after).unwrap();
        }
        for body in [
            "v2 = v\na.fill!(2)\ndo print(v2.length())",
            "if true\n  a.fill!(2)\ndo print(v.length())",
            "for x in [0, 1]\n  do print(v.length())\n  a.fill!(2)",
            "for n in v\n  a.fill!(2)",
            "r = a.view(1..2)\na.fill!(3)\nmatch r\n  Ok(s) -> do print(s.length())\n  Err(_) -> ()",
            "match a.view(0..3)\n  Ok(s) ->\n    a.fill!(0)\n    do print(s.length())\n  Err(_) -> ()",
        ] {
            rejected(&example(body), Code::BORROW);
        }
        check(&example(
            "if true\n  do print(v.length())\nelse\n  a.fill!(8)",
        ))
        .unwrap();
        check(&example(
            "for i in [1, 2]\n  part = a.view()\n  do print(part.length())\n  a.fill!(i)",
        ))
        .unwrap();
    }
}

#[test]
fn views_cannot_escape_or_grant_write_permission() {
    for source in [
        "type Row\n  cells: View[Int]",
        "fn local() -> View[Int]\n  data = Array(5, 7)\n  data.view()",
        "fn forward(v: View[Int]) -> View[Int]\n  v",
        "fn indirect() -> Result[View[Int], Bounds]\n  data = [1]\n  data.view(0..1)",
        "fn main()\n  view = Buffer(1, 1).view()",
        "fn main()\n  v = [1,2].view()",
        "fn make() -> Array[Int]\n  [1]\nfn main()\n  v = make().view()",
        "fn main()\n  v = if true\n    a = [1]\n    a.view()\n  else\n    b = [2]\n    b.view()",
    ] {
        rejected(source, Code::ESCAPE);
    }
    for source in [
        "fn main()\n  a = [3]\n  mut v = a.view()",
        "fn main()\n  a = [3]\n  v = a.view()\n  x = take v",
        "fn f(mut data: View[Int])\n  ()",
        "fn f(take data: View[Int])\n  ()",
        "fn f(mut x: Buffer[Int], v: View[Int])\n  ()\nfn main()\n  mut a = Buffer(3, 5)\n  f(mut a, a.view())",
        "fn f(v: View[Int], mut x: Array[Int])\n  ()\nfn main()\n  mut a = Array(3, 5)\n  v = a.view()\n  f(v, mut a)",
        "type T\n  data: Array[Int]\nfn main()\n  uses Console\n\n  mut r = T([1])\n  v = r.data.view()\n  r.data = [9]\n  do print(v.length())",
    ] {
        rejected(source, Code::BORROW);
    }
}

#[test]
fn views_share_the_original_data_through_nested_calls_and_slices() {
    let source = "fn show(v: View[Int])
  fails Bounds
  uses Console
  sub = try v.view(1..3)
  do print(sub.length())
  do print(try sub.get(0))
  for x in sub
    do print(x)
fn main()
  uses Console

  a = [9, 8, 7, 6, 5]
  r = a.view(1..4)
  match r
    Ok(mid) ->
      match do show(mid)
        Ok(_) -> ()
        Err(_) -> do print(-2)
    Err(_) -> do print(-1)";
    assert_eq!(output(source), "2\n7\n7\n6\n");
    assert_eq!(output(&source.replace("1..4", "1..2")), "-2\n");
    assert_eq!(output(&source.replace("1..4", "2..6")), "-1\n");
}

#[test]
fn range_endpoints_and_view_reads_are_checked_in_full_width() {
    for (bounds, expected) in [
        ("0..0", "0\n"),
        ("0..3", "3\n"),
        ("3..3", "0\n"),
        ("1..2", "1\n"),
        ("0..4", "-1\n"),
        ("-1..2", "-1\n"),
        ("0..-1", "-1\n"),
        ("3..2", "-1\n"),
        ("Int.min..Int.max", "-1\n"),
        ("0..4294967296", "-1\n"),
        ("Int.max..Int.max", "-1\n"),
    ] {
        let src = format!(
            "fn main()\n  uses Console\n\n  a = [7, 8, 9]\n  match a.view({bounds})\n    Ok(s) -> do print(s.length())\n    Err(_) -> do print(-1)"
        );
        assert_eq!(output(&src), expected, "{bounds}");
    }
    assert_eq!(
        output(
            "fn main()\n  uses Console\n\n  a = []\n  v = a.view()\n  for n in v\n    do print(n)\n  match v.get(0)\n    Ok(n) -> do print(n)\n    Err(_) -> do print(-1)"
        ),
        "-1\n"
    );
}
