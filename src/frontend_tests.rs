//! Check the Panda front end against the seed, including Unicode data.
use crate::{
    EntryFailure, Grants, Span, execute_with_grants, execute_with_input,
    lexer::{Kind, lex},
    project::{Lock, Project},
};
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

fn frontend() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/0.18/frontend")
}

#[test]
fn panda_frontend_unicode_ranges_match_the_locked_properties() {
    use icu_properties::{CodePointSetData, props::DefaultIgnorableCodePoint};
    let ignored = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let mut entries = vec![];
    let mut previous = None;
    for c in '\u{80}'..=char::MAX {
        let start = unicode_ident::is_xid_start(c);
        let more = unicode_ident::is_xid_continue(c);
        assert!(!start || more);
        let flags = u32::from(start) + u32::from(more) + 4 * u32::from(ignored.contains(c));
        if Some(flags) != previous {
            entries.push(u32::from(c) * 8 + flags);
            previous = Some(flags);
        }
    }

    let mut code = String::from(
        "# Generated from the locked Unicode properties by the seed comparison test.\n\
         # Each range begins at entry // 8. See identifier.panda for its low bits.\n\
         fn identifier_ranges() -> Array[Int]\n",
    );
    writeln!(
        code,
        "  mut ranges = Array[Int](capacity: {})",
        entries.len()
    )
    .unwrap();
    for chunk in entries.chunks(8) {
        writeln!(code, "  ranges.append_all!({chunk:?})").unwrap();
    }
    code.push_str("  take ranges\n");
    let path = frontend().join("src/ranges.panda");
    if std::env::var("PANDA_UPDATE_UNICODE").as_deref() == Ok("1") {
        fs::write(&path, &code).unwrap();
    }
    let checked_in = fs::read_to_string(path).unwrap();
    assert!(
        checked_in == code,
        "regenerate with PANDA_UPDATE_UNICODE=1 cargo test --locked --lib panda_frontend_unicode_ranges"
    );
}

fn event(out: &mut String, kind: &str, span: Span) {
    writeln!(
        out,
        r#"{{"kind":"{kind}","start":{},"end":{}}}"#,
        span.start, span.end
    )
    .unwrap();
}

fn expected_tokens(source: &str) -> String {
    let mut out = String::new();
    for token in lex(source).unwrap() {
        let name = match token.kind {
            Kind::Word(_) => "word",
            Kind::Number(_) => "number",
            Kind::Quoted(_) => "quoted",
            Kind::Json(_) => "json",
            Kind::Symbol(_) => "symbol",
            Kind::Indent => "indent",
            Kind::Dedent => "dedent",
            Kind::Newline => "newline",
            Kind::Eof => "eof",
        };
        event(&mut out, name, token.span);
    }
    out
}

fn compare(output: Vec<u8>, expected: &str) {
    let actual = String::from_utf8(output).unwrap();
    for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "record {i}");
    }
    assert_eq!(actual.len(), expected.len());
}

