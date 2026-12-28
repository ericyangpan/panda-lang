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
fn guide_examples_match_their_programs() {
    let readme = include_str!("../README.md");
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
    let issue = check("print(7)").unwrap_err().json("sample.panda");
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
        .replace("  next =", "  right.fill!(first)\n  next =");
    assert_eq!(
        check(&invalid).unwrap_err().code,
        panda_lang::Code::ATOMICITY
    );
}
