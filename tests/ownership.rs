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
    let prefix = "fn consume(take _ data: Array[Int])
  uses Console
  for n in data
    do print(n)
fn main()
  uses Console

  let a = [9, 7]
";
    assert_eq!(output(&format!("{prefix}  do consume(take a)")), "9\n7\n");
    rejected(&format!("{prefix}  do consume(a)"), Code::TAKE);
    rejected(
        "fn main()\n  uses Console\n\n  let a = 1\n  do print(take a)",
        Code::TAKE,
    );
    rejected("fn invalid(mut _ v: Int) -> Int\n  take v", Code::TAKE);
    rejected("fn main()\n  let x = take 1", Code::TAKE);
    rejected(
        "type Box\n  n: Int\nfn main()\n  let b = Box(n: 2)\n  let x = take b.n",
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
    let decl = "fn f(mut _ a: Int, take _ b: Int)\n  ()\nfn main()\n  mut x = 3\n";
    rejected(&format!("{decl}  f(mut x, take x)"), Code::BORROW);
    rejected(
        "fn f(take _ a: Int, mut _ b: Int)\n  ()\nfn main()\n  mut x = 3\n  f(take x, mut x)",
        Code::MOVE,
    );
    rejected(
        "fn f(take _ a: Int, take _ b: Int)\n  ()\nfn main()\n  let x = 3\n  f(take x, take x)",
        Code::MOVE,
    );
    check("fn f(_ a: Int, take _ b: Int)\n  ()\nfn main()\n  let x = 3\n  f(x, take x)").unwrap();
}

#[test]
fn disjoint_paths_and_whole_value_reinitialization() {
    let branch = "fn choose(_ x: Int, _ yes: Bool) -> Int
  if yes
    take x
  else
    take x
fn main()
  uses Console

  do print(choose(7, true))";
    assert_eq!(output(branch), "7\n");
    let conditional = "fn main()\n  uses Console\n\n  mut x = 1\n  if true\n    let y = take x\n";
    rejected(&format!("{conditional}  do print(x)"), Code::MOVE);
    assert_eq!(
        output(&format!("{conditional}  x = 5\n  do print(x)")),
        "5\n"
    );
    rejected(
        "type Point\n  mut x: Int\nfn main()\n  mut p = Point(x: 0)\n  let q = take p\n  p.x = 1",
        Code::MOVE,
    );
    check("fn f(_ x: Int, _ bad: Bool) -> Int\n  fails Overflow\n  if bad\n    let y = take x\n    fail Overflow\n  x").unwrap();
}

#[test]
fn loops_account_for_back_edges_break_continue_and_rebinding() {
    rejected(
        "fn main()\n  let x = 1\n  while true\n    let y = take x\n    continue",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  uses Console\n\n  let x = 1\n  for n in [1, 2]\n    let y = take x\n  else\n    do print(x)",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  uses Console\n\n  let x = 1\n  loop\n    let y = take x\n    break\n  do print(x)",
        Code::MOVE,
    );
    check("fn main()\n  let x = 1\n  let result = loop\n    break take x").unwrap();
    check("fn main()\n  let x = [1, 2]\n  for n in take x\n    let item = take n").unwrap();
    let loop_reinit = "fn main()
  uses Console

  mut n = 1
  for value in [2,3]
    let old = take n
    do print(old)
    n = value
  do print(n)";
    assert_eq!(output(loop_reinit), "1\n2\n3\n");
}

#[test]
fn taking_an_argument_is_permanent_even_if_the_call_fails() {
    let source = "fn consume(take _ data: Array[Int])
  fails Overflow
  fail Overflow
fn main()
  uses Console

  let input = [1]
  match consume(take input)
    Ok(_) -> ()
    Err(_) ->
      for n in input
        do print(n)";
    rejected(source, Code::MOVE);
}

