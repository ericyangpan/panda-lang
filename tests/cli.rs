use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project(PathBuf);

impl Project {
    fn new(source: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "panda-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("program.panda"), source).unwrap();
        Project(dir)
    }

    fn panda(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_panda"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn success(&self, args: &[&str], stdout: &str) {
        let output = self.panda(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(output.stdout, stdout.as_bytes());
        assert!(output.stderr.is_empty(), "{output:?}");
    }

    fn reject(&self, args: &[&str], reason: &str) {
        let output = self.panda(args);
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
    }

    fn native(&self, path: &str, expected: &str) {
        let output = Command::new(self.0.join(path))
            .output()
            .expect("run native program");
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, expected.as_bytes());
        assert!(output.stderr.is_empty(), "{output:?}");
    }

    fn node(&self, file: &str, stdout: &str) {
        let result = Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
            .arg(self.0.join(file))
            .output()
            .expect("install Node.js to verify the independent Wasm host");
        assert!(result.status.success(), "{result:?}");
        assert_eq!(result.stdout, stdout.as_bytes());
        assert!(result.stderr.is_empty(), "{result:?}");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn check_and_build_never_execute_the_program() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(9007199254740993)");
    p.success(&["check", "program.panda"], "");
    assert!(!p.0.join("target/standalone/wasm/program.wasm").exists());
    p.success(&["build", "program.panda"], "");
    p.success(
        &[
            "build",
            "--target",
            "wasm",
            "-o",
            "other.wasm",
            "program.panda",
        ],
        "",
    );
    assert_eq!(
        fs::read(p.0.join("other.wasm")).unwrap(),
        fs::read(p.0.join("target/standalone/wasm/program.wasm")).unwrap()
    );
    p.success(&["run", "program.panda"], "9007199254740993\n");
    p.node("other.wasm", "9007199254740993\n");
}

#[test]
fn invalid_source_preserves_output_and_has_no_side_effects() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(42)\n  print(7)");
    let module = p.0.join("target/standalone/wasm/program.wasm");
    fs::create_dir_all(module.parent().unwrap()).unwrap();
    fs::write(&module, b"previous").unwrap();
    for cmd in ["check", "run", "build"] {
        p.reject(&[cmd, "program.panda"], "program.panda:5:3: error:");
    }
    assert_eq!(fs::read(module).unwrap(), b"previous");
    fs::write(p.0.join("program.panda"), [0xff, 0x80]).unwrap();
    p.reject(&["run", "program.panda"], "program.panda");
}

#[test]
fn command_line_errors_and_paths() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(7)");
    let help = p.panda(&["--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let invalid = p.panda(&["unknown"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert_eq!(
        invalid.stderr,
        [
            b"panda: unknown command 'unknown'\n\n".as_slice(),
            &help.stdout
        ]
        .concat()
    );
    p.success(
        &["--version"],
        concat!("panda ", env!("CARGO_PKG_VERSION"), "\n"),
    );
    p.reject(
        &["build", "program.panda", "-o", "./program.panda"],
        "distinct",
    );
    p.reject(&["run", "absent.panda"], "absent.panda");
    p.reject(&["run", "-o", "x", "program.panda"], "option");
    p.reject(&["check"], "missing source");
    p.reject(&["build", "program.panda", "-o"], "missing output");
    p.reject(&["build", "program.panda", "--target", "unknown"], "wasm");
    p.reject(&["run", "program.panda", "another.panda"], "one source");
    p.reject(&[], "missing command");
    fs::rename(p.0.join("program.panda"), p.0.join("-test file.panda")).unwrap();
    p.success(&["run", "--", "-test file.panda"], "7\n");
}

const SQUARE: &str = include_str!("../examples/0.1/square.panda");

#[test]
fn native_build_options_are_checked_before_writing() {
    let p = Project::new(SQUARE);
    let help = p.panda(&["help", "build"]);
    assert!(help.status.success());
    let usage = std::str::from_utf8(&help.stdout).unwrap();
    assert!(usage.contains("--optimize size|balanced|speed"));
    assert!(usage.contains("default to balanced"));
    assert!(usage.contains("--emit llvm-ir"));
    assert!(!usage.contains("--backend"));
    fs::write(p.0.join("old"), b"previous").unwrap();
    for (options, reason) in [
        ("--target native --optimize", "missing value for --optimize"),
        (
            "--target native --optimize quick",
            "size, balanced or speed",
        ),
        (
            "--target native --optimize speed --optimize size",
            "duplicate --optimize",
        ),
        ("--optimize size", "--optimize requires --target native"),
        (
            "--target wasm --optimize balanced",
            "--optimize requires --target native",
        ),
        (
            "--target native --backend llvm",
            "unknown option '--backend'",
        ),
        (
            "--target native --backend rust",
            "unknown option '--backend'",
        ),
        ("--emit llvm-ir", "--emit requires --target native"),
        ("--target native --emit object", "expected --emit llvm-ir"),
        (
            "--target native --emit llvm-ir --optimize speed",
            "cannot be used with --emit llvm-ir",
        ),
    ] {
        let mut args = vec!["build", "program.panda", "-o", "old"];
        args.extend(options.split_whitespace());
        let output = p.panda(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
        assert_eq!(fs::read(p.0.join("old")).unwrap(), b"previous");
    }
    p.reject(
        &[
            "build",
            "program.panda",
            "--target",
            "native",
            "--emit",
            "llvm-ir",
        ],
        "--emit llvm-ir requires -o",
    );
    p.reject(
        &["run", "program.panda", "--optimize", "speed"],
        "unknown option",
    );
    assert!(!p.0.join("target").exists());
}

#[test]
fn native_optimization_modes_preserve_program_output() {
    let p = Project::new(SQUARE);
    for mode in ["size", "balanced", "speed"] {
        let exe = format!("square-{mode}{}", std::env::consts::EXE_SUFFIX);
        p.success(
            &[
                "build",
                "program.panda",
                "--optimize",
                mode,
                "--target",
                "native",
                "-o",
                &exe,
            ],
            "",
        );
        p.native(&exe, "144\n");
    }
}

#[test]
fn verify_docs_runs_only_the_explicit_website_and_preserves_failures() {
    let p = Project::new("fn main() => ()");
    p.reject(&["verify-docs"], "panda-lang-website");
    p.reject(&["verify-docs", "--unknown"], "unknown option");
    let site = p.0.join("example site");
    fs::create_dir_all(site.join("scripts")).unwrap();
    fs::write(
        site.join("package.json"),
        r#"{"name":"panda-lang-website"}"#,
    )
    .unwrap();
    fs::write(
        site.join("scripts/verify-docs.js"),
        r#"
      const child = require('node:child_process')
      const version = child.execFileSync(process.env.PANDA, ['--version'])
      if (!version.toString().startsWith('panda ')) process.exit(2)
      console.log(process.argv[2] || 'checked')
    "#,
    )
    .unwrap();
    p.success(&["verify-docs", "example site"], "checked\n");
    p.success(&["verify-docs", "example site", "--sync"], "--sync\n");
    fs::write(site.join("scripts/verify-docs.js"), "process.exit(7)").unwrap();
    assert_eq!(
        p.panda(&["verify-docs", "example site"]).status.code(),
        Some(1)
    );
}
const FIBONACCI: &str = include_str!("../examples/0.1/fibonacci.panda");
const COUNTDOWN: &str = include_str!("../examples/0.1/countdown.panda");

fn all_targets(source: &str, expected: &str) {
    let p = Project::new(source);
    p.success(&["check", "program.panda"], "");
    p.success(&["run", "program.panda"], expected);
    p.success(&["build", "program.panda", "-o", "out.wasm"], "");
    p.node("out.wasm", expected);
    let binary = format!("compiled{}", std::env::consts::EXE_SUFFIX);
    p.success(
        &[
            "build",
            "program.panda",
            "--target",
            "native",
            "-o",
            &binary,
        ],
        "",
    );
    p.native(&binary, expected);
}

#[test]
fn only_propagating_calls_can_transfer_their_local_write_back() {
    all_targets(
        include_str!("fixtures/transfer_on_success.panda"),
        "7\n0\n1\n8\n7\n1\n8\n10\n11\n10\n12\n",
    );
}

#[test]
fn direct_mutation_across_disjoint_fields_preserves_all_failure_edges() {
    all_targets(
        include_str!("fixtures/direct_mutation.panda"),
        "1\n2\n7\n8\n2\n9\n",
    );
}

#[test]
fn an_earlier_failure_wins_even_on_a_rejecting_path() {
    all_targets(
        include_str!("fixtures/guarded_mutation.panda"),
        "ok\nbounds\nlimit\n7\nbounds\nok\n7\n10\n42\n",
    );
}

#[test]
fn rejecting_a_deferred_store_preserves_validation_order_and_state() {
    all_targets(
        include_str!("fixtures/deferred_store.panda"),
        "negative\n-2\nlimit\n0\nok\nlimit\n1\noverflow\n1\n1\n1\n",
    );
}

#[test]
fn string_literals_use_exact_utf8_on_all_hosts() {
    all_targets(
        r#"fn describe(_ text: String) -> String
  if text.contains?("🐼\0")
    text
  else
    "other"

fn main()
  uses Console

  do print(describe("熊猫🐼\0#t\"\\\r\n\t{not_code}"))
  if "é" == "é"
    do print(-1)
  do print("﻿👩‍💻")
  do print(describe("🐼"))
  do print("")"#,
        "熊猫🐼\0#t\"\\\r\n\t{not_code}\n\u{feff}👩‍💻\nother\n\n",
    );
}

#[test]
fn acceptance_01_examples_and_recompilation() {
    all_targets(SQUARE, "144\n");
    all_targets(FIBONACCI, "0\n1\n55\n");
    all_targets(COUNTDOWN, "3\n2\n1\n");
    all_targets(&SQUARE.replace("12", "7"), "49\n");
    all_targets(&SQUARE.replace("x * x", "x + x"), "24\n");
    all_targets(&SQUARE.replace("12", "50000"), "2500000000\n");
    all_targets(&SQUARE.replace("12", "3037000499"), "9223372030926249001\n");
    all_targets(&SQUARE.replace("12", "3037000500"), "-1\n");
}

#[test]
fn acceptance_01_invalid_sources_fail_before_execution() {
    for (source, reason) in [
        (
            SQUARE.replace("square(12)", "square()"),
            "expects 1 argument",
        ),
        (
            SQUARE.replace("square(12)", "square(1 < 2)"),
            "expected Int, found Bool",
        ),
        (
            SQUARE.replace("do print(value)", "print(value)"),
            "requires do",
        ),
        (
            SQUARE.replace("try (x * x)", "do print(x)\n  try (x * x)"),
            "uses Console",
        ),
        (
            SQUARE.replace("match square", "match do square"),
            "pure call",
        ),
        (
            COUNTDOWN.replace("mut remaining", "let remaining"),
            "immutable binding declared here",
        ),
        (
            FIBONACCI.replace("    n\n", "    n < 1\n"),
            "incompatible branch results",
        ),
        (SQUARE.replace("  fails Overflow\n", ""), "fails Overflow"),
        (SQUARE.replace("try (x * x)", "x * x"), "unhandled"),
        (
            SQUARE.replace("  Err(_) -> do print(-1)", ""),
            "missing Err",
        ),
    ] {
        let p = Project::new(&source.replace(
            "fn main()\n  uses Console\n",
            "fn main()\n  uses Console\n  do print(999)\n",
        ));
        for cmd in ["check", "build", "run"] {
            let result = p.panda(&[cmd, "program.panda"]);
            assert_eq!(result.status.code(), Some(1), "{source}: {result:?}");
            assert!(result.stdout.is_empty(), "{result:?}");
            let error = String::from_utf8(result.stderr).unwrap();
            assert!(
                error.starts_with("program.panda:") && error.contains(reason),
                "{error}"
            );
        }
        assert!(!p.0.join("target/standalone/wasm/program.wasm").exists());
    }
}

#[test]
fn json_reports_use_byte_offsets_codes_and_review_only_edits() {
    use serde_json::{Value, json};
    let source = "fn main()\n  uses Console\n\n  let 值 = 7\n  print(值)";
    let p = Project::new(source);
    let check = |success: bool| {
        let result = p.panda(&["check", "--json", "program.panda"]);
        assert_eq!(result.status.success(), success);
        assert!(result.stderr.is_empty());
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["version"], 1);
        assert_eq!(report["ok"], success);
        report["diagnostics"].clone()
    };
    let d = &check(false)[0];
    assert_eq!(d["code"], "E0502");
    assert_eq!(d["kind"], "missing_effect_marker");
    assert_eq!(d["requiredEffects"], json!(["Console"]));
    assert_eq!(
        d["primary"],
        json!({"file":"program.panda","startByte":source.find("print").unwrap(),"endByte":source.find("print").unwrap()+5})
    );
    assert_eq!(d["suggestions"][0]["applicability"], "review");
    assert_eq!(d["suggestions"][0]["edits"][0]["text"], "do ");
    let file = p.0.join("program.panda");
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    fs::write(&file, "fn main()\n  let x = 1\n  x = 2").unwrap();
    let d = &check(false)[0];
    assert_eq!(d["code"], "E0401");
    assert_eq!(
        d["related"][0]["location"]["startByte"],
        "fn main()\n  let ".len()
    );
    fs::write(&file, "fn main()\n  uses Console\n\n  do print([false])").unwrap();
    let d = &check(false)[0];
    assert_eq!(d["code"], "E0301");
    assert_eq!(d["expected"], "Int, Float, Decimal, Bool or String");
    assert_eq!(d["actual"], "Array[Bool]");
    fs::write(&file, b"12\xff").unwrap();
    assert_eq!(check(false)[0]["primary"]["startByte"], 2);
    fs::write(&file, "fn main()\n  uses Console\n\n  do print(7)").unwrap();
    assert_eq!(check(true), json!([]));
}

