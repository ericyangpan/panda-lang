use panda_lang::{
    ast::{Kind, Op, Type},
    parse,
};

#[test]
fn subscripts_explain_collection_access_without_masking_generic_calls() {
    for expr in [
        "items[0]",
        "items[i]",
        "data.items[i + 1]",
        "rows()[i]",
        "[1, 2][0]",
        "table[\"key\"]",
        "items[keys[0]]",
    ] {
        let source = format!("fn main()\n  discard {expr}\n");
        let issue = parse(&source).unwrap_err();
        assert_eq!(issue.code, panda_lang::Code::SYNTAX, "{expr}");
        assert!(
            issue.message.contains("subscript")
                && issue.message.contains("get(")
                && issue.message.contains("Option"),
            "{expr}: {issue:?}"
        );
        assert_eq!(&source[issue.span.start..issue.span.start + 1], "[");
    }
    let issue = parse("fn main()\n  items[i] = 1\n").unwrap_err();
    assert!(issue.message.contains("set!("));
    let issue = parse("fn main()\n  discard identity[Int]\n").unwrap_err();
    assert!(issue.message.contains("type arguments"), "{issue:?}");
    let issue = parse("fn main()\n  discard identity[0](1)\n").unwrap_err();
    assert!(issue.message.contains("expected a type"), "{issue:?}");
    parse("fn main()\n  discard identity[Array[Option[Int]]]([Some(1)])\n").unwrap();
    parse("fn main()\n  discard f[Int[0..=10]](1)\n").unwrap();
}

#[test]
fn functions_contracts_and_entry_are_distinct() {
    let source = "fn offset(_ n: Int, _ ready: Bool) -> Int
  fails Overflow
  uses Console

  do print(n)
  if ready
    try (n + 1)
  else
    n

fn main()
  uses Console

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
    assert!(matches!(
        module.functions[module.entry.unwrap()].body[0].kind,
        Kind::Switch { ref arms, .. } if arms[0].0.name.text=="Ok" && arms[1].0.name.text=="Err"
    ));
}

#[test]
fn unsupported_operators_show_valid_boolean_forms_at_the_whole_token() {
    for (expr, operator, form) in [
        ("parts.length() != 3", "!=", "(a == b) == false"),
        ("数量!=3", "!=", "(a == b) == false"),
        ("row.数量!=3", "!=", "(a == b) == false"),
        ("true&&false", "&&", "and"),
        ("true || false", "||", "or"),
    ] {
        let source = format!("fn main()\n  discard {expr}\n");
        let issue = parse(&source).unwrap_err();
        assert_eq!(issue.code, panda_lang::Code::SYNTAX);
        assert_eq!(&source[issue.span.start..issue.span.end], operator);
        assert!(issue.message.contains(form), "{issue:?}");
        let report = issue.json("main.panda");
        assert_eq!(report["actual"], operator);
        if operator != "!=" {
            assert_eq!(report["expected"], form);
        }
        assert!(report.get("suggestions").is_none());
    }

    // The declaration still tokenizes as a suffixed name and an equals sign.
    panda_lang::check(
        r#"effects Output!=Console
fn main()
  mut parts = [1, 2]
  parts.append!(3)
  discard (parts.length() == 3) == false
  discard true and false or true
  discard "!= && ||"  # != && ||
"#,
    )
    .unwrap();
}

#[test]
fn operators_and_grouping() {
    let module = parse("fn main()\n  1 - 2 - 3 * (4 + 5)").unwrap();
    let Kind::Binary {
        op: Op::Sub,
        left,
        right,
    } = &module.functions[module.entry.unwrap()].body[0].kind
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
        let module = parse(&format!("fn main()\n  {value}")).unwrap();
        assert!(
            matches!(module.functions[module.entry.unwrap()].body[0].kind, Kind::Int(v) if v == value)
        );
    }
    for value in ["9223372036854775808", "-9223372036854775809"] {
        let input = format!("fn main()\n  {value}");
        let err = parse(&input).unwrap_err();
        assert_eq!(&input[err.span.start..err.span.end], value);
        assert!(err.message.contains("literal"));
    }
}

#[test]
fn invalid_programs_have_positions_and_a_reason() {
    for (source, message) in [
        ("fn f(x)\n  x", "expected ':'"),
        (
            "fn f()\n  uses Console\n  fails Overflow\n  1",
            "'fails' must precede 'uses'",
        ),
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
        let input = if source.starts_with("fn ") {
            source.to_owned()
        } else {
            format!("fn main()\n  {}", source.replace('\n', "\n  "))
        };
        let source = input.as_str();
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
        parse(&format!("fn main()\n  {}", "(".repeat(80)))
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
