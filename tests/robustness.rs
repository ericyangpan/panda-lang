//! Mutation tests exercise recovery boundaries without ever running the
//! mutated programs. A compiler rejection must remain a source diagnostic.
use panda_lang::{Code, compile};

const PROGRAMS: &[&str] = &[
    include_str!("../examples/0.1/square.panda"),
    include_str!("../examples/0.1/fibonacci.panda"),
    include_str!("../examples/0.1/countdown.panda"),
    include_str!("../examples/0.2/readings.panda"),
    include_str!("../examples/0.3/exclusive.panda"),
    include_str!("../examples/0.3/views.panda"),
    include_str!("../examples/design/first_positive.panda"),
    include_str!("../examples/design/rectangle.panda"),
    include_str!("../examples/design/transfer.panda"),
    include_str!("fixtures/json_alias.panda"),
];

fn compile_or_diagnose(source: &str) {
    if let Err(error) = compile(source) {
        assert_ne!(error.code, Code::BACKEND, "{source}\n{error:?}");
        assert_ne!(error.code, Code::PIL, "{source}\n{error:?}");
        let rendered = error.render("mutated.panda", source);
        assert!(rendered.contains("mutated.panda:"), "{rendered}");
        let span = error.span;
        assert!(source.get(span.start..span.end).is_some(), "{span:?}");
        if let Some((other, _)) = error.related {
            assert!(source.get(other.start..other.end).is_some(), "{other:?}");
        }
    } else {
        let checked = panda_lang::check(source).unwrap();
        let native = panda_lang::llvm::emit(&checked).unwrap();
        assert!(native.contains("define i32 @main()"));
        let reference = panda_lang::native::emit(&checked).unwrap();
        assert!(reference.contains("fn main()"));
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
    for header in [
        "if true",
        "while true",
        "x = if true",
        "let x = if true",
        "match 1 + 2",
    ] {
        let prefix = (0..64)
            .map(|i| {
                let lead = if header.starts_with("match") && i > 0 {
                    "Ok(_) -> "
                } else {
                    ""
                };
                format!("{}{lead}{header}\n", " ".repeat(i + 1))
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
                "fn id(_ x: Int) -> Int\n  x\nfn main()\n{prefix}{}{lead}{tail}",
                " ".repeat(65)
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
                let result = compile(&format!("{}fn main()\n  ()", group.concat()));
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

fn wide_record(width: usize) -> String {
    let fields = (0..width)
        .map(|i| format!("  a{i}: Int\n"))
        .collect::<String>();
    format!("type Wide\n{fields}")
}

#[test]
fn large_signatures_reach_the_same_limit_in_check_and_build() {
    let params = (0..8)
        .map(|i| format!("mut p{i}: Wide"))
        .collect::<Vec<_>>()
        .join(", ");
    for (width, suffix, expected) in [
        (125, "\n  ()", None),
        (126, "\n  ()", Some("scalar parameters")),
        (125, "\n  fails Overflow\n  ()", Some("scalar results")),
        (125, " -> Int\n  42", Some("scalar results")),
    ] {
        let source = format!(
            "{}fn large({params}){suffix}\nfn main()\n  ()",
            wide_record(width)
        );
        if let Some(message) = expected {
            let err = panda_lang::check(&source).unwrap_err();
            assert_eq!(err.code, Code::LIMIT);
            assert_eq!(&source[err.span.start..err.span.end], "large");
            assert!(err.message.contains(message));
            assert_eq!(compile(&source).unwrap_err().code, err.code);
        } else {
            let wasm = compile(&source).unwrap();
            panda_lang::execute(&wasm, std::io::sink()).unwrap();
        }
    }
}

#[test]
fn oversized_function_has_a_source_location_before_wasm_validation() {
    let mut source = format!("{}fn large(_ p: Wide)\n", wide_record(128));
    for i in 1..=255 {
        source.push_str(&format!("  let x{i} = p\n"));
    }
    let issue = panda_lang::check(&source).unwrap_err();
    assert_eq!(issue.code, Code::LIMIT);
    assert_eq!(&source[issue.span.start..issue.span.end], "x255");
}

#[test]
fn deeply_nested_valid_branches_compile_on_both_backends() {
    let mut program =
        String::from("fn id(_ n: Int) -> Int\n  n\nfn main()\n uses Console\n match 1 + 1\n");
    for i in 1..64 {
        program.push_str(&format!("{}Ok(_) -> match 1 + 1\n", " ".repeat(i + 1)));
    }
    program.push_str(&format!(
        "{}Ok(_) -> do print({}42{})\n",
        " ".repeat(65),
        "id(".repeat(60),
        ")".repeat(60)
    ));
    for i in (1..=64).rev() {
        program.push_str(&format!("{}Err(_) -> ()\n", " ".repeat(i + 1)));
    }
    let ir = panda_lang::check(&program).unwrap();
    let wasm = compile(&program).unwrap();
    let mut bytes = vec![];
    panda_lang::execute(&wasm, &mut bytes).unwrap();
    assert_eq!(bytes, b"42\n");
    assert!(panda_lang::native::emit(&ir).unwrap().contains("fn main()"));
    assert!(
        panda_lang::llvm::emit(&ir)
            .unwrap()
            .contains("define i32 @main()")
    );
}

#[test]
fn a_long_pipeline_uses_a_flat_sequence_of_evaluations() {
    let source = format!(
        "fn id(_ n: Int) -> Int => n\nfn main()\n  uses Console\n  17\n{}    |> do print($)\n",
        "    |> id($)\n".repeat(1024)
    );
    let checked = panda_lang::check(&source).unwrap();
    let panda_lang::ir::Kind::Sequence(steps) = &checked.functions[1].body[0].kind else {
        panic!("expected a flat pipeline");
    };
    assert_eq!(steps.len(), 1026);
    let bytes = compile(&source).unwrap();
    let mut out = Vec::new();
    panda_lang::execute(&bytes, &mut out).unwrap();
    assert_eq!(out, b"17\n");
}

#[test]
fn deep_checking_is_independent_of_the_callers_stack() {
    let source = format!(
        "fn id(_ n: Int) -> Int => n\nfn main()\n{}{}discard {}1{}\n",
        (1..=64)
            .map(|i| format!("{}while false\n", " ".repeat(i)))
            .collect::<String>(),
        " ".repeat(65),
        "id(".repeat(63),
        ")".repeat(63)
    );
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            let checked = panda_lang::check(&source).unwrap();
            assert_eq!(checked.functions.len(), 2);
            let bytes = compile(&source).unwrap();
            panda_lang::execute(&bytes, std::io::sink()).unwrap();
            panda_lang::native::emit(&checked).unwrap();
            panda_lang::llvm::emit(&checked).unwrap();
            let trace = panda_lang::trace(&source, "deep.panda", true).unwrap();
            trace.execute(std::io::sink()).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}
