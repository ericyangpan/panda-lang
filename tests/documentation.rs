//! Keep runnable documentation and the machine-readable example in sync.
use panda_lang::{check, compile, execute};

fn snippets<'a>(doc: &'a str, language: &'a str) -> impl Iterator<Item = &'a str> {
    doc.split("```")
        .skip(1)
        .step_by(2)
        .filter_map(move |block| {
            let (tag, body) = block.split_once('\n')?;
            (tag == language).then_some(body)
        })
}

#[test]
fn readme_lists_the_six_language_principles_in_design_order() {
    let design = include_str!("../docs/language/core-scope.md")
        .split_once("| Core principle | Design test |")
        .unwrap()
        .1
        .lines()
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .map(|row| row.split('|').nth(1).unwrap().trim())
        .collect::<Vec<_>>();
    let summary = include_str!("../README.md")
        .split_once("## Design principles")
        .unwrap()
        .1
        .split_once("## ")
        .unwrap()
        .0
        .lines()
        .filter_map(|line| line.split_once(". **")?.1.strip_suffix("**"))
        .collect::<Vec<_>>();
    assert_eq!(design.len(), 6);
    assert_eq!(summary, design);
}

#[test]
fn guide_examples_match_their_programs() {
    let guide = include_str!("../docs/compiler/first-programs.md");
    let mut programs = snippets(guide, "panda");
    assert_eq!(
        programs.next().unwrap(),
        include_str!("../examples/0.5/log_check/src/main.panda")
    );
    let echo = compile(programs.next().unwrap()).unwrap();
    let mut line = Vec::new();
    panda_lang::execute_with_input(&echo, "🐼".as_bytes(), &mut line).unwrap();
    assert_eq!(line, "🐼\n".as_bytes());
    let failure = panda_lang::execute_with_input(&echo, &[0xff][..], &mut line).unwrap_err();
    assert_eq!(
        failure
            .downcast_ref::<panda_lang::EntryFailure>()
            .unwrap()
            .0,
        "InputError"
    );
    assert_eq!(line, "🐼\n".as_bytes());

    let readme = include_str!("../README.md");
    assert!(readme.contains(concat!("**Panda ", env!("CARGO_PKG_VERSION"), "**")));
    let intro = snippets(readme, "panda").next().unwrap();
    assert_eq!(intro, include_str!("../examples/0.1/square.panda"));
    let style = include_str!("../docs/language/style.md");
    let countdown = snippets(style, "panda").next().unwrap();
    assert_eq!(countdown, include_str!("../examples/0.1/countdown.panda"));
    let contracts = include_str!("../docs/compiler/contracts.md");
    let mut examples = snippets(contracts, "panda");
    let transfer = examples.next().unwrap();
    assert!(include_str!("../examples/design/transfer.panda").contains(transfer));
    let mut output = Vec::new();
    execute(&compile(examples.next().unwrap()).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"-1\n");
}

#[test]
fn diagnostic_example_agrees_with_the_checker() {
    let guide = include_str!("../docs/tooling/agent-interface.md");
    let expected: serde_json::Value =
        serde_json::from_str(snippets(guide, "json").next().unwrap()).unwrap();
    let issue = check("fn main()\n  uses Console\n\n  print(7)")
        .unwrap_err()
        .json("sample.panda");
    assert_eq!(
        expected,
        serde_json::json!({"version":1, "ok":false, "diagnostics":[issue]})
    );
}

#[test]
fn ownership_examples_enforce_the_described_commit_boundary() {
    let guide = include_str!("../docs/compiler/ownership.md");
    let mut examples = snippets(guide, "panda");
    let mut out = vec![];
    execute(&compile(examples.next().unwrap()).unwrap(), &mut out).unwrap();
    assert_eq!(out, b"7\n7\n7\n");
    let valid = examples.next().unwrap();
    check(valid).unwrap();
    let invalid = valid
        .replace("  right.fill!(first)\n", "")
        .replace("  let next =", "  right.fill!(first)\n  let next =");
    assert_eq!(
        check(&invalid).unwrap_err().code,
        panda_lang::Code::ATOMICITY
    );
}