#[test]
fn first_positive_and_loop_results() {
    all_targets(
        include_str!("../examples/design/first_positive.panda"),
        "4\n7\n7\n",
    );
    all_targets(
        "fn first(_ values: Array[Int]) -> Int
  for x in values
    if x < 0
      continue
    let y = loop
      if x == 0
        break 7
      break x
    break y
  else
    -9

fn main()
  uses Console

  do print(first([-2, 0, 9]))
  do print(first([-2, 4]))
  do print(first([]))
  let x = while false
    break 0
  else
    123
  do print(x)
  let y = loop
    for n in []
      break
    else
      break 42
  do print(y)",
        "7\n4\n-9\n123\n42\n",
    );
}

#[test]
fn iteration_uses_a_stable_input_and_distinct_nested_cursors() {
    all_targets(
        "fn main()
  uses Console

  mut items = [1, 2]
  for x in items
    items = []
    for y in [-1, 0, 1]
      if y == 0
        continue
      do print(x)
      do print(y)
  for x in items
    do print(99)
  else
    do print(0)",
        "1\n-1\n1\n1\n2\n-1\n2\n1\n0\n",
    );
    all_targets(
        "fn visit(_ items: Array[Int])\n  for i in items\n    ()\nfn main()\n  visit([])",
        "",
    );
}

#[test]
fn mutable_parameters_commit_together_only_on_success() {
    all_targets(
        "fn swap(mut _ a: Int, mut _ b: Int)
  let previous = a
  a = b
  b = previous

fn change(mut _ a: Int, mut _ b: Bool, _ n: Int) -> Int
  fails Overflow
  a = 5
  b = false
  try (n + 1)

fn main()
  uses Console

  mut x = 10
  mut y = 20
  mut ready = true
  swap(mut x, mut y)
  do print(x)
  do print(y)
  match change(mut x, mut ready, Int.max)
    Ok(_) -> do print(-1)
    Err(_) -> do print(x)
  if ready
    do print(1)
  match change(mut x, mut ready, 3)
    Ok(n) -> do print(n)
    Err(_) -> do print(-2)
  do print(x)
  if ready == false
    do print(0)",
        "20\n10\n20\n1\n4\n5\n0\n",
    );
}

#[test]
fn rectangle_retains_original_value() {
    let rectangle = include_str!("../examples/design/rectangle.panda");
    all_targets(rectangle, "12\n48\n");
    all_targets(
        &rectangle
            .replace(
                "Rectangle(width: 3, height: 4)",
                "Rectangle(width: 5, height: 5)",
            )
            .replace("scale!(factor: 2)", "scale!(factor: 3)"),
        "25\n225\n",
    );
}

#[test]
fn nested_records_fields_temporaries_and_methods() {
    all_targets(
        "type Outer
  mut pair: Pair
  ready: Bool
type Pair
  mut x: Int
  mut y: Int

extend Pair
  fn same?()
    @x == @y
  fn flip!()
    swap(mut @x, mut @y)
  fn report()
    uses Console
    if @same?()
      do print(0)
    else
      do print(@x)
      do print(@y)

fn swap(mut _ x: Int, mut _ y: Int)
  let previous = x
  x = y
  y = previous

fn wrap(_ p: Pair) -> Outer
  Outer(pair: p, ready: true)

fn main()
  uses Console

  let original = wrap(Pair(x: 11, y: 22))
  mut copy = original
  copy.pair.flip!()
  do copy.pair.report()
  do original.pair.report()
  copy.pair.y = 22
  do copy.pair.report()
  do print(wrap(Pair(x: 4, y: 5)).pair.x)
  let other = if original.ready
    original
  else
    copy
  do print(other.pair.y)
  let selected = loop
    break copy
  do print(selected.pair.x)",
        "22\n11\n11\n22\n0\n4\n22\n22\n",
    );
}

#[test]
fn fallible_record_updates_and_returns() {
    all_targets(
        "type Pair
  mut a: Int
  mut b: Int
extend Pair
  fn scale!(_ n: Int) -> Pair
    fails Overflow
    try @a *= n
    try @b *= n
    @
fn main()
  uses Console

  mut p = Pair(a: 2, b: Int.max)
  match p.scale!(2)
    Ok(_) -> do print(-1)
    Err(_) -> do print(p.a)
  p.b = 3
  match p.scale!(4)
    Ok(q) -> do print(q.b)
    Err(_) -> do print(-2)
  do print(p.a)",
        "2\n12\n8\n",
    );
}