#[test]
fn buffers_require_unique_ownership_or_a_bounded_loan() {
    let prefix = "fn inspect(_ b: Buffer[Int]) -> Int\n  b.length()\nfn main()\n  uses Console\n\n  mut a = Buffer(4, 1)\n";
    assert_eq!(
        output(&format!(
            "{prefix}  do print(inspect(a))\n  mut b = take a\n  b.fill!(7)\n  do print(inspect(b))"
        )),
        "4\n4\n"
    );
    for (invalid, code) in [
        ("let other = a", Code::TAKE),
        ("let b = take a\ndo print(a.length())", Code::MOVE),
        (
            "fn steal(_ data: Buffer[Int]) -> Buffer[Int]\n  take data",
            Code::BORROW,
        ),
        (
            "fn replace(mut _ data: Buffer[Int])\n  data = Buffer(1, 2)",
            Code::BORROW,
        ),
        ("type Bad\n  field: Buffer[Int]", Code::ESCAPE),
        ("for n in a\n  a.fill!(1)", Code::BORROW),
        ("for n in a\n  let b = take a", Code::BORROW),
        ("for n in a\n  a = Buffer(3, 1)", Code::BORROW),
        (
            "fn f(_ x: Buffer[Int], mut _ y: Buffer[Int])\n  ()\nf(a, mut a)",
            Code::BORROW,
        ),
        (
            "fn f(mut _ y: Buffer[Int], _ x: Buffer[Int])\n  ()\nf(mut a, a)",
            Code::BORROW,
        ),
        (
            "fn f(_ x: Buffer[Int], take _ y: Buffer[Int])\n  ()\nf(a, take a)",
            Code::BORROW,
        ),
        (
            "fn f(mut _ a: Buffer[Int], mut _ b: Buffer[Int])\n  ()\nf(mut a, mut a)",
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
        "  a.fill!(1)\n  if flag\n    fail Bounds",
        "  try a.set!(0, 1)\n  if flag\n    fail Overflow",
        "  try change(mut a)\n  if flag\n    fail Overflow",
        "  try a.set!(0, 1)\n  try b.set!(0, 2)",
        "  for i in [0, 1]\n    try a.set!(i, 1)",
        "  while true\n    try a.set!(0, 1)\n    continue",
        "  if flag\n    a.fill!(1)\n  try b.set!(0, 1)",
        "  loop\n    a.fill!(1)\n    break\n  fail Bounds",
        "  try change(mut a)\n  try change(mut b)",
        "  match change(mut a)\n    Ok(_) -> fail Bounds\n    Err(_) -> ()",
        "  a.fill!(1)\n  let n = try (Int.max + 1)",
        "  if flag\n    try change(mut a)\n  fail Overflow",
    ] {
        let source = format!(
            "fn change(mut _ value: Buffer[Int])
  fails Bounds
  try value.set!(0, 1)
fn unsafe_order(mut _ a: Buffer[Int], mut _ b: Buffer[Int], _ flag: Bool)
  fails Bounds, Overflow
{body}"
        );
        let issue = check(&source).unwrap_err();
        assert_eq!(issue.code, Code::ATOMICITY, "{source}: {issue:?}");
        assert!(issue.related.is_some());
    }
}

#[test]
fn delayed_stores_preserve_visible_operands_observers_and_ordinary_returns() {
    let source = "fn value(_ n: Int) -> Int
  uses Console
  do print(n)
  n

fn noisy(mut _ a: Array[Int], _ reject: Bool)
  fails Bounds
  uses Console
  a.fill!(do value(7))
  if reject
    fail Bounds

fn observed(mut _ a: Array[Int])
  fails Bounds
  a.fill!(3)
  if a.get(0).value_or(0) == 3
    fail Bounds

fn earlier_write(mut _ a: Array[Int], _ reject: Bool)
  fails Bounds, Overflow
  a.fill!(2)
  try a.set!(0, 6)
  if reject
    fail Overflow

fn returns_error(mut _ a: Array[Int]) -> Result[Unit, Bounds]
  a.fill!(5)
  Err(Bounds)

fn main()
  uses Console
  mut a = Array(2, 1)
  do print((do noisy(mut a, true)).err?())
  do print(a.get(0).value_or(-1))
  do print(observed(mut a).err?())
  do print(a.get(0).value_or(-1))
  do print(earlier_write(mut a, true).err?())
  do print(a.get(0).value_or(-1))
  do print(returns_error(mut a).err?())
  do print(a.get(0).value_or(-1))";
    assert_eq!(output(source), "7\ntrue\n1\ntrue\n1\ntrue\n1\ntrue\n5\n");
}

#[test]
fn nested_recovery_preserves_changes_completed_before_a_failed_call() {
    let source = "fn change(mut _ target: Buffer[Int], _ index: Int)
  fails Bounds
  try target.set!(index, 9)
fn edit(mut _ data: Buffer[Int])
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
    let source = "fn replace(mut _ a: Buffer[Int], mut _ b: Buffer[Int], _ n: Int)
  fails Bounds, Overflow
  mut draft = Buffer(1, 0)
  draft.fill!(7)
  let value = try (n + 1)
  let first = try draft.get(0).require(Bounds)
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
    let source = "fn store(mut _ data: Buffer[Int]) -> Result[Int, Bounds]
  data.fill!(2)
  data.get(9).require(Bounds)
fn propagate(mut _ data: Buffer[Int]) -> Int
  fails Bounds
  try store(mut data)";
    rejected(source, Code::ATOMICITY);
}

#[test]
fn view_lifetimes_end_at_last_read_including_aliases_and_checked_slices() {
    for ctor in ["Array", "Buffer"] {
        let example = |body: &str| {
            format!(
                "fn main()\n  uses Console\n\n  mut a = {ctor}(4, 3)\n  let v = a.view()\n  {}",
                body.replace('\n', "\n  ")
            )
        };
        for change in ["a.fill!(8)", "a = Buffer(4, 1)", "let other = take a"] {
            let change = change.replace("Buffer", ctor);
            let source = example(&format!("{change}\ndo print(v.length())"));
            let issue = check(&source).unwrap_err();
            assert_eq!(issue.code, Code::BORROW, "{source}");
            assert!(issue.related.is_some());
            let after = example(&format!("do print(v.length())\n{change}"));
            check(&after).unwrap();
        }
        for body in [
            "let v2 = v\na.fill!(2)\ndo print(v2.length())",
            "if true\n  a.fill!(2)\ndo print(v.length())",
            "for x in [0, 1]\n  do print(v.length())\n  a.fill!(2)",
            "for n in v\n  a.fill!(2)",
            "let r = a.view(1..2)\na.fill!(3)\nmatch r\n  Ok(s) -> do print(s.length())\n  Err(_) -> ()",
            "match a.view(0..3)\n  Ok(s) ->\n    a.fill!(0)\n    do print(s.length())\n  Err(_) -> ()",
        ] {
            rejected(&example(body), Code::BORROW);
        }
        check(&example(
            "if true\n  do print(v.length())\nelse\n  a.fill!(8)",
        ))
        .unwrap();
        check(&example(
            "for i in [1, 2]\n  let part = a.view()\n  do print(part.length())\n  a.fill!(i)",
        ))
        .unwrap();
    }
}

#[test]
fn views_cannot_escape_or_grant_write_permission() {
    for source in [
        "type Row\n  cells: View[Int]",
        "fn local() -> View[Int]\n  let data = Array(5, 7)\n  data.view()",
        "fn forward(_ v: View[Int]) -> View[Int]\n  v",
        "fn indirect() -> Result[View[Int], Bounds]\n  let data = [1]\n  data.view(0..1)",
        "fn main()\n  let view = Buffer(1, 1).view()",
        "fn main()\n  let v = [1,2].view()",
        "fn make() -> Array[Int]\n  [1]\nfn main()\n  let v = make().view()",
        "fn main()\n  let v = if true\n    let a = [1]\n    a.view()\n  else\n    let b = [2]\n    b.view()",
    ] {
        rejected(source, Code::ESCAPE);
    }
    for source in [
        "fn main()\n  let a = [3]\n  mut v = a.view()",
        "fn main()\n  let a = [3]\n  let v = a.view()\n  let x = take v",
        "fn f(mut _ data: View[Int])\n  ()",
        "fn f(take _ data: View[Int])\n  ()",
        "fn f(mut _ x: Buffer[Int], _ v: View[Int])\n  ()\nfn main()\n  mut a = Buffer(3, 5)\n  f(mut a, a.view())",
        "fn f(_ v: View[Int], mut _ x: Array[Int])\n  ()\nfn main()\n  mut a = Array(3, 5)\n  let v = a.view()\n  f(v, mut a)",
        "type T\n  mut data: Array[Int]\nfn main()\n  uses Console\n\n  mut r = T(data: [1])\n  let v = r.data.view()\n  r.data = [9]\n  do print(v.length())",
    ] {
        rejected(source, Code::BORROW);
    }
}

#[test]
fn views_share_the_original_data_through_nested_calls_and_slices() {
    let source = "fn show(_ v: View[Int])
  fails Bounds
  uses Console
  let sub = try v.view(1..3)
  do print(sub.length())
  do print(try sub.get(0).require(Bounds))
  for x in sub
    do print(x)
fn main()
  uses Console

  let a = [9, 8, 7, 6, 5]
  let r = a.view(1..4)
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
            "fn main()\n  uses Console\n\n  let a = [7, 8, 9]\n  match a.view({bounds})\n    Ok(s) -> do print(s.length())\n    Err(_) -> do print(-1)"
        );
        assert_eq!(output(&src), expected, "{bounds}");
    }
    assert_eq!(
        output(
            "fn main()\n  uses Console\n\n  let a = []\n  let v = a.view()\n  for n in v\n    do print(n)\n  match v.get(0)\n    Some(n) -> do print(n)\n    None -> do print(-1)"
        ),
        "-1\n"
    );
}