#[test]
fn panda_frontend_lexes_its_own_source_and_matches_seed_spans() {
    let project = Project::open(&frontend(), Lock::Locked).unwrap();
    let wasm = project.compile(false, true).unwrap();
    let deep = (1..=65)
        .map(|n| format!("{}x\n", " ".repeat(n)))
        .collect::<String>();
    let mut corpus = String::from(
        "  # a comment\r\n\n\
         a! b? _ _1 $ @ | |> [ ] ( ) , : + - * / % < > = .\n\
         .. // -> => -= += *= == <= >= ..= ... ...= /= || 12d.method?\n\
         12 0.5 1e3d 0..1 1.method() 1.0E-9 2.5e+6d 2d4\n\
         café cafe\u{301} 熊猫 ಅಂಕ 𐐀_1? _９ 日本語 变量! \"🐼#\" \r\n\
         \"\\\"\\\\\\n\\t\\r\\0\"# trailing comment\n",
    );
    corpus.push_str(&deep);
    corpus.push_str(&format!("{}  # 256 tokens\n", "+ ".repeat(256)));
    corpus.push_str(&format!("let values = [\n{}]\n", "  1,\n".repeat(126)));
    corpus.push_str(include_str!("../sdk/std/collections.panda"));
    corpus.push_str(include_str!("../examples/0.12/orders/src/main.panda"));
    // Compare every source file in the bootstrap package, including Unicode data.
    let mut paths = fs::read_dir(frontend().join("src"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    for path in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|ext| ext == "panda"))
    {
        corpus.push('\n');
        corpus.push_str(&fs::read_to_string(path).unwrap());
    }
    for source in [
        "",
        " # 🐼\r\n    \n",
        "a\r\n  name# x\r\n    \"#\"   ",
        &corpus,
    ] {
        let mut out = vec![];
        execute_with_input(&wasm, source.as_bytes(), &mut out).unwrap();
        compare(out, &expected_tokens(source));
    }
    let source = "a\n".repeat(4096);
    let mut out = vec![];
    let report = project
        .trace(true)
        .unwrap()
        .execute_with_input(source.as_bytes(), &mut out)
        .unwrap();
    compare(out, &expected_tokens(&source));
    let mem = &report["memory"];
    assert_eq!(mem["liveBlocks"], 0);
    // A rollback snapshot per line makes this quadratic.
    assert!(mem["copiedBytes"].as_u64().unwrap() < 2 << 20, "{mem}");
}