#[test]
fn transfer_checks_both_accounts_and_preserves_error_identity() {
    let transfer = include_str!("../examples/design/transfer.panda");
    all_targets(transfer, "0\n1000\n500\n");
    let details = transfer.replace(
        "Err(_) -> do print(0)",
        "Err(reason) ->
      match reason
        InvalidAmount -> do print(-1)
        InsufficientBalance -> do print(-2)
        AccountFrozen -> do print(-3)
        Overflow -> do print(-4)",
    );
    for (amount, target, flag, left, right) in [
        ("100", "500, frozen: false", 1, 900, 600),
        ("100", "500, frozen: true", -3, 1000, 500),
        ("0", "500, frozen: false", -1, 1000, 500),
        ("-1", "500, frozen: false", -1, 1000, 500),
        ("1001", "500, frozen: false", -2, 1000, 500),
        ("1000", "500, frozen: false", 1, 0, 1500),
        ("100", "Int.max, frozen: false", -4, 1000, i64::MAX),
    ] {
        let source = details.replace("500, frozen: true", target).replace(
            "mut bob, amount: 100)",
            &format!("mut bob, amount: {amount})"),
        );
        all_targets(&source, &format!("{flag}\n{left}\n{right}\n"));
    }
}

#[test]
fn exhaustive_enums_and_caught_failures() {
    all_targets(
        "type Status
  Pending
  Done
  Cancelled
type Job
  status: Status
fn code(_ status: Status) -> Int
  match status
    Pending -> 10
    Done -> 20
    Cancelled -> 30
fn result(_ s: Status) -> Int
  fails Status
  match s
    Pending -> fail Pending
    Cancelled -> fail Cancelled
    Done -> 1
fn forward(_ s: Status) -> Int
  fails Status, Overflow
  match result(s)
    Ok(n) -> try (n + 1)
    Err(e) -> fail e

fn main()
  uses Console

  let job = Job(status: Cancelled)
  do print(code(job.status))
  match forward(Pending)
    Err(e) ->
      match e
        Cancelled -> do print(0)
        Pending -> do print(1)
        Done -> do print(2)
        Overflow -> do print(3)
    Ok(_) -> do print(4)
  match forward(Done)
    Err(_) -> do print(-1)
    Ok(n) -> do print(n)",
        "30\n1\n2\n",
    );
}

#[test]
fn nested_match_and_loop_exit_targets() {
    all_targets(
        "type Flag
  Skip
  Hit
fn flag(_ n: Int) -> Flag
  if n < 2
    Skip
  else
    Hit
fn main()
  uses Console

  let value = for x in [1, 2, 3]
    match flag(x)
      Skip -> continue
      Hit -> break x
  else
    -1
  do print(value)",
        "2\n",
    );
}

#[test]
fn redundant_effect_aliases_and_indirect_calls() {
    all_targets(
        "effects Show = Output, Console
effects Output = Console
fn echo(_ n: Int)
  uses Show, Output
  do print(n)
fn start()
  uses Output
  do echo(42)
fn main()
  uses Console

  do start()",
        "42\n",
    );
}

#[test]
fn stored_results_preserve_a_single_evaluation() {
    all_targets(
        "fn compute(_ n: Int) -> Int
  fails Overflow
  uses Console
  do print(7)
  try (n * n)

fn unwrap(_ result: Result[Int, Overflow]) -> Int
  match result
    Ok(x) -> x
    Err(_) -> -1

fn stored(_ n: Int) -> Result[Int, Overflow]
  if n > 0
    n + 1
  else
    n - 1

fn main()
  uses Console

  let r = do compute(12)
  do print(unwrap(r))
  do print(unwrap(r))
  do print(unwrap(stored(Int.max)))
  do print(unwrap(stored(0)))",
        "7\n144\n144\n-1\n-1\n",
    );
}

#[test]
fn nested_results_are_distinct_from_call_failures() {
    all_targets(
        "type ReadError
  Unavailable
fn read(_ ok: Bool, _ n: Int) -> Result[Int, Overflow]
  fails ReadError
  if ok
    n + 1
  else
    fail Unavailable
fn forward(_ ok: Bool, _ n: Int) -> Result[Int, Overflow]
  fails ReadError
  try read(ok, n)
fn show(_ ok: Bool, _ n: Int)
  uses Console
  match forward(ok, n)
    Err(_) -> do print(-1)
    Ok(stored) ->
      match stored
        Ok(value) -> do print(value)
        Err(_) -> do print(-2)
fn main()
  uses Console

  do show(false, 1)
  do show(true, Int.max)
  do show(true, 41)",
        "-1\n-2\n42\n",
    );
}

#[test]
fn result_error_sets_are_canonical_and_status_is_per_call() {
    all_targets(
        "type Domain
  Corrupt
fn attempt(_ n: Int) -> Int
  fails Overflow, Domain
  if n < 0
    fail Corrupt
  try (n + 1)
fn saved(mut _ x: Int) -> Result[Int, Domain | Overflow]
  x = 9
  attempt(-1)
fn consume(_ result: Result[Int, Overflow | Domain]) -> Int
  match result
    Ok(n) -> n
    Err(e) ->
      match e
        Corrupt -> -1
        Overflow -> -2
fn main()
  uses Console

  mut x = 0
  do print(consume(saved(mut x)))
  do print(x)
  do print(consume(attempt(Int.max)))",
        "-1\n9\n-2\n",
    );
}

#[test]
fn readings_resume_after_domain_and_arithmetic_failures() {
    let source = include_str!("../examples/0.2/readings.panda");
    all_targets(source, "42\n-1\n-2\n1\n");
    let p = Project::new(&source.replace("        Overflow -> do print(-2)\n", ""));
    let result = p.panda(&["check", "--json", "program.panda"]);
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(diagnostic["code"], "E0304");
    assert_eq!(diagnostic["missingCases"], serde_json::json!(["Overflow"]));
}

#[test]
fn measured_runs_preserve_stdout_and_normal_wasm_has_no_profile_exports() {
    let program = "fn main()
  uses Console

  mut data = Array(4, 1)
  let back = data
  match data.set!(2, 7)
    Ok(_) -> ()
    Err(_) -> do print(-1)
  for n in data
    do print(n)
  for n in back
    do print(n)";
    let expected = "1\n1\n7\n1\n1\n1\n1\n1\n";
    all_targets(program, expected);
    let p = Project::new(program);
    let out = p.panda(&["run", "--profile", "memory", "program.panda"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, expected.as_bytes());
    let report: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["version"], 1);
    assert_eq!(report["memory"]["copiedBytes"], 32);
    assert_eq!(report["memory"]["liveBlocks"], 0);
    p.reject(&["run", "--profile", "time", "program.panda"], "memory");
    let bytes = panda_lang::compile(program).unwrap();
    let module = wasmi::Module::new(&wasmi::Engine::default(), &bytes[..]).unwrap();
    let exports: Vec<_> = module.exports().map(|e| e.name()).collect();
    assert_eq!(exports, ["_start"]);
}

#[test]
fn exclusive_buffer_updates_are_checked_and_data_survives_failure() {
    all_targets(
        include_str!("../examples/0.3/exclusive.panda"),
        "1\n-1\n0\n42\n0\n",
    );
}

#[test]
fn view_bounds_and_read_only_iteration_work_on_independent_hosts() {
    all_targets(include_str!("../examples/0.3/views.panda"), "3\n5\n-1\n4\n");
}

#[test]
fn standalone_defaults_keep_sibling_files_intact() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(1)\n");
    let dir = p.0.join("scripts");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("README.md.panda"),
        "fn main()\n  uses Console\n\n  do print(23)\n",
    )
    .unwrap();
    for file in ["README.md", "README.md.exe", "README.md.wasm"] {
        fs::write(dir.join(file), "keep").unwrap();
    }
    p.success(&["build", "scripts/README.md.panda"], "");
    p.node("scripts/target/standalone/wasm/README.md.wasm", "23\n");
    p.success(
        &["build", "scripts/README.md.panda", "--target", "native"],
        "",
    );
    p.native(
        &format!(
            "scripts/target/standalone/native/README.md{}",
            std::env::consts::EXE_SUFFIX
        ),
        "23\n",
    );
    for file in ["README.md", "README.md.exe", "README.md.wasm"] {
        assert_eq!(fs::read(dir.join(file)).unwrap(), b"keep");
    }
    assert!(!p.0.join("target").exists());
}

#[cfg(unix)]
#[test]
fn standalone_defaults_refuse_linked_target_directories() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(7)\n");
    std::os::unix::fs::symlink(".", p.0.join("target")).unwrap();
    for target in ["wasm", "native"] {
        p.reject(
            &["build", "program.panda", "--target", target],
            "build directory",
        );
    }
    assert!(!p.0.join("program.wasm").exists());
    assert!(!p.0.join("program").exists());
}