#[test]
fn byte_windows_track_lifetimes_across_both_storage_kinds() {
    rejected(
        "fn leak(_ value: String) -> View[Byte] => value.bytes()",
        Code::ESCAPE,
    );
    rejected(
        "fn main()\n  mut data = Buffer[Byte](4, 0)\n  let v = data.view()\n  discard take data\n  discard v.length()",
        Code::BORROW,
    );
    rejected(
        "fn main()\n  let data = Buffer[Byte](4, 0)\n  let kept = take data\n  discard data.length()",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  mut data = Buffer[Byte](4, 0)\n  let other = data",
        Code::TAKE,
    );
    rejected(
        "fn main()\n  mut s = \"abc\"\n  let bytes = s.bytes()\n  s = \"xyz\"\n  discard bytes.length()",
        Code::BORROW,
    );
    rejected(
        "fn f(mut _ data: Buffer[Byte])\n  fails Bounds\n  try data.set!(0, 3)\n  fail Bounds",
        Code::ATOMICITY,
    );
    rejected("fn main()\n  let b = Buffer[Byte](3, 256)", Code::TYPE);
}

#[test]
fn typed_views_and_buffers_obey_the_same_loan_and_transfer_rules() {
    for constructor in ["Buffer(2, [1])", "Array(2, [1])"] {
        for change in ["a.fill!([2])", "let next = take a", "try a.set!(0, [2])"] {
            let code = format!(
                "fn main()\n  fails Bounds\n\n  mut a = {constructor}\n  let outer = a.view()\n  let inner = try outer.view(0..1)\n  {change}\n  discard inner.length()"
            );
            rejected(&code, Code::BORROW);
        }
    }
    for source in [
        "type Row\n  words: View[String]",
        "type Row\n  words: Buffer[String]",
        "fn local(_ data: Array[String]) -> View[String]\n  data.view()",
        "fn saved[T](_ v: View[T]) -> Result[View[T], Bounds]\n  v.view(0..1)",
        "fn main()\n  let v = Buffer(2, true).view()",
        "fn main()\n  let v = [true].view()",
        "fn main()\n  let v = Buffer(2, true)\n  let f = fn() => v.length()",
    ] {
        rejected(source, Code::ESCAPE);
    }
    rejected(
        "fn main()\n  let b = Buffer(2, true)\n  let other = b",
        Code::TAKE,
    );
    rejected(
        "fn main()\n  let b = Buffer(2, true)\n  discard Array(b)",
        Code::TAKE,
    );
    rejected(
        "fn main()\n  let b = Buffer(2, true)\n  let frozen = Array(take b)\n  discard b.length()",
        Code::MOVE,
    );
    rejected(
        "fn main()\n  let b = Buffer(2, true)\n  discard Array[Int](take b)",
        Code::TYPE,
    );
    rejected(
        "fn main()\n  let b = Buffer[Byte](2, 1)\n  discard Array(take b)",
        Code::TYPE,
    );
    rejected("fn main()\n  let b = Buffer[String](1, 5)", Code::TYPE);
    rejected("fn main()\n  let b = Buffer[Bool]([1])", Code::TYPE);
    rejected(
        "fn main()\n  let b = Buffer(2, true)\n  discard b.view(0, 1)",
        Code::ARITY,
    );
}