#[test]
fn panda_frontend_rejects_the_same_first_invalid_source_range() {
    let wasm = Project::open(&frontend(), Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let deep = (1..=66)
        .map(|n| format!("{}x\n", " ".repeat(n)))
        .collect::<String>();
    let long = format!("{}  𐐀", "+".repeat(256));
    let continued = format!("let values = [\n{}]\n", "  1,\n".repeat(127));
    for (text, prefix, code) in [
        ("a\n   b\n c", "indentation does not", "bad_indent"),
        (&deep, "block nesting", "too_deep"),
        (&long, "line exceeds", "too_many_tokens"),
        (&continued, "line exceeds", "too_many_tokens"),
        ("\"a\\   \r\n", "incomplete string", "incomplete_escape"),
        ("\"a\\🐼\"", "unknown string", "unknown_escape"),
        ("a\n\"b\0\"", "escape control", "control_character"),
        ("\"\u{7f}\"", "escape control", "control_character"),
        ("  \"#🐼   \n", "unterminated", "unterminated_string"),
        ("   \tx", "use spaces", "tab"),
        ("a\n  1.2E+猫", "expected exponent", "missing_exponent"),
        ("0ed", "expected exponent", "missing_exponent"),
        ("x\u{200c}y", "default-ignorable", "invisible"),
        ("\u{ad}", "default-ignorable", "invisible"),
        ("a\u{e0100}", "default-ignorable", "invisible"),
        ("福 🐼", "unexpected", "unexpected"),
        ("z\r", "unexpected", "unexpected"),
        ("\u{301}x", "unexpected", "unexpected"),
        ("ok??", "unexpected", "unexpected"),
        ("n != 1", "unexpected", "unexpected"),
        ("on && off", "unexpected", "unexpected"),
    ] {
        let error = lex(text).unwrap_err();
        assert!(error.message.starts_with(prefix), "{error:?}");
        let mut expected = String::new();
        event(&mut expected, code, error.span);
        let mut out = vec![];
        let err = execute_with_input(&wasm, text.as_bytes(), &mut out).unwrap_err();
        assert_eq!(
            err.downcast_ref::<EntryFailure>().unwrap().0,
            "frontend.SourceError.InvalidSource"
        );
        compare(out, &expected);
    }
    let mut out = vec![];
    let err = execute_with_input(&wasm, &[0xff][..], &mut out).unwrap_err();
    assert_eq!(err.downcast_ref::<EntryFailure>().unwrap().0, "InputError");
    assert!(out.is_empty());
}

fn seed_constants(source: &str) -> Result<String, crate::Diagnostic> {
    let module = crate::parser::parse_at(source, 0, false)?.module;
    let values = crate::constant::collect(&module)?;
    let mut output = String::new();
    for (name, _) in module.constants {
        let (span, crate::constant::Constant::Int(n)) = &values[&name.text] else {
            panic!("expected an integer")
        };
        writeln!(
            output,
            r#"{{"name":"{}","value":{n},"start":{},"end":{}}}"#,
            name.text, span.start, span.end
        )
        .unwrap();
    }
    Ok(output)
}

fn compare_constants(wasm: &[u8], source: &str, expected: &str, ok: bool) {
    let mut out = vec![];
    let run = execute_with_grants(
        wasm,
        source.as_bytes(),
        &mut out,
        Grants {
            arguments: vec!["constants".into()],
            ..Grants::default()
        },
    );
    if ok {
        run.unwrap();
    } else {
        assert_eq!(
            run.unwrap_err().downcast_ref::<EntryFailure>().unwrap().0,
            "frontend.SourceError.InvalidSource"
        );
    }
    compare(out, expected);
}

#[test]
fn panda_frontend_matches_seed_constant_expressions_and_dependencies() {
    let wasm = Project::open(&frontend(), Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let mut source = String::from(
        "# 🐼\r\nconst twice = price + price\r\n\
         const price = 10 + ( - 4 * -3 ) // 2 - -5\n\
         const least = -9223372036854775808\n\
         const largest = 9223372036854775807\n\
         const neg = -(price + -2) * 3\n\
         const previous = 100 - 50 - 25 - 12\n\
         const exact = -120 / 5 / 8\n\
         const remainder = least % -1\n\
         const repeated = twice + price + twice\n",
    );
    writeln!(
        source,
        "const nested = {}42{}",
        "(".repeat(63),
        ")".repeat(63)
    )
    .unwrap();
    for (i, first) in ["+", "-", "*", "//", "%"].iter().enumerate() {
        for (j, second) in ["+", "-", "*", "//", "%"].iter().enumerate() {
            writeln!(source, "const term{i}_{j} = -97 {first} 13 {second} -3").unwrap();
        }
    }
    for i in 0..512 {
        writeln!(source, "const item{i} = item{} + twice - price", i + 1).unwrap();
    }
    source.push_str("const item512 = -5");
    for s in ["", &source] {
        compare_constants(&wasm, s, &seed_constants(s).unwrap(), true);
    }
}

#[test]
fn panda_frontend_reports_the_seed_failure_span_without_partial_output() {
    let wasm = Project::open(&frontend(), Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let nested = format!("const x = {}1{}", "(".repeat(64), ")".repeat(64));
    for (statement, message, code) in [
        ("const if = 1", "reserved", "expected_name"),
        ("const x = (1 + 2", "expected ')'", "expected_close"),
        (
            "const x = 1 + * 2",
            "expected an expression",
            "expected_operand",
        ),
        (&nested, "expression nesting", "expression_too_deep"),
        (
            "const x = 9223372036854775808",
            "signed 64-bit",
            "literal_range",
        ),
        (
            "const x = - 9223372036854775809",
            "signed 64-bit",
            "literal_range",
        ),
        (
            "const x = unseen + 1",
            "not a compile-time constant",
            "unknown_constant",
        ),
        ("const x = y\nconst y = x", "cyclic", "cyclic_constant"),
        (
            "const x = 1\nconst x = 2",
            "duplicate",
            "duplicate_constant",
        ),
        ("const x = 10 / 3", "inexact division", "inexact_division"),
        ("const x = 1 // 0", "division by zero", "division_by_zero"),
        ("const x = 1 % 0", "division by zero", "division_by_zero"),
        (
            "const x = 9223372036854775807 + 1",
            "integer overflow",
            "overflow",
        ),
        (
            "const x = -9223372036854775808 // -1",
            "integer overflow",
            "overflow",
        ),
        (
            "const x = -(-9223372036854775808)",
            "integer overflow",
            "overflow",
        ),
    ] {
        let source = format!("const ok = 1 # 🐼\r\n{statement}");
        let error = seed_constants(&source).unwrap_err();
        assert!(error.message.contains(message), "{error:?}");
        let mut expected = String::new();
        event(&mut expected, code, error.span);
        compare_constants(&wasm, &source, &expected, false);
    }
}

#[test]
fn panda_frontend_keeps_file_boundaries_and_reports_local_offsets() {
    let wasm = Project::open(&frontend(), Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let first = path("first.panda");
    let second = path("来源 B.panda");
    let output = path("result.wasm");
    // There is no newline between these two files. Each gets its own EOF.
    fs::write(&first, "const a = b + 1").unwrap();
    for (source, file, kind, start, end) in [
        ("1E+x", &second, "missing_exponent", 0, 3),
        ("# 🐼\r\nbad", &second, "expected_const", 8, 11),
        ("const a = 1", &second, "duplicate_constant", 6, 7),
        ("const b = a", &first, "cyclic_constant", 6, 7),
        ("const b = 1 / 3", &second, "inexact_division", 12, 13),
        ("const b = missing", &second, "unknown_constant", 10, 17),
    ] {
        fs::write(&second, source).unwrap();
        let mut reply = Vec::new();
        let failure = execute_with_grants(
            &wasm,
            b"ignored".as_slice(),
            &mut reply,
            Grants {
                arguments: vec!["wasm".into(), output.clone(), first.clone(), second.clone()],
                allow_read: [second.clone(), first.clone()].into(),
                allow_create: Some(output.clone()),
                ..Grants::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            failure.downcast_ref::<EntryFailure>().unwrap().0,
            "frontend.SourceError.InvalidSource"
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&reply).unwrap(),
            serde_json::json!({"file":file, "diagnostic":{"kind":kind, "start":start, "end":end}}),
            "{source}"
        );
        assert!(!Path::new(&output).exists());
    }
}

#[test]
fn panda_frontend_writes_the_same_wasm_as_the_reference_encoder() {
    use wasm_encoder::{
        ConstExpr, ExportKind, ExportSection, GlobalSection, GlobalType, Module, ValType,
    };
    let wasm = Project::open(&frontend(), Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let mut source = String::new();
    let mut globals = GlobalSection::new();
    let mut exports = ExportSection::new();
    let ty = GlobalType {
        val_type: ValType::I64,
        mutable: false,
        shared: false,
    };
    let edges = [
        i64::MIN,
        i64::MAX,
        -8193,
        -8192,
        -65,
        -64,
        -1,
        0,
        1,
        63,
        64,
        127,
        128,
        8191,
        8192,
    ];
    for i in 0..260 {
        let name = if i == 127 {
            "long".repeat(40)
        } else {
            format!("constant{i}")
        };
        let n = edges[i % edges.len()];
        writeln!(source, "const {name} = {n}").unwrap();
        exports.export(&name, ExportKind::Global, globals.len());
        globals.global(ty, &ConstExpr::i64_const(n));
    }
    let mut module = Module::new();
    module.section(&globals).section(&exports);
    let expected = module.finish();
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("values.wasm");
    let path = output.to_str().unwrap();
    let run = |text: &str, allow: bool| {
        let mut out = vec![];
        let result = execute_with_grants(
            &wasm,
            text.as_bytes(),
            &mut out,
            Grants {
                arguments: vec!["wasm".into(), path.into()],
                allow_create: allow.then(|| path.into()),
                ..Grants::default()
            },
        );
        if result.is_ok() {
            assert!(out.is_empty());
        }
        result.map_err(|err| err.downcast_ref::<EntryFailure>().unwrap().0.clone())
    };
    assert_eq!(run(&source, false).unwrap_err(), "std.fs.FileError");
    assert_eq!(
        run("const x = 1 / 3", true).unwrap_err(),
        "frontend.SourceError.InvalidSource"
    );
    assert!(!output.exists());
    run(&source, true).unwrap();
    assert_eq!(fs::read(&output).unwrap(), expected);
    assert_eq!(run("const x = 10", true).unwrap_err(), "std.fs.FileError");
    assert_eq!(fs::read(&output).unwrap(), expected);
}