#[test]
fn standalone_builds_preserve_panda_inputs() {
    let p = Project::new("fn main()\n  uses Console\n\n  do print(7)\n");
    for name in ["another.panda", "Panda.toml", "Panda.lock"] {
        let path = p.0.join(name);
        fs::write(&path, "original").unwrap();
        for target in ["wasm", "native"] {
            p.reject(
                &["build", "program.panda", "--target", target, "-o", name],
                "distinct",
            );
            assert_eq!(fs::read(&path).unwrap(), b"original");
        }
        if std::env::consts::EXE_EXTENSION.is_empty() {
            let source = format!("{name}.panda");
            fs::write(
                p.0.join(&source),
                "fn main()\n  uses Console\n\n  do print(7)\n",
            )
            .unwrap();
            p.reject(&["build", &source, "--target", "native"], "distinct");
            assert_eq!(fs::read(&path).unwrap(), b"original");
        }
    }
    if p.0.join("ANOTHER.PANDA").exists() {
        p.reject(
            &["build", "program.panda", "-o", "ANOTHER.PANDA"],
            "distinct",
        );
        assert_eq!(fs::read(p.0.join("another.panda")).unwrap(), b"original");
    }
    p.reject(&["build", "program.panda", "-o", "new.panda"], "distinct");
    assert!(!p.0.join("new.panda").exists());
}

#[test]
fn native_errors_do_not_execute_or_replace_existing_artifacts() {
    let project = Project::new("fn main()\n  uses Console\n\n  do print(1)\n  print(2)");
    let path = project.0.join("out");
    fs::write(&path, b"previous").unwrap();
    let args = ["build", "--target", "native", "program.panda", "-o", "out"];
    project.reject(&args, "requires do");
    assert_eq!(fs::read(&path).unwrap(), b"previous");

    fs::write(
        project.0.join("program.panda"),
        "fn main()\n  uses Console\n\n  do print(7)",
    )
    .unwrap();
    project.reject(
        &[
            "build",
            "--target",
            "native",
            "program.panda",
            "-o",
            "program.panda",
        ],
        "distinct",
    );
    let failure = Command::new(env!("CARGO_BIN_EXE_panda"))
        .args(args)
        .current_dir(&project.0)
        .env("TMPDIR", &path)
        .env("TMP", &path)
        .env("TEMP", &path)
        .output()
        .unwrap();
    assert_eq!(failure.status.code(), Some(1));
    assert!(failure.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&failure.stderr).contains("native build needs temporary storage"),
        "{failure:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), b"previous");
    assert_eq!(fs::read_dir(&project.0).unwrap().count(), 2);

    project.success(&["build", "--target", "native", "program.panda"], "");
    project.native(
        &format!(
            "target/standalone/native/program{}",
            std::env::consts::EXE_SUFFIX
        ),
        "7\n",
    );
}

#[test]
fn native_and_wasm_agree_on_extreme_values_and_short_circuiting() {
    all_targets(
        "fn emit(_ n: Int) -> Int
  uses Console
  do print(n)
  n
fn pair(_ x: Int, _ y: Int) -> Int
  x
fn check(_ n: Int) -> Int
  fails Overflow
  uses Console
  pair(try (n * -1), do emit(5))
fn main()
  uses Console

  match do check(Int.min)
    Ok(v) -> do print(v)
    Err(_) -> do print(0)
  match do check(Int.max)
    Ok(v) -> do print(v)
    Err(_) -> do print(0)
  do print(9007199254740993)
  do print(-9223372036854775808)",
        "0\n5\n-9223372036854775807\n9007199254740993\n-9223372036854775808\n",
    );
}

#[test]
fn overflow_rolls_back_each_operator_and_continues_on_all_targets() {
    use std::fmt::Write;
    let values = [
        i64::MIN,
        i64::MIN + 1,
        -9_007_199_254_740_993,
        -3_037_000_500,
        -3_037_000_499,
        -2,
        -1,
        0,
        1,
        2,
        3_037_000_499,
        3_037_000_500,
        9_007_199_254_740_993,
        i64::MAX - 1,
        i64::MAX,
    ];
    let program = format!(
        "fn compute(mut _ dest: Int, _ a: Int, _ b: Int, _ op: Int)
  fails Overflow
  dest = a
  if op == 0
    try dest += b
  if op == 1
    try dest -= b
  if op == 2
    try dest *= b
  if op == 3
    dest = try (-dest)
fn main()
  uses Console

  let values = {values:?}
  for a in values
    for b in values
      for op in [0, 1, 2, 3]
        mut out = 42
        match compute(mut out, a, b, op)
          Ok(_) -> do print(1)
          Err(_) -> do print(0)
        do print(out)
  do print(99)"
    );
    // Compute in a wider type and check both the status and the caller's
    // destination. A failed call must undo even the first assignment.
    let mut expected = String::new();
    for a in values.map(i128::from) {
        for b in values.map(i128::from) {
            for result in [a + b, a - b, a * b, -a] {
                match i64::try_from(result) {
                    Ok(value) => writeln!(expected, "1\n{value}").unwrap(),
                    Err(_) => expected.push_str("0\n42\n"),
                }
            }
        }
    }
    expected.push_str("99\n");
    all_targets(&program, &expected);
}

#[test]
fn generated_updates_preserve_every_element_and_snapshot_on_every_target() {
    use std::fmt::Write;
    const LEN: usize = 13;
    let mut source = String::from(
        "fn update(mut _ data: Array[Int], _ at: Int, _ value: Int, _ abort: Bool)
  fails Bounds
  try data.set!(at, value)
  if abort
    fail Bounds
fn show(_ values: View[Int])
  uses Console
  for n in values
    do print(n)
fn main()
  uses Console

  mut a = Array(13, 1)
  mut b = Array(13, 2)
",
    );
    let mut expected = String::new();
    let mut model = [[1i64; LEN], [2i64; LEN]];
    let mut saved = vec![];
    let mut seed = 83_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 8
    };
    for i in 0..96 {
        let side = next() as usize % 2;
        let name = ["a", "b"][side];
        let other = ["b", "a"][side];
        let value = i64::from(next()) - 5000000;
        match next() % 6 {
            0 => {
                writeln!(source, "  {name} = {other}").unwrap();
                model[side] = model[1 - side];
            }
            1 => {
                writeln!(source, "  {name}.fill!({value})").unwrap();
                model[side].fill(value);
            }
            2 => {
                writeln!(source, "  let saved{i} = {name}").unwrap();
                saved.push((i, model[side]));
            }
            3 => {
                writeln!(source,"  mut buf{i} = Buffer({name})\n  buf{i}.fill!({value})\n  {name} = Array(take buf{i})").unwrap();
                model[side].fill(value);
            }
            _ => {
                let index = (next() % 17) as i64 - 2;
                let abort = next() % 3 == 0;
                writeln!(source,"  match update(mut {name}, {index}, {value}, {abort})\n    Ok(_) -> do print(1)\n    Err(_) -> do print(0)").unwrap();
                if let Some(item) = model[side].get_mut(index as usize)
                    && !abort
                {
                    *item = value;
                    expected.push_str("1\n");
                } else {
                    expected.push_str("0\n");
                }
            }
        }
        writeln!(source, "  do show(a.view())\n  do show(b.view())").unwrap();
        for n in model.iter().flatten() {
            writeln!(expected, "{n}").unwrap();
        }
    }
    for (i, snapshot) in saved {
        writeln!(source, "  do show(saved{i}.view())").unwrap();
        for n in snapshot {
            writeln!(expected, "{n}").unwrap();
        }
    }
    all_targets(&source, &expected);
    for last_use in [true, false] {
        let wasm = panda_lang::compile_configured(&source, true, last_use).unwrap();
        let mut bytes = vec![];
        let m = panda_lang::execute_profiled(&wasm, &mut bytes).unwrap();
        assert_eq!(bytes, expected.as_bytes());
        assert_eq!(m["liveBlocks"], 0);
        assert_eq!(m["liveBytes"], 0);
    }
}

#[test]
fn explicit_discard_runs_once_and_preserves_propagation() {
    all_targets(
        "fn ready?() => true
fn payload() -> Array[Int]
  uses Console
  do print(1)
  Array(3, 7)
fn run()
  fails Overflow
  uses Console
  if ready?()
    discard do payload()
  discard try (Int.max + 1)
  do print(-1)
fn main()
  uses Console
  match do run()
    Ok(_) -> do print(-2)
    Err(_) -> do print(2)",
        "1\n2\n",
    );
}

#[test]
fn constants_are_shared_by_both_backends_without_a_global_initializer() {
    all_targets(
        "const answer = base * 2
const base = 21
const text = \"🐼\"
const values = [21, 42]
const price = 1.25d + 2
const half = 1.5 / 3

fn main()
  uses Console
  const local = answer + 1
  const ready = local == 43
  if ready
    do print(text)
    do print(answer)
    do print(price)
    do print(half)
  mut copy = values
  copy.fill!(0)
  for n in values
    do print(n)",
        "🐼\n42\n3.25\n0.5\n21\n42\n",
    );
}

