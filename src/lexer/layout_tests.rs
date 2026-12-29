//! Run the Panda layout scanner against the Rust lexer's byte spans.
use super::{Kind, lex};
use crate::project::{Lock, Project};
use crate::{EntryFailure, Grants, execute_with_grants};
use std::{fs, io};

const SCANNER: &str = include_str!("../../examples/1.0/layout_scan/src/layout/scan.pnd");
const LINES: &str = include_str!("../../examples/1.0/layout_scan/src/layout/line.pnd");
const ENTRY: &str = include_str!("../../examples/1.0/layout_scan/src/main.pnd");

fn expected(source: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for token in lex(source).unwrap() {
        let tag = match token.kind {
            Kind::Eof => 0,
            Kind::Indent => 1,
            Kind::Dedent => 2,
            Kind::Newline => 3,
            _ => continue,
        };
        out.push(tag);
        for offset in [token.span.start, token.span.end] {
            out.extend_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        }
    }
    out
}

#[test]
fn panda_layout_scanner_matches_seed_tokens_spans_and_rejections() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let input = root.join("input.pnd");
    let output = root.join("layout.bin");
    fs::create_dir_all(root.join("src/layout")).unwrap();
    fs::write(
        root.join("Panda.toml"),
        include_str!("../../examples/1.0/layout_scan/Panda.toml"),
    )
    .unwrap();
    fs::write(
        root.join("Panda.lock"),
        include_str!("../../examples/1.0/layout_scan/Panda.lock"),
    )
    .unwrap();
    // Give each test its own absolute grants. Never change the runner's cwd.
    let entry = ENTRY
        .replace("\"input.pnd\"", &format!("{input:?}"))
        .replace("\"layout.bin\"", &format!("{output:?}"));
    fs::write(root.join("src/main.pnd"), entry).unwrap();
    fs::write(root.join("src/layout/scan.pnd"), SCANNER).unwrap();
    fs::write(root.join("src/layout/line.pnd"), LINES).unwrap();
    let bytes = Project::open(root, Lock::Locked)
        .unwrap()
        .compile(false, true)
        .unwrap();
    let run = |source: &[u8]| {
        fs::write(&input, source).unwrap();
        execute_with_grants(
            &bytes,
            io::empty(),
            io::sink(),
            Grants {
                allow_read: Some(input.to_str().unwrap().to_owned()),
                allow_create: Some(output.to_str().unwrap().to_owned()),
                ..Grants::default()
            },
        )
    };

    let deep = (1..=65)
        .map(|n| format!("{}a\n", " ".repeat(n)))
        .collect::<String>();
    let limit = "a\n".repeat(4095);
    for text in [
        "",
        "    # empty\r\n \n",
        "a\n   b\n     c\n      d\ne\n",
        "a\r\n  b   \r\n  # ignored\n  c # 🐼\r\n   d",
        "café\n  cafe\u{301}\n    熊猫\n  café",
        "  \"a\\\"#b\"  # c\n    \"\\\\\" # d\n",
        include_str!("../../examples/1.0/layout_scan/input.pnd"),
        include_str!("../../examples/0.7/calculator/src/main.pnd"),
        SCANNER,
        LINES,
        ENTRY,
        &deep,
        &limit,
    ] {
        run(text.as_bytes()).unwrap();
        let actual = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        let reference = expected(text);
        assert_eq!(actual.len(), reference.len());
        for (i, (a, b)) in actual
            .as_chunks::<9>()
            .0
            .iter()
            .zip(reference.as_chunks::<9>().0)
            .enumerate()
        {
            assert_eq!(a, b, "token {i} of {text:?}");
        }
    }
    let too_deep = format!("{deep}{}b", " ".repeat(66));
    for (text, reason, failure) in [
        ("a\n    b\n  c", "indentation does not match", "BadIndent"),
        (
            "a\n  b\n    c\n      d\n e",
            "indentation does not match",
            "BadIndent",
        ),
        (&too_deep, "block nesting limit", "TooDeep"),
    ] {
        assert!(lex(text).unwrap_err().message.starts_with(reason));
        let err = run(text.as_bytes()).unwrap_err();
        let actual = &err.downcast_ref::<EntryFailure>().unwrap().0;
        assert_eq!(actual, &format!("layout_scan.layout.LayoutError.{failure}"));
        assert!(!output.exists());
    }
    for (data, failure) in [
        ([0xff].as_slice(), "std.fs.FileError"),
        ("a\n".repeat(4096).as_bytes(), "Bounds"),
    ] {
        let err = run(data).unwrap_err();
        assert_eq!(err.downcast_ref::<EntryFailure>().unwrap().0, failure);
        assert!(!output.exists());
    }
}
