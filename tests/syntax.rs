use panda_lang::{
    ast::{Kind, Op, Type},
    parse,
};

#[test]
fn functions_contracts_and_script_are_distinct() {
    let source = "fn offset(n: Int, ready: Bool) -> Int
  fails Overflow
  uses Console

  do print(n)
  if ready
    try (n + 1)
  else
    n

match do offset(5, true)
  Ok(v) -> do print(v)
  Err(_) ->
    do print(-1)";
    let module = parse(source).unwrap();
    let f = &module.functions[0];
    assert_eq!(f.params[1].ty, Type::Bool);
    assert_eq!(f.result, Type::Int);
    assert_eq!(f.effects[0].text, "Console");
    assert_eq!(f.fails[0].text, "Overflow");
    assert!(matches!(f.body[1].kind, Kind::If { .. }));
    assert!(matches!(module.script[0].kind, Kind::Match { .. }));
}

#[test]
fn operators_and_grouping() {
    let module = parse("1 - 2 - 3 * (4 + 5)").unwrap();
    let Kind::Binary {
        op: Op::Sub,
        left,
        right,
    } = &module.script[0].kind
    else {
        panic!()
    };
    assert!(matches!(left.kind, Kind::Binary { op: Op::Sub, .. }));
    let Kind::Binary {
        op: Op::Mul, right, ..
    } = &right.kind
    else {
        panic!()
    };
    assert!(matches!(right.kind, Kind::Binary { op: Op::Add, .. }));
}

#[test]
fn signed_literal_limits() {
    for value in [i64::MIN, -1, 0, i64::MAX] {
        let module = parse(&value.to_string()).unwrap();
        assert!(matches!(module.script[0].kind, Kind::Int(v) if v == value));
    }
    for value in ["9223372036854775808", "-9223372036854775809"] {
        let err = parse(value).unwrap_err();
        assert_eq!(&value[err.span.start..err.span.end], value);
        assert!(err.message.contains("literal"));
    }
}

#[test]
fn invalid_programs_have_positions_and_a_reason() {
    for (source, message) in [
        ("fn f(x)\n  x", "expected ':'"),
        ("fn f()\n  uses Console\n  fails Overflow\n  1", "reserved"),
        ("fn f()\n  uses Console", "block body"),
        ("if true\n1", "indented block"),
        ("a = b = 1", "end of line"),
        ("match f()\n  Ok(n) -> n", "missing Err"),
        ("match f()\n  Err(_) -> 1\n  Err(_) -> 2", "duplicate"),
        ("do print(1", "expected ')'"),
        ("remaining -= 1", "try name"),
        ("x = 1\n  y = 2", "indented block"),
        ("a = (", "expression"),
        ("值 = 1\ndo print(值 💻)", "unexpected character"),
    ] {
        let err = parse(source).unwrap_err();
        assert!(err.message.contains(message), "{source:?}: {err:?}");
        assert!(err.render("bad.panda", source).contains("bad.panda:"));
    }
}

#[test]
fn nesting_limits_return_diagnostics() {
    let blocks = (0..70)
        .map(|i| format!("{}if true\n", " ".repeat(i)))
        .collect::<String>();
    assert!(parse(&blocks).unwrap_err().message.contains("nesting"));
    assert!(
        parse(&"(".repeat(80))
            .unwrap_err()
            .message
            .contains("nesting")
    );
    assert!(
        parse(&"1+".repeat(200))
            .unwrap_err()
            .message
            .contains("tokens")
    );
}