#[test]
fn json_literal_guides_match_the_output_of_their_examples() {
    for guide in [
        include_str!("../docs/language/json-literals.md"),
        include_str!("../docs/language/json-literals.zh-Hans.md"),
    ] {
        let source = snippets(guide, "panda").next().unwrap();
        let expected = snippets(guide, "text").next().unwrap();
        let mut output = Vec::new();
        execute(&compile(source).unwrap(), &mut output).unwrap();
        assert_eq!(output, expected.as_bytes());
    }
}

#[test]
fn program_and_import_examples_use_the_documented_standard_library() {
    let guide = include_str!("../docs/language/programs.md");
    let mut programs = snippets(guide, "panda");
    let mut output = vec![];
    execute(&compile(programs.next().unwrap()).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"Hello, Panda!\n");
    output.clear();
    execute(&compile(programs.next().unwrap()).unwrap(), &mut output).unwrap();
    assert_eq!(
        output,
        concat!(
            "{\"scheme\":\"https\",\"host\":\"chat.example.org\",\"port\":443}\n",
            "[true,null,{\"name\":\"熊猫\"}]\n"
        )
        .as_bytes()
    );
    let forward = compile(programs.next().unwrap()).unwrap();
    output.clear();
    let text = r#" { "amount": 1.230E+400, "label": "\u0078" } "#;
    panda_lang::execute_with_input(&forward, text.as_bytes(), &mut output).unwrap();
    assert_eq!(output, format!("{text}\n").as_bytes());
    output.clear();
    let bad = br#"{"orders":[null,{"amount":1e+}]}"#;
    let failure =
        panda_lang::execute_with_input(&forward, bad.as_slice(), &mut output).unwrap_err();
    assert_eq!(
        failure
            .downcast_ref::<panda_lang::EntryFailure>()
            .unwrap()
            .0,
        "std.json.DecodeError at $.orders[1].amount"
    );
    assert!(output.is_empty());
    let codec = compile(programs.next().unwrap()).unwrap();
    output.clear();
    panda_lang::execute_with_input(&codec, br#"{"host":"local"}"#.as_slice(), &mut output).unwrap();
    assert_eq!(output, b"{\"host\":\"local\",\"port\":8080}\n");
    assert!(programs.next().is_none());
    let grouped = snippets(include_str!("../docs/language/namespaces.md"), "panda")
        .next()
        .unwrap();
    check(grouped).unwrap();
    for module in [
        "std.ffi",
        "std.process",
        "std.time.sleep",
        "std.fs.remove",
        "std.json.parse",
    ] {
        let invalid = format!("use {module}\nfn main() => ()");
        assert_eq!(check(&invalid).unwrap_err().code, panda_lang::Code::IMPORT);
    }
}

#[test]
fn language_examples_execute_capture_pipelines_failures_and_interface_views() {
    for (guide, expected) in [
        (
            include_str!("../docs/language/core.md"),
            &["30\n60\n", "5\n", "3\n"][..],
        ),
        (
            include_str!("../docs/language/errors.md"),
            &["🐼\n", "Unavailable\nOverflow\n42\n"][..],
        ),
        (
            include_str!("../docs/language/interfaces.md"),
            &["Ada\n"][..],
        ),
    ] {
        let programs = snippets(guide, "panda")
            .filter(|source| source.lines().any(|line| line == "fn main()"))
            .collect::<Vec<_>>();
        assert_eq!(programs.len(), expected.len());
        for (source, output) in programs.into_iter().zip(expected) {
            let mut actual = vec![];
            panda_lang::execute_with_input(&compile(source).unwrap(), "🐼".as_bytes(), &mut actual)
                .unwrap();
            assert_eq!(actual, output.as_bytes(), "{source}");
        }
    }
}

#[test]
fn supported_contracts_link_to_real_test_filters() {
    use std::{collections::HashMap, fs, path::Path};

    let guide = include_str!("../docs/release-1.0.md");
    let index = guide
        .split_once("## Conformance index\n")
        .unwrap()
        .1
        .split_once("\n## Compatibility\n")
        .unwrap()
        .0;
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let mut sources = HashMap::new();
    let mut covered = 0;
    for row in index.lines().filter(|line| {
        line.starts_with("| ") && !line.starts_with("| Area ") && !line.starts_with("| ---")
    }) {
        // Each contract's last column contains source links whose labels
        // can be pasted into cargo test as filters.
        let links = row
            .strip_suffix(" |")
            .unwrap()
            .rsplit_once(" | ")
            .unwrap()
            .1;
        for link in links.split(", ") {
            let (filter, file) = link
                .strip_prefix("[`")
                .unwrap_or_else(|| panic!("no test for {row}"))
                .strip_suffix(')')
                .unwrap()
                .split_once("`](")
                .unwrap();
            assert!(!filter.is_empty() && file.ends_with(".rs"));
            let text = sources
                .entry(file)
                .or_insert_with(|| fs::read_to_string(docs.join(file)).unwrap());
            assert!(
                text.split("#[test]").skip(1).any(|item| {
                    item.lines()
                        .find_map(|line| line.trim_start().strip_prefix("fn "))
                        .and_then(|s| s.split_once('('))
                        .is_some_and(|(name, _)| name.contains(filter))
                }),
                "{file} has no test matching {filter}"
            );
        }
        covered += 1;
    }
    assert!(covered > 0);
}

#[test]
fn failure_examples_preserve_each_layer_and_handle_input_locally() {
    let mut programs = snippets(include_str!("../docs/language/errors.md"), "panda");
    let age = programs.next().unwrap();
    check(age).unwrap();
    let unsupported = age
        .replace("  BelowMinimum", "  BelowMinimum(n: Int)")
        .replace("fail BelowMinimum", "fail BelowMinimum(age)");
    let issue = check(&unsupported).unwrap_err();
    assert!(issue.message.contains("error enum"), "{issue:?}");
    let local = compile(programs.next().unwrap()).unwrap();
    let mut bytes = Vec::new();
    panda_lang::execute_with_input(&local, &[0xff][..], &mut bytes).unwrap();
    assert_eq!(bytes, b"Invalid input\n");
    bytes.clear();
    execute(&compile(programs.next().unwrap()).unwrap(), &mut bytes).unwrap();
    assert_eq!(bytes, b"Unavailable\nOverflow\n42\n");
    assert!(programs.next().is_none());
}

#[test]
fn binary_file_example_preserves_every_byte() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("fs.read_bytes("))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let bytes = [0xff, 0, 0x80, 10];
    std::fs::write(path.join("input.bin"), bytes).unwrap();
    std::fs::write(path.join("copy.panda"), source).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_panda"))
        .current_dir(path)
        .args([
            "run",
            "copy.panda",
            "--allow-read",
            "input.bin",
            "--allow-create",
            "copy.bin",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(std::fs::read(path.join("copy.bin")).unwrap(), bytes);
}

#[test]
fn utc_calendar_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("time.from_date("))
        .unwrap();
    let mut output = Vec::new();
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"2000-02-29T12:00:00.000Z\n1\n");
}

