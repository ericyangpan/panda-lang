//! Seeded edits of realistic compiler inputs. Never instantiate a mutated program.
use super::*;
use panda_lang::{
    Code, compile, compile_configured, native,
    project::{self, EditMode},
};

const PROGRAMS: &[&str] = &[
    include_str!("../../examples/0.1/countdown.panda"),
    include_str!("../../examples/0.3/views.panda"),
    include_str!("../../examples/design/transfer.panda"),
    include_str!("../../examples/0.11/exchange.panda"),
    include_str!("../../examples/0.11/orders.panda"),
    include_str!("../../examples/0.11/order_index.panda"),
    include_str!("../../examples/0.12/orders/src/main.panda"),
    include_str!("../../examples/0.15/word_service/src/main.panda"),
    include_str!("../../benchmarks/agent/reference/transaction.panda"),
    include_str!("../../benchmarks/agent/reference/ranks.panda"),
    include_str!("../../benchmarks/agent/reference/unique_lines.panda"),
    include_str!("../../benchmarks/runtime/workload.panda"),
    include_str!("../../benchmarks/fuzz/ordering.panda"),
    include_str!("../../benchmarks/fuzz/ledger.panda"),
    include_str!("../../benchmarks/fuzz/transfer.panda"),
    include_str!("../fixtures/owned_array.panda"),
    include_str!("../fixtures/literal_search.panda"),
    include_str!("../fixtures/word_cursor.panda"),
    include_str!("../fixtures/typed_storage.panda"),
    include_str!("../fixtures/typed_bounds.panda"),
    include_str!("../fixtures/transfer_on_success.panda"),
    include_str!("../fixtures/generic_records.panda"),
    include_str!("../fixtures/generic_methods.panda"),
    "type Log\n  One(_ value: Int)\n  Two(_ text: String)\n\nfn main()\n  uses Console\n\n  let entries: Array[Log] = [One(1), Two(\"二\")]\n  for entry in entries\n    match entry\n      One(n) -> do print(n)\n      Two(s) -> do print(s)\n",
    "fn main()\n  uses Console\n\n  let a = 1\n  let b = 2\n  do print(a)\n  do print(b)\n",
];

const TOKENS: &[&str] = &[
    "type",
    "end",
    "let",
    "mut ",
    "pub ",
    "move",
    "try ",
    "fails ",
    "do ",
    "take ",
    "discard ",
    "Array",
    "Buffer",
    "View",
    "Map",
    "String",
    "Int",
    "Bool",
    "Option",
    "Result",
    "?",
    "!",
    "@",
    "$",
    "#",
    "##",
    "[",
    "]",
    "(",
    ")",
    ",",
    ":",
    "->",
    "=>",
    "|>",
    " // ",
    "0",
    "-1",
    "1e-99999",
    "9223372036854775808",
    "\u{301}",
    "\u{202e}",
    "🍵",
    "é",
    "温度",
    "\u{feff}",
    "\0",
    "\r",
    "\r\n",
    "\n",
    "\n  ",
    "\t",
    " ",
    "  ",
    "\"",
    "\"\\uD800\"",
    "\"🐼\"",
    "",
];

struct Random(u64);

impl Random {
    fn next(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((n ^ (n >> 31)) % count as u64) as usize
    }

    fn choose<'a>(&mut self, options: &'a [&str]) -> &'a str {
        options[self.next(options.len())]
    }

    // Keep enough syntax intact to reach the type, effect and ownership passes.
    fn semantic_edit(&mut self, source: &mut String) {
        let words: Vec<_> = source
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|s| !s.is_empty())
            .collect();
        let token = self.choose(&words);
        let replacement = match token {
            "let" => "mut",
            "mut" => "let",
            "Int" => self.choose(&["Float", "String", "Decimal", "Bool"]),
            "String" => "Int",
            "Some" => "None",
            "None" => "Some",
            "try" | "do" | "take" => "",
            t if t.bytes().all(|c| c.is_ascii_digit()) => {
                self.choose(&["0", "1", "9223372036854775807", "0.25d"])
            }
            _ => self.choose(&words),
        };
        *source = source.replacen(token, replacement, 1);
    }

    fn mutate(&mut self, source: &mut String) {
        let mut indices: Vec<_> = source.char_indices().map(|(pos, _)| pos).collect();
        indices.push(source.len());
        let slot = self.next(indices.len());
        let start = indices[slot];
        let after = indices[(slot + 1).min(indices.len() - 1)];
        let end = indices[(slot + 1 + self.next(16)).min(indices.len() - 1)];
        let line = source[..start].rfind('\n').map_or(0, |pos| pos + 1);
        let finish = source[start..]
            .find('\n')
            .map_or(source.len(), |pos| start + pos + 1);
        match self.next(10) {
            0 => source.replace_range(start..after, ""),
            1 => source.insert_str(start, self.choose(TOKENS)),
            2 => source.replace_range(start..end, self.choose(TOKENS)),
            3 => source.replace_range(line..finish, ""),
            4 => source.insert_str(line, self.choose(&[" ", "    ", "\n", "\t", "#", "## "])),
            5 => {
                let duplicate = source[line..finish].to_owned();
                source.insert_str(finish, &duplicate);
            }
            6 => {
                let duplicate = source[start..end].to_owned();
                source.insert_str(start, &duplicate);
            }
            7 => source.truncate(start),
            _ => {
                let same = |c: char| c.is_alphanumeric() || c == '_';
                let left = source[..start].trim_end_matches(same).len();
                let right = source.len() - source[start..].trim_start_matches(same).len();
                source.replace_range(left..right, self.choose(TOKENS));
            }
        }
    }
}