#[test]
fn labelled_arguments_are_evaluated_once_in_declaration_order() {
    all_targets(
        "type Point
  x: Int
  y: Int
extend Point
  fn show(prefix n: Int)
    uses Console
    do print(n)
    do print(@x)
    do print(@y)
fn mark(_ n: Int) -> Int
  uses Console
  do print(n)
  n
fn consume(from start: Point, to end: Int)
  uses Console
  do start.show(prefix: end)
fn main()
  uses Console
  do consume(from: Point(x: do mark(1), y: do mark(2)), to: do mark(3))",
        "1\n2\n3\n3\n1\n2\n",
    );
}

#[test]
fn pipeline_snapshots_before_other_arguments_and_runs_each_stage_once() {
    all_targets(
        "fn mark(_ n: Int) -> Int
  uses Console
  do print(n)
  n
fn choose(before x: Int, value y: Int) -> Int => y
fn replace(mut _ n: Int) -> Int
  n = 9
  n
fn increment(_ n: Int) -> Int
  fails Overflow
  try (n + 1)
fn main()
  fails Overflow
  uses Console

  do mark(1)
    |> choose(before: do mark(2), value: $)
    |> do print($)
  mut x = 4
  x |> choose(before: replace(mut x), value: $) |> do print($)
  do print(x)
  [8, 9] |> $.length() |> try increment($) |> do print($)
  7 |> choose(before: 6 |> try increment($), value: $) |> do print($)",
        "1\n2\n1\n4\n9\n3\n7\n",
    );
}

#[test]
fn closures_lift_only_referenced_snapshots_and_reuse_normal_value_semantics() {
    all_targets(
        r#"type Limit
  n: Int
extend Limit
  fn allowed?(_ value: Int)
    let above = fn(_ n) => n > @n
    above(value)

fn main()
  uses Console

  mut minimum = 3
  mut text = "old"
  mut items = [1, 2, 3]
  let eligible = fn(n: Int) => n > minimum
  let before = fn(_ count) => count == items.length()
  let read = fn() => text
  let predicate = eligible
  let indirect = fn(value x: Int)
    if predicate(n: x)
      read()
    else
      "no"
  minimum = 9
  text = "new"
  items = []
  if eligible(n: 5)
    do print(5)
  if before(3)
    do print(indirect(value: 5))
  if Limit(n: 2).allowed?(4)
    do print(indirect(value: 1))
  let twice = fn(_ x: Int) => x + x
  match twice(4)
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)
  match twice(Int.max)
    Ok(_) -> do print(-2)
    Err(_) -> do print(0)
  for i in [1, 2]
    let capture = fn() => i
    do print(capture())"#,
        "5\nold\nno\n8\n0\n1\n2\n",
    );
}

#[test]
fn defaulted_record_fields_and_type_methods_preserve_order_and_value_independence() {
    all_targets(
        r#"const opening = 6 * 7
type Line
  n: Int = opening
  mut points: Array[Int] = [1, 2]
  label: String = "行"
  id: Int
extend type Line
  fn make(id: Int) -> Line => Line(id: id)
fn mark(_ n: Int) -> Int
  uses Console
  do print(n)
  n
fn main()
  uses Console

  mut first = Line.make(id: 1)
  let second = Line.make(id: 2)
  first.points.fill!(9)
  do print(first.label)
  do print(second.n)
  for p in second.points
    do print(p)
  let last = Line(n: do mark(7), id: do mark(8))
  do print(last.id)"#,
        "行\n42\n1\n2\n7\n8\n8\n",
    );
}

#[test]
fn payload_layouts_and_nested_matches_are_portable() {
    all_targets(
        r#"type Event[T]
  Idle
  Received(_ data: T)
  Renamed(from: T, to: T)

type User
  name: String

fn describe(_ event: Event[String]) -> String
  match event
    Received(value) -> value
    Idle -> "idle"
    Renamed(from: _, to: name) -> name

fn lookup(_ key: Int) -> Option[User]
  fails Bounds

  if key < 0
    fail Bounds
  if key == 0
    None
  else
    Some(User(name: "熊猫"))

fn display(_ response: Result[Option[User], Bounds]) -> String
  match response
    Ok(Some(user)) -> user.name
    Ok(None) -> "missing"
    Err(_) -> "failed"

fn main()
  uses Console

  do print(describe(Idle))
  let event = Received("ready")
  do print(describe(event))
  do print(describe(Renamed(from: "before", to: "after")))
  do print(display(lookup(5)))
  do print(display(lookup(0)))
  do print(display(lookup(-1)))
  do print(display(Ok(None)))
  do print(display(Err(Bounds)))"#,
        "idle\nready\nafter\n熊猫\nmissing\nfailed\nmissing\nfailed\n",
    );
}

#[test]
fn payloads_project_only_the_active_fields_in_records_and_products() {
    all_targets(
        r#"type Packet[T]
  Empty
  Pair(first: Option[T], last: Option[T])

type Envelope
  item: Packet[String]

fn extract(_ envelope: Envelope) -> String
  match envelope.item
    Empty -> "empty"
    Pair(first: Some(x), last: None) -> x
    Pair(first: Some(_), last: Some(end)) -> end
    Pair(first: None, last: _) -> "none"

fn main()
  uses Console

  do print(extract(Envelope(item: Pair(first: Some("first"), last: None))))
  do print(extract(Envelope(item: Pair(first: Some("skip"), last: Some("last")))))
  do print(extract(Envelope(item: Pair(first: None, last: None))))
  do print(extract(Envelope(item: Empty)))"#,
        "first\nlast\nnone\nempty\n",
    );
}

#[test]
fn absence_and_required_values_agree_on_all_hosts() {
    let source = r#"type LookupError
  Missing

fn reason(mut _ called: Int) -> LookupError
  called = 42
  Missing

fn read(_ data: View[Int], _ index: Int) -> Int
  fails LookupError

  try data.get(index).require(Missing)

fn main()
  fails Bounds, LookupError
  uses Console

  let a = [0, 9]
  let b = Buffer(1, 7)
  let view = a.view()
  do print(try a.get(0).require(Bounds))
  do print(try b.get(0).require(Bounds))
  mut called = 0
  do print(try view.get(1).require(reason(mut called)))
  do print(called)
  for index in [-1, 2, 0]
    match read(view, index)
      Ok(n) -> do print(n)
      Err(Missing) -> do print(-1)
  let saved = a.get(1)
  match saved
    Some(x) -> do print(x)
    None -> do print(-2)
  let word = Some("你好")
  do print(try word.require(Bounds))"#;
    all_targets(source, "0\n7\n9\n42\n-1\n-1\n0\n9\n你好\n");
}

#[test]
fn parametric_calls_share_source_but_specialize_value_layouts() {
    all_targets(
        r#"fn identity[T](_ value: T) -> T => value

fn select[T](_ item: Option[T], fallback: T) -> T
  match item
    Some(x) -> identity(x)
    None -> fallback

fn swap[T](mut _ a: T, mut _ b: T)
  let value = a
  a = b
  b = value

fn absent[T]() -> Option[T] => None

fn main()
  uses Console

  let saved: Option[String] = None
  do print(select(saved, fallback: "unknown"))
  do print(select(Some(42), fallback: 99))
  do print(select(absent[Int](), fallback: 6))
  do print(identity[String]("text"))
  mut first = "a"
  mut second = "b"
  swap(mut first, mut second)
  do print(first)
  do print(second)
  let answer: Result[Int, Bounds] = Ok(7)
  match answer
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)"#,
        "unknown\n42\n6\ntext\nb\na\n7\n",
    );
}

#[test]
fn generic_record_methods_bind_self_and_preserve_rollback() {
    all_targets(
        include_str!("fixtures/generic_methods.panda"),
        "3\nfirst\n1\n49.99\n5\n0\n",
    );
}

#[test]
fn generic_record_layouts_compose_with_arrays_aliases_and_maps() {
    all_targets(
        include_str!("fixtures/generic_records.panda"),
        "after\nbefore\n6.78\n1\nafter\nafter\n9\nhit\n",
    );
}

#[test]
fn enum_equality_requires_a_single_payload_free_type() {
    let declarations = "type Level\n  Low\n  High\n\ntype Status\n  Busy\n  Idle\n\n";
    all_targets(
        &format!(
            "{declarations}{}",
            r#"fn same?(_ left: Level, _ right: Level)
  forbids HeapAlloc

  left == right

fn main()
  uses Console

  mut levels = Map[Level, Level]()
  levels.set!(Low, High)
  match levels.get(Low)
    None -> do print(0)
    Some(value) ->
      if value == High and same?(Low, value) == false
        do print(1)
"#
        ),
        "1\n",
    );
    for expr in [
        "Low == Busy",
        "High == 1",
        "Low < High",
        "Some(1) == Some(1)",
    ] {
        let source = format!("{declarations}fn bad?() => {expr}\n");
        assert_eq!(
            panda_lang::check(&source).unwrap_err().code,
            panda_lang::Code::TYPE,
            "{expr}"
        );
    }
}