#[test]
fn consuming_arguments_take_owned_temporaries_with_context() {
    let source = r#"fn finish[T](take _ data: Buffer[T]) -> Array[T]
  Array(take data)

fn supply() -> Buffer[Int]
  uses Console

  do print("once")
  Buffer(3, 12)

fn pass[T](take _ input: T) -> T
  take input

fn main()
  uses Console

  let a = finish(take do supply())
  let b = Array(take Buffer(10, true))
  let c = pass(take [1, 2])
  let d = pass[Option[Int]](take None)
  do print(a.length())
  do print(b.length())
  do print(c.length())
  do print(d.none?())
  do print(pass(take 5))"#;
    assert_eq!(output(source), "once\n3\n10\n2\ntrue\n5\n");
    rejected(
        &source.replace("take do supply()", "do supply()"),
        Code::TAKE,
    );
    rejected(&source.replace("take Buffer(", "Buffer("), Code::TAKE);
}

#[test]
fn consuming_temporaries_do_not_permit_partial_moves_or_view_transfers() {
    let prefix = "type Row\n  n: Int\nfn consume[T](take _ x: T) => ()\nfn main()\n  let a = Buffer(2, 1)\n  let row = Row(n: 2)\n  ";
    for (line, expected) in [
        ("consume(take row.n)", Code::TAKE),
        ("consume(take take row)", Code::TAKE),
        ("consume(take a.view())", Code::BORROW),
        ("consume(take a.view(0..1))", Code::BORROW),
        ("let b = take Buffer(1, 1)", Code::TAKE),
        (
            "let v = a.view()\n  consume(take a)\n  discard v.length()",
            Code::BORROW,
        ),
    ] {
        rejected(&format!("{prefix}{line}"), expected);
    }
}