fn valid_spans(source: &str, value: &Value) {
    if let Some(object) = value.as_object() {
        if let Some(start) = object.get("startByte") {
            let lo = start.as_u64().unwrap() as usize;
            let hi = object["endByte"].as_u64().unwrap() as usize;
            assert!(
                source.get(lo..hi).is_some(),
                "{lo}..{hi} in {} UTF-8 bytes",
                source.len()
            );
        }
        for item in object.values() {
            valid_spans(source, item);
        }
    } else if let Some(items) = value.as_array() {
        for item in items {
            valid_spans(source, item);
        }
    }
}

fn check_translation(path: &Path, unit: &str) {
    // Validate the actual native compilation path as well as the independent
    // Rust reference translation. Never run a mutated application.
    panda(
        path.parent().unwrap(),
        &[
            "build",
            path.file_name().unwrap().to_str().unwrap(),
            "--target",
            "native",
            "-o",
            "checked-program",
        ],
        0,
    );
    let input = path.with_extension("rs");
    fs::write(&input, unit).unwrap();
    let output = std::process::Command::new("rustc")
        .args([
            "--edition=2021",
            "--crate-name=panda_program",
            "--emit=metadata",
            "-Cpanic=abort",
            "-o",
        ])
        .arg(path.with_extension("rmeta"))
        .arg(input)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn inspect(path: &Path, source: &str) -> bool {
    fs::write(path, source).unwrap();
    let diagnostics = project::diagnostics(path, Lock::Read).unwrap();
    let items: Vec<_> = diagnostics.iter().map(|p| &p.diagnostic).collect();
    let report = json!({"version":1, "ok":items.is_empty(), "diagnostics":items});
    schemas::validate("check", &report);
    valid_spans(source, &report);
    for item in &items {
        assert!(
            !matches!(item["code"].as_str(), Some("E0701" | "E0703")),
            "{item}"
        );
    }
    match compile(source) {
        Err(error) => {
            assert!(
                !matches!(error.code, Code::BACKEND | Code::PIL),
                "{error:?}"
            );
            valid_spans(source, &error.json("input.panda"));
            error.render("input.panda", source);
            false
        }
        Ok(wasm) => {
            assert!(items.is_empty(), "{report}");
            let module = panda_lang::check(source).unwrap();
            check_translation(path, &native::emit(&module).unwrap());
            compile_configured(source, true, false).unwrap();
            project::edit(path, EditMode::Format, false).unwrap();
            let formatted = fs::read_to_string(path).unwrap();
            assert!(
                project::edit(path, EditMode::Format, true)
                    .unwrap()
                    .is_empty()
            );
            let after = compile(&formatted).unwrap();
            assert!(wasm == after, "formatting changed the Wasm\n{formatted}");
            true
        }
    }
}

fn setting(name: &str, fallback: u64) -> u64 {
    std::env::var(name)
        .map(|s| s.parse().unwrap())
        .unwrap_or(fallback)
}

#[test]
fn seeded_source_edits_have_valid_diagnostics_or_stable_backends() {
    let seed = setting("PANDA_FUZZ_SEED", 1729);
    let start = setting("PANDA_FUZZ_START", 0);
    let count = setting("PANDA_FUZZ_CASES", 192);
    assert!(count > 0);
    let dir = Temp::new();
    let path = dir.0.join("input.panda");
    for source in PROGRAMS {
        assert!(inspect(&path, source), "unusable source seed: {source}");
    }
    let mut accepted = 0;
    for offset in 0..count {
        let index = start.checked_add(offset).unwrap();
        let mut rng = Random(seed ^ index.wrapping_mul(0xd1342543de82ef95));
        let mut text = rng.choose(PROGRAMS).to_owned();
        let edits = 1 + rng.next(5);
        if index % 5 == 0 {
            rng.semantic_edit(&mut text);
        } else {
            for _ in 0..edits {
                rng.mutate(&mut text);
            }
        }
        let result = std::panic::catch_unwind(|| inspect(&path, &text));
        match result {
            Ok(true) => accepted += 1,
            Ok(false) => (),
            Err(panic) => {
                eprintln!(
                    "PANDA_FUZZ_SEED={seed} PANDA_FUZZ_START={index} PANDA_FUZZ_CASES=1\n{text:?}"
                );
                std::panic::resume_unwind(panic);
            }
        }
    }
    eprintln!(
        "source mutations: seed={seed} start={start} cases={count} accepted={accepted} diagnosed={}",
        count - accepted
    );
}
