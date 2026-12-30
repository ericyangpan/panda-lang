//! Check the Panda front end against the seed, including Unicode data.
use super::{Kind, lex};
use crate::{
    EntryFailure, Span, execute_with_input,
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
         # Each range begins at entry // 8. See identifier.pnd for its low bits.\n\
         fn identifier_ranges() -> Array[Int]\n",
    );
    writeln!(
        code,
        "  mut ranges = Array[Int](capacity: {})",
        entries.len()
    )
    .unwrap();
    for chunk in entries.chunks(10) {
        writeln!(code, "  ranges.append_all!({chunk:?})").unwrap();
    }
    code.push_str("  take ranges\n");
    let path = frontend().join("src/ranges.pnd");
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
    corpus.push_str(include_str!("../../sdk/std/collections.pnd"));
    corpus.push_str(include_str!("../../examples/0.12/orders/src/main.pnd"));
    // Compare every source file in the bootstrap package, including Unicode data.
    let mut paths = fs::read_dir(frontend().join("src"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    for path in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|ext| ext == "pnd"))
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
    for (text, prefix, code) in [
        ("a\n   b\n c", "indentation does not", "bad_indent"),
        (&deep, "block nesting", "too_deep"),
        (&long, "line exceeds", "too_many_tokens"),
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