#[test]
fn array_insertion_contracts_never_depend_on_the_argument_expression() {
    for call in [
        "items.append!(take item)",
        "items.append!(take 1)",
        "items.push!(1)",
        "items.push!(item)",
        "items.push!(take take item)",
    ] {
        rejected(
            &format!("fn main()\n  mut items = [1]\n  let item = 2\n  {call}"),
            Code::TAKE,
        );
    }
    rejected(
        "fn main()\n  mut items = [1]\n  let item = 2\n  items.push!(take item)\n  discard item",
        Code::MOVE,
    );
    rejected(
        "fn add[T](mut _ items: Array[T], _ value: T)\n  items.append!(value)\nfn main()\n  mut items: Array[Buffer[Int]] = []\n  let row = Buffer(4, 0)\n  add(mut items, row)",
        Code::TAKE,
    );
}

#[test]
fn exclusive_rows_cannot_be_duplicated_or_escape_through_composition() {
    let prefix = "fn main()\n  mut items: Array[Buffer[Int]] = []\n  let b = Buffer(4, 1)\n  ";
    for operation in [
        "items.append!(b)",
        "items.append!(take b)",
        "items.push!(b)",
        "items.fill!(b)",
        "discard items.get(0)",
        "discard items.last()",
        "discard items.view()",
        "let other = items",
        "let other = [b]",
        "discard items.pop!().value_or(b)",
        "let saved = items.pop!()\n  discard saved.some?()",
        "let other = Array(2, Buffer(1, 0))",
        "let saved = items.pop!()\n  let copy = saved",
        "for value in items\n    discard value.length()",
    ] {
        rejected(&format!("{prefix}{operation}"), Code::TAKE);
    }
    for operation in [
        "let nested = [take items]",
        "let nested = Array[Option[Buffer[Int]]]()",
        "let nested = Map[Int, Option[Buffer[Int]]]()",
        "let saved = items.pop!()\n  let f = fn() => saved.none?()",
    ] {
        rejected(&format!("{prefix}{operation}"), Code::ESCAPE);
    }
    rejected(
        &format!("{prefix}items.push!(take b)\n  discard b.length()"),
        Code::MOVE,
    );
    rejected(
        &format!("{prefix}let view = b.view()\n  items.push!(take b)\n  discard view.length()"),
        Code::BORROW,
    );
    rejected(
        "fn cancel(mut _ items: Array[Buffer[Int]])\n  fails Bounds\n\n  items.push!(take Buffer(1, 0))\n  fail Bounds",
        Code::ATOMICITY,
    );
}
