use super::{Code, Program, check, trace};

#[test]
fn result_queries_handle_error_sets_and_leave_values_available_for_match() {
    let source = r#"type Input
  Empty
  Malformed

errors Problem = Input, Bounds

fn read?[T](_ item: Result[T, Problem])
  forbids HeapAlloc

  item.ok?()

fn main()
  uses Console

  let good: Result[Option[Int], Problem] = Ok(None)
  let missing: Result[Option[Int], Problem] = Err(Empty)
  let invalid: Result[Int, Problem] = Err(Malformed)
  let bounds: Result[Int, Problem] = Err(Bounds)
  do print(good.ok?())
  do print(good.err?())
  do print(missing.ok?())
  do print(missing.err?())
  do print(read?(good))
  do print(read?(invalid))
  do print(read?(bounds))
  match good
    Ok(value) -> do print(value.none?())
    Err(_) -> do print("unexpected")
  match missing
    Ok(_) -> do print("unexpected")
    Err(error) ->
      match error
        Empty -> do print("empty")
        Malformed -> do print("invalid")
        Bounds -> do print("bounds")
"#;
    Program::new(source).verify(
        b"",
        "true\nfalse\nfalse\ntrue\ntrue\nfalse\nfalse\ntrue\nempty\n",
        None,
    );
}

#[test]
fn result_queries_evaluate_the_receiver_once_and_preserve_failure_atomicity() {
    let source = r#"fn write(mut _ n: Int, _ reject: Bool)
  fails Bounds, Overflow

  n = try (n + 1)
  if reject
    fail Bounds

fn stored(mut _ n: Int) -> Result[Int, Bounds]
  n = 7
  Err(Bounds)

fn outer() -> Result[Int, Overflow]
  fails Bounds

  Int.max + 1

fn main()
  fails Bounds
  uses Console

  mut n = 0
  do print(write(mut n, false).ok?())
  do print(n)
  do print(write(mut n, true).err?())
  do print(n)
  do print(stored(mut n).err?())
  do print(n)
  do print((try outer()).err?())
  do print((do read_stdin()).ok?())
"#;
    let program = Program::new(source);
    for (input, status) in [(b"hello".as_slice(), "true"), (b"\xff".as_slice(), "false")] {
        program.verify(
            input,
            &format!("true\n1\ntrue\n1\ntrue\n7\ntrue\n{status}\n"),
            None,
        );
    }
}

#[test]
fn result_queries_do_not_allocate_copy_or_leak_managed_payloads() {
    let source = r#"fn inspect?(_ item: Result[Array[String], Bounds])
  forbids HeapAlloc

  item.err?() or item.ok?()

fn main()
  uses Console

  let data: Result[Array[String], Bounds] = Ok(Array(128, "saved"))
  do print(inspect?(data))
  do print(data.ok?())
  do print(data.err?())
  match data
    Ok(items) -> do print(items.length())
    Err(_) -> do print("failed")
"#;
    let expected = "true\ntrue\nfalse\n128\n";
    Program::new(source).verify(b"", expected, None);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "result.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        let memory = &report["memory"];
        assert_eq!(memory["allocations"], 1, "{memory}");
        for metric in ["poolHits", "copiedBytes", "liveBlocks", "liveBytes"] {
            assert_eq!(memory[metric], 0, "{memory}");
        }
    }
}

#[test]
fn result_queries_observe_slice_bounds_and_exclusive_ownership() {
    let source = r#"fn main()
  uses Console

  let items = [3, 5]
  do print(items.view(0..1).ok?())
  do print(items.view(0..3).err?())
  let buffer = Buffer(items.length(), "owned")
  do print((take buffer).ok?())
"#;
    Program::new(source).verify(b"", "true\ntrue\ntrue\n", None);
    let copy = source.replace("(take buffer)", "buffer");
    assert_eq!(check(&copy).unwrap_err().code, Code::TAKE);
}

#[test]
fn result_queries_leave_user_defined_predicates_and_receiver_effects_intact() {
    let source = r#"type Reply
  n: Int

extend Reply
  fn ok?(_ n: Int) => @n == n
  fn err?() => @n == 0

fn main()
  uses Console

  let reply = Reply(n: 5)
  do print(reply.ok?(5))
  do print(reply.err?())
  do print((reply.n + 1).ok?())
"#;
    Program::new(source).verify(b"", "true\nfalse\ntrue\n", None);
    let missing_do = "fn f?()\n  uses Console\n\n  read_stdin().ok?()";
    assert_eq!(check(missing_do).unwrap_err().code, Code::MARKER);
    let missing_effect = "fn f?() => (do read_stdin()).err?()";
    assert_eq!(check(missing_effect).unwrap_err().code, Code::EFFECT);
}

#[test]
fn result_queries_enforce_call_contracts_and_handling_on_every_path() {
    for (expr, reason) in [
        ("item.ok?(1)", "expects 0 argument"),
        ("item.err?(bad: true)", "expects 0 argument"),
        ("item.ok?[Int]()", "no type arguments"),
        ("do item.ok?()", "pure call"),
        ("try item.err?()", "requires a fallible expression"),
        ("Some(1).ok?()", "unknown method"),
        ("[1].err?()", "unknown method"),
        ("item.some?()", "unhandled"),
        ("item.unknown()", "unhandled"),
        ("item.clear!()", "unhandled"),
        ("item.require(Bounds)", "unhandled"),
        ("item", "unhandled"),
        ("false and item.ok?()", "path"),
        ("true or item.err?()", "path"),
    ] {
        let source = format!("fn main()\n  let item = 1 + 2\n  discard {expr}\n");
        let issue = check(&source).unwrap_err();
        assert!(issue.message.contains(reason), "{expr}: {issue:?}");
    }
    for name in ["ok?", "err?"] {
        let nested = format!(
            "fn read() -> Result[Int, Overflow]\n  fails Bounds\n\n  1 + 2\n\nfn main()\n  discard read().{name}()"
        );
        let issue = check(&nested).unwrap_err();
        assert_eq!(issue.code, Code::UNHANDLED, "{issue:?}");
        assert!(issue.message.contains("nested Result"), "{issue:?}");
    }
    let bad = "fn f?(_ n: Int)\n  forbids HeapAlloc\n\n  Array(n, 0).ok?()";
    let issue = check(bad).unwrap_err();
    assert_eq!(issue.code, Code::ALLOCATION, "{issue:?}");
    assert_eq!(&bad[issue.span.start..issue.span.end], "Array");
}