#[test]
fn ordered_maps_index_compound_values_and_preserve_colliding_keys() {
    all_targets(
        include_str!("../examples/0.11/order_index.panda"),
        "Erica\n100\n2\n2\nMary\n550\n0\n1\n49.99\n550\n50.01\n",
    );
    all_targets(
        include_str!("fixtures/map_values.panda"),
        "first\nsecond\n2\n2.5\nmin\nmin\nchanged\ncollision\nmax\nmax\n102\n",
    );
}

#[test]
fn growing_arrays_keep_their_initialized_range_on_every_host() {
    all_targets(include_str!("fixtures/odd_rows.panda"), "26\n42\n☕\n903\n");
    all_targets(
        include_str!("fixtures/variable_capacity.panda"),
        "8390656\n",
    );
    all_targets(
        include_str!("fixtures/bulk_arrays.panda"),
        "🛶\n3\n4096\n8192\n2\n7\n11\n514\n0\n",
    );
    all_targets(
        include_str!("fixtures/array_growth.panda"),
        "999\n1000\n1001\nabc\nabc\nabc\nabc\nright\nright\n3\n3\n5\n5\n5\n",
    );
    all_targets(include_str!("../examples/0.11/exchange.panda"), "1\n2\n3\n");
}

#[test]
fn generic_arrays_support_records_nested_collections_and_enums_on_all_hosts() {
    all_targets(
        include_str!("../examples/0.11/orders.panda"),
        "1\n🐼\n4\nred\n🐼\n4\nred\n2\n1\n2\n0\n",
    );
    all_targets(
        include_str!("fixtures/nested_arrays.panda"),
        "10\n0\n🌍\n77\n1.5\n2.75\n1\n2\n",
    );
}

#[test]
fn typed_buffers_and_slices_preserve_snapshots_and_children_on_all_hosts() {
    all_targets(
        include_str!("fixtures/typed_bounds.panda"),
        "1\n0\n2\n3\n4\ninitial\nfresh\nfresh\nfresh\nafter\n3\n7\n7\n1.5\n1.5\n",
    );
    all_targets(
        include_str!("fixtures/typed_storage.panda"),
        "γ\n2.75\n🐼\n22\n11\n22\n11\none\nnew\nnew\none\ntwo\n",
    );
}

#[test]
fn arrays_of_strings_preserve_snapshots_while_iterating() {
    all_targets(
        r#"fn fallback(_ text: String) -> String => text

fn main()
  fails Bounds
  uses Console

  let empty: Array[String] = []
  do print(empty.length())
  let original = ["熊猫", fallback("two"), ""]
  mut current = original
  try current.set!(1, "new")
  for word in current
    do print(word)
    try current.set!(2, "later")
  do print(current.length())
  do print(try original.get(1).require(Bounds))
  do print(try current.get(2).require(Bounds))
  match current.get(Int.min)
    Some(_) -> do print(-1)
    None -> do print(1)
  match current.set!(3, "bad")
    Ok(_) -> do print(-1)
    Err(Bounds) -> do print(2)"#,
        "0\n熊猫\nnew\n\n3\ntwo\nlater\n1\n2\n",
    );
}

#[test]
fn maps_distinguish_absent_keys_zero_and_stored_none() {
    all_targets(
        r#"fn show(_ result: Option[Option[Int]]) -> Int
  match result
    Some(Some(n)) -> n
    Some(None) -> -1
    None -> -2

fn main()
  fails Bounds
  uses Console

  mut counts = Map[String, Int]()
  counts.set!("", 0)
  counts.set!("熊猫", 2)
  counts.set!("熊猫", 3)
  do print(counts.length())
  do print(try counts.get("").require(Bounds))
  let snapshot = counts
  for key in counts
    do print(key)
    counts.set!("changed", 5)
  do print(snapshot.length())
  do print(counts.length())
  do print(try snapshot.get("熊猫").require(Bounds))
  mut values = Map[String, Option[Int]]()
  do print(show(values.get("present")))
  values.set!("present", None)
  do print(show(values.get("present")))
  values.set!("present", Some(0))
  do print(show(values.get("present")))"#,
        "2\n0\n\n熊猫\n2\n3\n3\n-2\n-1\n0\n",
    );
}

#[test]
fn maps_rehash_without_reordering_keys_or_changing_snapshots() {
    use std::fmt::Write;
    let mut source =
        "fn main()\n  fails Bounds\n  uses Console\n\n  mut data = Map[String, Int]()\n"
            .to_string();
    let mut expected = String::new();
    for i in 0..220 {
        writeln!(source, "  data.set!(\"word{i}\", {i})").unwrap();
        if i == 15 {
            source.push_str("  let snapshot = data\n");
        }
        writeln!(expected, "word{i}\n{i}").unwrap();
    }
    source.push_str("  for key in data\n    do print(key)\n    do print(try data.get(key).require(Bounds))\n  do print(snapshot.length())\n  do print(data.length())");
    expected.push_str("16\n220\n");
    all_targets(&source, &expected);
}

#[test]
fn byte_windows_use_raw_utf8_and_checked_exclusive_storage() {
    all_targets(
        r#"fn show(_ bytes: View[Byte])
  uses Console

  do print(bytes.length())
  for byte in bytes
    do print(byte)

fn consume(take _ data: Buffer[Byte])
  uses Console

  do show(data.view())

fn main()
  fails Bounds
  uses Console

  let sample = "é\0"
  do show(sample.bytes())
  do print("熊猫🐼".bytes().length())
  do print(try sample.bytes().get(1).require(Bounds))
  mut bytes = Buffer[Byte](3, 255)
  try bytes.set!(0, 65)
  try bytes.set!(1, 0)
  match bytes.set!(2, 256)
    Ok(_) -> do print(-1)
    Err(Bounds) -> do print(1)
  match bytes.get(-1)
    Some(_) -> do print(-1)
    None -> do print(2)
  do show(try bytes.view(1..3))
  do consume(take bytes)"#,
        "3\n195\n169\n0\n10\n169\n1\n2\n2\n0\n255\n3\n65\n0\n255\n",
    );
}

#[test]
fn utf8_views_count_their_own_units_and_iterate_exact_segments() {
    use unicode_segmentation::UnicodeSegmentation;
    let samples = [
        "",
        "熊猫🐼",
        "é",
        "e\u{301}",
        "🇦🇺🇯🇵🇶",
        "🏳️‍🌈👩🏽‍🚒👨‍👩‍👧‍👦",
        "\r\n",
        "\u{600}a",
        "🇪🇸\0é",
        "각",
        "क्षि",
        "a \u{3000}b\u{a0}三",
    ];
    let mut source = r#"fn inspect(_ text: String)
  uses Console

  do print(text.bytes().length())
  do print(text.scalars().count())
  do print(text.graphemes().count())
  for scalar in text.scalars()
    do print(scalar)
  for glyph in text.graphemes()
    do print(glyph)
  let words = text.words()
  do print(words.length())
  for word in words
    do print(word)

fn main()
  uses Console

"#
    .to_owned();
    let mut expected = String::new();
    use std::fmt::Write;
    for s in samples {
        let literal = s
            .replace('\r', "\\r")
            .replace('\n', "\\n")
            .replace('\0', "\\0");
        writeln!(source, "  do inspect(\"{literal}\")").unwrap();
        writeln!(
            expected,
            "{}\n{}\n{}",
            s.len(),
            s.chars().count(),
            s.graphemes(true).count()
        )
        .unwrap();
        for c in s.chars() {
            writeln!(expected, "{c}").unwrap()
        }
        for g in s.graphemes(true) {
            writeln!(expected, "{g}").unwrap()
        }
        writeln!(expected, "{}", s.split_whitespace().count()).unwrap();
        for w in s.split_whitespace() {
            writeln!(expected, "{w}").unwrap()
        }
    }
    all_targets(&source, &expected);
}

#[test]
fn division_matches_mathematical_integers_without_backend_traps() {
    use std::fmt::Write;
    let mut source = String::from(
        r#"const quotient = -5 // 2
const remainder = 5 % -2
const exact = -6 / 2
fn show(_ x: Int, _ y: Int)
  uses Console

  match x / y
    Ok(q) -> do print(q)
    Err(InexactDivision) -> do print("fraction")
    Err(DivisionByZero) -> do print("zero")
    Err(Overflow) -> do print("overflow")
  match x // y
    Ok(q) -> do print(q)
    Err(DivisionByZero) -> do print("zero")
    Err(Overflow) -> do print("overflow")
  match x % y
    Ok(r) -> do print(r)
    Err(DivisionByZero) -> do print("zero")

fn main()
  uses Console

  do print(quotient)
  do print(remainder)
  do print(exact)
"#,
    );
    let mut output = String::from("-3\n-1\n-3\n");
    let edges = [i64::MIN, -7, -6, -2, -1, 0, 1, 2, 6, 7, i64::MAX];
    for x in edges {
        for y in edges {
            writeln!(source, "  do show({x}, {y})").unwrap();
            if y == 0 {
                output.push_str("zero\nzero\nzero\n");
                continue;
            }
            let (x, y) = (x as i128, y as i128);
            let q = (x * y.signum()).div_euclid(y.abs());
            let r = x - q * y;
            if q > i64::MAX as i128 {
                output.push_str("overflow\noverflow\n0\n");
                continue;
            }
            if r == 0 {
                writeln!(output, "{q}").unwrap();
            } else {
                output.push_str("fraction\n");
            }
            writeln!(output, "{q}\n{r}").unwrap();
        }
    }
    all_targets(&source, &output);
}