#[test]
fn utc_day_arithmetic_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("time.from_unix_days("))
        .unwrap();
    let mut output = Vec::new();
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"86399999\n-1\n86399999\n");
}

#[test]
fn lexical_path_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("path.normalize("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"logs/today.txt\nfalse\n");
}

#[test]
fn ordered_indices_and_stable_merge_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("collections.merge_sorted("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"1\n0\n[1,2,3,3,3,4]\n");
}

#[test]
fn integer_midpoints_and_bounds_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("math.midpoint("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"-2\n10\n");
}

#[test]
fn integer_sign_parity_and_factors_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("math.gcd("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"-1\ntrue\ntrue\n2\n24\n");
}

#[test]
fn rounded_integer_quotients_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("math.ceil_div("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"5\n2\n-4\n");
}

#[test]
fn integer_powers_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("math.pow("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"1\n-9223372036854775808\n1\n");
}

#[test]
fn integer_array_reductions_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("math.sum("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"6\n-30\n-2\n");
}

#[test]
fn decimal_and_float_parsing_example() {
    let guide = include_str!("../docs/language/standard-library.md");
    let source = snippets(guide, "panda")
        .find(|s| s.contains("text.parse_decimal("))
        .unwrap();
    let mut output = vec![];
    execute(&compile(source).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"19.95\n0.015\n");
}
