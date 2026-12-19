//! Mutation tests exercise recovery boundaries without ever running the
//! mutated programs. A compiler rejection must remain a source diagnostic.
use panda_lang::{Code, compile};

const PROGRAMS: &[&str] = &[
    include_str!("../examples/0.1/square.panda"),
    include_str!("../examples/0.1/fibonacci.panda"),
    include_str!("../examples/0.1/countdown.panda"),
    include_str!("../examples/design/first-positive.panda"),
    include_str!("../examples/design/rectangle.panda"),
    include_str!("../examples/design/transfer.panda"),
];

fn compile_or_diagnose(source: &str) {
    if let Err(error) = compile(source) {
        assert_ne!(error.code, Code::BACKEND, "{source}\n{error:?}");
        let rendered = error.render("mutated.panda", source);
        assert!(rendered.contains("mutated.panda:"), "{rendered}");
        let span = error.span;
        assert!(source.get(span.start..span.end).is_some(), "{span:?}");
        if let Some((other, _)) = error.related {
            assert!(source.get(other.start..other.end).is_some(), "{other:?}");
        }
    }
}

#[test]
fn single_edits_of_all_examples_never_panic_or_emit_invalid_wasm() {
    for source in PROGRAMS {
        for (offset, c) in source.char_indices() {
            for edit in ["", "\n", "标识符"] {
                let mut mutated = source.to_string();
                mutated.replace_range(offset..offset + c.len_utf8(), edit);
                compile_or_diagnose(&mutated);
            }
        }
    }
}

#[test]
fn nested_layout_and_operands_stay_within_the_compiler_stack() {
    for header in ["if true", "while true", "x = if true", "match 1 + 2"] {
        let prefix = (0..64)
            .map(|i| {
                let lead = if header.starts_with("match") && i > 0 {
                    "Ok(_) -> "
                } else {
                    ""
                };
                format!("{}{lead}{header}\n", " ".repeat(i))
            })
            .collect::<String>();
        for tail in [
            "()".to_owned(),
            ["1"; 128].join("+"),
            format!("{}1{}", "(".repeat(63), ")".repeat(63)),
            format!("{}1{}", "id(".repeat(63), ")".repeat(63)),
            format!("1{}", ".f()".repeat(63)),
        ] {
            let lead = if header.starts_with("match") {
                "Ok(_) -> "
            } else {
                ""
            };
            let source = format!(
                "fn id(x: Int) -> Int\n  x\n{prefix}{}{lead}{tail}",
                " ".repeat(64)
            );
            compile_or_diagnose(&source);
        }
    }
}

#[test]
fn cached_layouts_and_effects_obey_the_same_depth_limit_in_both_orders() {
    let mut records = vec!["type R0\n  n: Int\n".to_string()];
    let mut aliases = vec!["effects A0 = Console\n".to_string()];
    for i in 1..=64 {
        records.push(format!("type R{i}\n  value: R{}\n", i - 1));
        aliases.push(format!("effects A{i} = A{}\n", i - 1));
    }
    for declarations in [records, aliases] {
        for size in [64, 65] {
            let mut group = declarations[..size].to_vec();
            for _ in 0..2 {
                let result = compile(&group.concat());
                if size == 64 {
                    result.unwrap();
                } else {
                    assert!(result.unwrap_err().message.contains("nesting limit"));
                }
                group.reverse();
            }
        }
    }
}