#[test]
fn binary64_literals_operations_and_contextual_integers_agree() {
    all_targets(
        r#"type Point
  x: Float
  y: Float
fn average(_ p: Point) -> Float
  (p.x + p.y) / 2

fn choose(_ left: Bool) -> Float
  if left
    2
  else
    0.25

fn main()
  uses Console

  let exact: Float = 9007199254740994
  do print(average(Point(x: 1, y: 2.0)))
  do print(1 + 0.5)
  do print(exact)
  do print(choose(false))
  do print(0.1 + 0.2)
  do print(1.0 / 0.0)
  do print(1.0 / -0.0)
  do print(0.0 / 0.0)
  do print(1.25e-3 * 100)
  if 1.0 < 2
    do print(4.5 - 1)
  else
    do print(-1)"#,
        "1.5\n1.5\n9007199254740994\n0.25\n0.30000000000000004\ninf\n-inf\nNaN\n0.125\n3.5\n",
    );
}

#[test]
fn binary64_conversions_check_full_int_range_and_round_only_on_request() {
    all_targets(
        r#"fn as_float(_ n: Int)
  uses Console

  match Float(n)
    Ok(value) -> do print(value)
    Err(PrecisionLoss) -> do print("precision")

fn as_int(_ n: Float)
  uses Console

  match Int(n)
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("overflow")
    Err(PrecisionLoss) -> do print("precision")
    Err(NonFinite) -> do print("nonfinite")

fn main()
  fails Overflow, NonFinite
  uses Console

  do as_float(9007199254740992)
  do as_float(9007199254740993)
  do as_float(9007199254740994)
  do as_float(Int.min)
  do as_float(Int.max)
  do print(Float(9007199254740993, rounding: HalfEven))
  do as_int(9223372036854775808.0)
  do as_int(-9223372036854775808.0)
  do as_int(0.5)
  do as_int(1.0 / 0.0)
  do as_int(0.0 / 0.0)
  do print(try Int(-3.5, rounding: HalfEven))
  do print(try Int(2.5, rounding: HalfEven))
  do print(try Int(3.5, rounding: HalfEven))"#,
        "9007199254740992\nprecision\n9007199254740994\n-9223372036854776000\nprecision\n9007199254740992\noverflow\n-9223372036854775808\nprecision\nnonfinite\nnonfinite\n-4\n2\n4\n",
    );
}

#[test]
fn floating_point_output_uses_shortest_decimal_and_signed_zero() {
    all_targets(
        r#"const quarter = 1.0 / 4
fn main()
  uses Console

  let zero = 0.0
  do print(-zero)
  do print(1.0 / -zero)
  do print(1.0e-10)
  do print(-1.0e+21)
  do print(quarter)
  let f = if true
    1
  else
    0.5
  do print(f * quarter)
  let g = match [1].get(1)
    Some(_) -> 1
    None -> 0.25
  do print(g)
  do print(1000000000000000.25)"#,
        "-0\n-inf\n0.0000000001\n-1000000000000000000000\n0.25\n0.25\n0.25\n1000000000000000.2\n",
    );
}

#[test]
fn decimal_arithmetic_remains_exact_in_records_branches_and_generic_payloads() {
    all_targets(
        r#"const total = 0.1d + 0.2d
type Price
  amount: Decimal
  fee: Decimal = 0.05d
fn get[T](_ item: T) -> T => item
fn cost(_ price: Price, _ qty: Int) -> Decimal
  fails Overflow, PrecisionLoss

  let subtotal = try (price.amount * qty)
  try (subtotal + price.fee)
fn ratio(_ a: Decimal, _ b: Decimal)
  uses Console

  match a / b
    Ok(n) -> do print(n)
    Err(Overflow) -> do print("overflow")
    Err(DivisionByZero) -> do print("zero")
    Err(InexactDivision) -> do print("inexact")

fn main()
  fails Overflow, PrecisionLoss, DivisionByZero, InexactDivision
  uses Console

  do print(total)
  let price = Price(amount: 19.99d)
  let value: Option[Decimal] = Some(try cost(price, 3))
  match get(value)
    Some(n) -> do print(n)
    None -> do print(-1)
  let x = if true
    Int.min
  else
    1d
  do print(x)
  do print(try (x - 1d))
  do ratio(5d, 2)
  do ratio(1, 3d)
  do ratio(3d, 0d)
  do ratio(1e-34d, 10d)
  do ratio(1e33d, 0.01d)
  do print(try 1d.divide(8, scale: 2, rounding: HalfEven))
  do print(try (-3d).divide(8d, scale: 2, rounding: HalfEven))
  if 1.00d == 1
    do print(9999999999999999999999999999999999d)
  else
    do print(-1)"#,
        "0.3\n60.02\n-9223372036854775808\n-9223372036854775809\n2.5\ninexact\nzero\ninexact\noverflow\n0.12\n-0.38\n9999999999999999999999999999999999\n",
    );
}

#[test]
fn decimal_conversion_uses_exact_binary_value_and_specific_error_tags() {
    all_targets(
        r#"fn binary(_ n: Decimal)
  uses Console

  match Float(n)
    Ok(v) -> do print(v)
    Err(PrecisionLoss) -> do print("precision")

fn decimal(_ n: Float)
  uses Console

  match Decimal(n)
    Ok(v) -> do print(v)
    Err(Overflow) -> do print("overflow")
    Err(PrecisionLoss) -> do print("precision")
    Err(NonFinite) -> do print("nonfinite")

fn integer(_ n: Decimal)
  uses Console

  match Int(n)
    Ok(v) -> do print(v)
    Err(Overflow) -> do print("overflow")
    Err(PrecisionLoss) -> do print("precision")

fn main()
  fails Overflow, NonFinite
  uses Console

  do binary(0.5d)
  do binary(0.1d)
  do binary(9007199254740993d)
  do binary(9007199254740994d)
  do decimal(0.1)
  do decimal(0.5)
  do decimal(1.0e100)
  do decimal(1.0 / 0.0)
  do decimal(1.0e-100)
  do integer(3.0d)
  do integer(3.1d)
  do integer(9223372036854775808d)
  do integer(-9223372036854775808d)
  do print(try Int(-2.5d, rounding: HalfEven))
  do print(try Int(-3.5d, rounding: HalfEven))
  do print(try Decimal(0.1, rounding: HalfEven))
  do print(Float(0.1d, rounding: HalfEven))
  do print(Decimal(Int.min))
  do print(Decimal(Int.max))
  do print(try Decimal(1.0e-100, rounding: HalfEven))"#,
        "0.5\nprecision\nprecision\n9007199254740994\nprecision\n0.5\noverflow\nnonfinite\nprecision\n3\nprecision\noverflow\n-9223372036854775808\n-2\n-4\n0.1000000000000000055511151231257827\n0.1\n-9223372036854775808\n9223372036854775807\n0\n",
    );
}

#[test]
fn refined_values_validate_explicitly_and_preserve_nominal_identity() {
    all_targets(
        r#"alias Pixel = Int[0..=255]
alias Shade = Pixel
type Channel = Pixel
type Email = String where valid_email?(@)
alias ContactEmail = Email
type LoginName = String where valid_email?(@)
errors ParseError = Invalid[Pixel], Invalid[Email]

fn valid_email?(_ raw: String) => raw.contains?("@")
fn as_contact(_ raw: String) -> Email
  fails Invalid[Email]
  try ContactEmail(raw)
fn invert(_ p: Pixel) -> Pixel => 255 - p
fn normalize(_ p: Pixel) -> Float => p / 255.0
fn brighten(_ a: Pixel, _ b: Pixel) -> Pixel
  fails Invalid[Pixel]
  try Shade(a + b)
fn validate(_ raw: Int) -> Pixel
  fails ParseError

  try Shade(raw)
fn main()
  uses Console

  let p: Pixel = 255
  do print(invert(p))
  do print(normalize(p))
  let channel = Channel(p)
  if channel == Channel(255)
    do print(1)
  match brighten(p, 1)
    Ok(v) -> do print(v)
    Err(_) -> do print("overflowing pixel")
  match validate(128)
    Ok(v) -> do print(v)
    Err(_) -> do print("invalid")
  match validate(256)
    Ok(v) -> do print(v)
    Err(_) -> do print("outside")
  match as_contact("panda")
    Ok(_) -> do print(-1)
    Err(_) -> do print("bad email")
  match as_contact("bear@panda")
    Ok(_) -> do print("valid")
    Err(_) -> do print(-1)"#,
        "0\n1\n1\noverflowing pixel\n128\noutside\nbad email\nvalid\n",
    );
}

#[test]
fn checked_no_allocation_calls_execute_on_all_backends() {
    all_targets(
        r#"restrictions Realtime = HeapAlloc

fn edit(mut _ data: Buffer[Int], _ index: Int)
  fails Bounds
  forbids Realtime

  try data.set!(index, 42)

fn first(_ data: View[Int]) -> Int
  forbids HeapAlloc

  match data.get(0)
    Some(n) -> n
    None -> -1

fn main()
  fails Bounds
  uses Console

  mut data = Buffer(1, 0)
  try edit(mut data, 0)
  do print(first(data.view()))
  let empty = Buffer(0, 0)
  do print(first(empty.view()))"#,
        "42\n-1\n",
    );
}

#[test]
fn logical_operators_check_both_branches_but_short_circuit_on_all_hosts() {
    all_targets(
        r#"fn trace?(_ x: Int)
  uses Console

  do print(x)
  x > 0

fn main()
  uses Console

  if true or false and do trace?(10)
    do print(1)
  if false and do trace?(20) or -3 < 0
    do print(2)
  if do trace?(3) and (do trace?(4) or do trace?(30))
    do print(5)
  if do trace?(-6) or do trace?(7)
    do print(8)
"#,
        "1\n2\n3\n4\n5\n-6\n7\n8\n",
    );
}

#[test]
fn interface_values_keep_receiver_identity_across_calls_and_branches() {
    all_targets(
        r#"interface CacheKey
  fn key() -> String

interface PartitionKey
  fn key() -> String

type Order
  code: String
  region: String

type Customer
  email: String

extend Order
  fn key() -> String => "ordinary"

extend Order as CacheKey
  fn key() -> String => @code

extend Order as PartitionKey
  fn key() -> String => @region

extend Customer as CacheKey
  fn key() -> String => @email

fn choose(_ use_order: Bool, _ order: Order) -> CacheKey
  if use_order
    order as CacheKey
  else
    Customer(email: "hello") as CacheKey

fn render(_ value: CacheKey) -> String => value.key()

fn main()
  uses Console

  let order = Order(code: "A42", region: "west")
  let cached = order as CacheKey
  do print(order.key())
  do print(render(cached))
  do print((order as PartitionKey).key())
  do print(render(choose(false, order)))
  do print(choose(true, order).key())
"#,
        "ordinary\nA42\nwest\nhello\nA42\n",
    );
}

#[test]
fn mutating_interface_views_commit_on_success_and_keep_value_semantics() {
    all_targets(
        r#"interface Counter
  fn value() -> Int
  fn add!(by: Int) -> Int
    fails Overflow

type Total
  mut amount: Int

extend Total as Counter
  fn value() -> Int => @amount

  fn add!(by: Int) -> Int
    fails Overflow

    @amount = try (@amount + by)
    @amount

fn main()
  fails Overflow
  uses Console

  let original = Total(amount: 41)
  mut count = original as Counter
  let saved = count
  do print(try count.add!(by: 1))
  match count.add!(by: Int.max)
    Ok(n) -> do print(n)
    Err(_) -> do print(count.value())
  do print(saved.value())
  do print(original.amount)
"#,
        "42\n42\n41\n41\n",
    );
}

#[test]
fn constrained_calls_keep_the_declared_view_and_use_static_factories() {
    all_targets(
        r#"interface Printable
  fn text() -> String

interface type Make
  fn make(_ text: String) -> Self

type Item
  label: String

extend Item
  fn text() -> String => "ordinary"

extend Item as Printable
  fn text() -> String => @label

extend type Item as Make
  fn make(_ text: String) -> Self => Item(label: text)

fn create[T: Make](_ name: String) -> T => T.make(name)
fn show[T: Printable](_ value: T) -> String => value.text()
fn nested[U: Printable](_ first: U) -> String => show(first)

fn main()
  uses Console

  let item = create[Item]("ok")
  do print(show(item))
  do print(nested(item))
  do print(item.text())
  do print(show[Item](create("nested")))
"#,
        "ok\nok\nordinary\nnested\n",
    );
}

#[test]
fn narrowed_implementations_adapt_to_both_static_and_dynamic_failure_contracts() {
    all_targets(
        r#"interface Read
  fn load() -> Int
    fails Bounds, Overflow

type Fixed
  value: Int

extend Fixed as Read
  fn load() -> Int => @value

type Computed
  value: Int

extend Computed as Read
  fn load() -> Int
    fails Overflow

    try (@value + 1)

fn read[T: Read](_ value: T) -> Int
  fails Bounds, Overflow

  try value.load()

fn main()
  fails Bounds, Overflow
  uses Console

  let item = Fixed(value: 5)
  do print(try read(item))
  do print(try (item as Read).load())
  do print(try read(Computed(value: 6)))
  match read(Computed(value: Int.max))
    Ok(n) -> do print(n)
    Err(Overflow) -> do print("overflow")
    Err(Bounds) -> do print("wrong")
"#,
        "5\n5\n7\noverflow\n",
    );
}

#[test]
fn collection_items_and_factory_errors_follow_the_selected_implementation() {
    all_targets(
        r#"interface Collection
  alias Item

  fn first() -> Option[Item]

type Names
  name: String

extend Names as Collection
  alias Item = String

  fn first() -> Option[Item] => Some(@name)

fn pick[C: Collection](_ values: C) -> Option[C.Item] => values.first()

interface type Parser
  errors Error

  fn parse(_ text: String) -> Self
    fails Error

type ParseError
  Empty
  Unknown

type Color
  name: String

extend type Color as Parser
  errors Error = ParseError

  fn parse(_ text: String) -> Self
    fails Error

    if text == ""
      fail Empty
    Color(name: text)

fn parse_value[T: Parser](_ text: String) -> T
  fails T.Error

  try T.parse(text)

fn main()
  fails ParseError
  uses Console

  let color = try parse_value[Color]("blue")
  match pick(Names(name: color.name))
    Some(v) -> do print(v)
    None -> do print("missing")
  match parse_value[Color]("")
    Ok(value) -> do print(value.name)
    Err(Empty) -> do print("empty")
    Err(Unknown) -> do print("unknown")
"#,
        "blue\nempty\n",
    );
}

#[test]
fn payment_view_separates_requirements_and_static_implementations() {
    all_targets(
        r#"interface Payment
  within Network

  fn name() -> String
  fn charge(amount: Int) -> Int
    uses Payment

type Wallet
  label: String

extend Wallet as Payment
  fn name() -> String => @label
  fn charge(amount: Int) -> Int
    uses Network

    do process(amount)

fn process(_ value: Int) -> Int
  uses Network

  value

fn checkout(_ account: Payment) -> Int
  uses Payment

  do account.charge(amount: 7)

fn generic[T: Payment](_ account: T) -> Int
  uses Payment

  do account.charge(amount: 8)

fn main()
  uses Payment, Console

  let account = Wallet(label: "trial") as Payment
  do print(account.name())
  do print(do checkout(account))
  do print(do generic(Wallet(label: "cash")))
"#,
        "trial\n7\n8\n",
    );
}

#[test]
fn bounded_associated_effects_specialize_empty_and_concrete_requirements() {
    all_targets(
        r#"interface Source
  effects Access within Console, Network

  fn read() -> Int
    uses Access

type Local
  value: Int

extend Local as Source
  effects Access = ()

  fn read() -> Int => @value

type Remote
  value: Int

extend Remote as Source
  effects Access = Console

  fn read() -> Int
    uses Access

    do print("external")
    @value

fn fetch[S: Source](_ source: S) -> Int
  uses S.Access

  do source.read()

fn nested[T: Source](_ source: T) -> Int
  uses T.Access

  do fetch(source)

fn pure() -> Int => nested(Local(value: 7))

fn main()
  uses Console

  do print(pure())
  do print(do nested(Remote(value: 8)))
"#,
        "7\nexternal\n8\n",
    );
}

#[test]
fn checked_reservation_repeated_rows_and_exclusive_match_payloads() {
    all_targets(
        include_str!("fixtures/dynamic_storage.panda"),
        "ok\nok\nok\nnew\nok\nok\n0\n1\n0\n-1\n0\n255\n-1\n-1\n0\n",
    );
}

#[test]
fn an_index_can_mutate_the_array_after_the_receiver_is_evaluated() {
    all_targets(include_str!("fixtures/index_order.panda"), "7\n99\n11\n");
}

#[test]
fn borrowed_view_arguments_survive_forwarding_and_unrelated_mutation() {
    all_targets(
        r#"fn pair(_ source: View[String], mut _ out: Array[String])
  fails Bounds

  out.append!(try source.get(0).require(Bounds))
  out.append!(try source.get(1).require(Bounds))

fn forward(_ input: View[String], mut _ out: Array[String])
  fails Bounds

  let nested = try input.view(1..3)
  try pair(nested, mut out)

fn head(_ input: View[String]) -> String
  fails Bounds

  try input.get(0).require(Bounds)

fn main()
  fails Bounds
  uses Console

  let words = "one two three".words()
  mut out = words
  try forward(words.view(), mut out)
  do print(try head(try out.view(3..5)))
  do print(try head(words.view()))
  do print(out.length())
  do print(words.length())"#,
        "two\none\n5\n3\n",
    );
}
