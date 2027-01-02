use panda_lang::{Code, INPUT_LIMIT, check, compile, execute_with_input, trace};
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    process::Command,
};

#[path = "console/array_sdk.rs"]
mod array_sdk;
#[path = "console/audit.rs"]
mod audit;
#[path = "console/collections_sdk.rs"]
mod collections_sdk;
#[path = "console/fs_sdk.rs"]
mod fs_sdk;
#[path = "console/json_sdk.rs"]
mod json_sdk;
#[path = "console/map_sdk.rs"]
mod map_sdk;
#[path = "console/math_sdk.rs"]
mod math_sdk;
#[path = "console/option_sdk.rs"]
mod option_sdk;
#[path = "console/path_sdk.rs"]
mod path_sdk;
#[path = "console/result_sdk.rs"]
mod result_sdk;
#[path = "console/text_sdk.rs"]
mod text_sdk;
#[path = "console/time_sdk.rs"]
mod time_sdk;

/// One pair of built artifacts serves the entire fixture matrix.
struct Program {
    work: tempfile::TempDir,
    source: PathBuf,
    wasm: PathBuf,
    native: PathBuf,
}

impl Program {
    fn new(text: &str) -> Self {
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("demo.panda");
        fs::write(&source, text).unwrap();
        Self::build(work, source)
    }

    fn build(work: tempfile::TempDir, source: PathBuf) -> Self {
        let wasm = work.path().join("demo.wasm");
        let native = work
            .path()
            .join(format!("demo{}", std::env::consts::EXE_SUFFIX));
        for (target, path) in [("wasm", &wasm), ("native", &native)] {
            let mut build = Command::new(env!("CARGO_BIN_EXE_panda"));
            build.arg("build");
            if source.is_dir() {
                build.arg("--locked");
            }
            let out = build
                .arg(&source)
                .args(["--target", target, "-o"])
                .arg(path)
                .output()
                .unwrap();
            assert!(out.status.success(), "{target}: {out:?}");
        }
        Self {
            work,
            source,
            wasm,
            native,
        }
    }

    fn verify(&self, input: &[u8], expected: &str, error: Option<&str>) {
        if let Some(root) = std::env::var_os("PANDA_SDK_FIXTURES") {
            audit::capture(&root, self, input, expected, error);
        }
        let file = self.work.path().join("input");
        fs::write(&file, input).unwrap();
        let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
        embedded.arg("run").arg(&self.source);
        if self.source.is_dir() {
            embedded.arg("--locked");
        }
        let mut node = Command::new("node");
        node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
            .arg(&self.wasm);
        for mut command in [embedded, node, Command::new(&self.native)] {
            let out = command
                .stdin(fs::File::open(&file).unwrap())
                .output()
                .unwrap();
            assert_eq!(out.status.success(), error.is_none(), "{command:?} {out:?}");
            assert_eq!(out.stdout, expected.as_bytes(), "{command:?}");
            match error {
                Some(message) => assert!(
                    String::from_utf8_lossy(&out.stderr).contains(message),
                    "{command:?} {out:?}"
                ),
                None => assert!(out.stderr.is_empty(), "{command:?} {out:?}"),
            }
        }
    }
}

#[test]
fn interface_aliases_share_dispatch_bounds_and_associated_types() {
    let source = r#"alias Face = Title
alias Title = Label
interface Label
  fn label() -> String
interface type Factory
  fn make(value: String) -> Self
alias Build = Factory
interface Source
  alias Item
  fn read() -> Item
alias Reader = Source

type Book
  name: String
extend Book as Face
  fn label() -> String => @name
extend type Book as Build
  fn make(value: String) -> Self => Book(name: value)
extend Book as Reader
  alias Item = String
  fn read() -> Item => @name

fn create[T: Build]() -> T => T.make("Panda")
fn show[T: Title](item: T) -> String => item.label()
fn read[T: Reader](source: T) -> T.Item => source.read()

fn main()
  uses Console

  let book = create[Book]()
  let face: Face = book as Title
  do print(face.label())
  do print((book as Label).label())
  do print(show(book))
  do print(read(book))
"#;
    Program::new(source).verify(b"", "Panda\nPanda\nPanda\nPanda\n", None);
}

#[test]
fn instance_fields_coexist_with_type_methods_and_explicit_interface_views() {
    let source = r#"interface Counter
  fn count() -> Int
type Meter
  count: Int
extend type Meter
  fn count() -> Int => 3
extend Meter as Counter
  fn count() -> Int => 8
type Other
  n: Int
extend Other
  fn count() -> Int => @n
fn main()
  uses Console

  let meter = Meter(count: 7)
  do print(meter.count)
  do print(Meter.count())
  do print((meter as Counter).count())
  do print(Other(n: 9).count())
"#;
    Program::new(source).verify(b"", "7\n3\n8\n9\n", None);
}

#[test]
fn read_only_calls_keep_snapshots_across_mutating_and_failing_operands() {
    Program::new(include_str!("fixtures/shared_inputs.panda")).verify(
        b"",
        "23\n90\n1\n2\n7\n7\n10\n",
        None,
    );
}

#[test]
fn sparse_map_keys_keep_insertion_order_on_all_hosts() {
    let program = Program::new(include_str!("fixtures/key_spacing.panda"));
    let expected: i64 = (0..4096).map(|i| i * (4096 - i)).sum();
    for step in [4096i64, (1 << 32) + 1, -(1 << 51)] {
        program.verify(step.to_string().as_bytes(), &format!("{expected}\n"), None);
    }
    // Replacing a single key 4,095 times retains its original iteration position.
    program.verify(b"0", &format!("{}\n", 4095 * 4096), None);
}

#[test]
fn word_loops_hold_their_input_and_keep_captured_words_on_every_exit() {
    let source = include_str!("fixtures/word_cursor.panda");
    let program = Program::new(source);
    for (input, expected) in [
        ("", "-\n0\n\n"),
        ("  \t", "-\n0\n  \t\n"),
        ("skip  skip ", "-\n0\nreplaced\n"),
        ("stop x", "stop\n1\nreplaced\n"),
        ("skip 🐼\u{3000}ab stop tail", "🐼\n1\nreplaced\n🐼\nab\n"),
        (
            "e\u{301}\u{a0}mañana",
            "e\u{301}\n0\nreplaced\ne\u{301}\nmañana\n",
        ),
    ] {
        program.verify(input.as_bytes(), expected, None);
        for last_use in [true, false] {
            let mut output = vec![];
            let trace = trace(source, "cursor.panda", last_use)
                .unwrap()
                .execute_with_input(input.as_bytes(), &mut output)
                .unwrap();
            assert_eq!(output, expected.as_bytes());
            assert_eq!(trace["memory"]["liveBlocks"], 0);
            assert_eq!(trace["memory"]["liveBytes"], 0);
        }
    }
}

#[test]
fn word_and_scalar_scans_preserve_whitespace_boundaries_without_grapheme_tables() {
    let source = r#"fn main()
  fails InputError
  uses Console

  let text = try do read_stdin()
  do print(text.scalars().count())
  for scalar in text.scalars()
    do print(scalar)
  do print(text.words().length())
  let words = text.words()
  do print(words.length())
  for word in words
    do print(word)"#;
    let program = Program::new(source);
    let cluster = compile(&source.replace(".scalars()", ".graphemes()")).unwrap();
    assert!(cluster.len() > fs::metadata(&program.wasm).unwrap().len() as usize);
    let mut input = String::new();
    for separator in char::MIN..=char::MAX {
        if separator.is_whitespace() {
            input.extend([
                char::from_u32(separator as u32 - 1).unwrap(),
                separator,
                separator,
                char::from_u32(separator as u32 + 1).unwrap(),
                '🐼',
            ]);
        }
    }
    input.push_str("\u{1f}\u{180e}e\u{301}\u{200b}\u{301f}\u{3020}\u{feff}\u{10ffff}");
    for sample in ["", "\t\u{a0}\n", &input] {
        use std::fmt::Write;
        let mut expected = format!("{}\n", sample.chars().count());
        for c in sample.chars() {
            writeln!(expected, "{c}").unwrap();
        }
        writeln!(expected, "{}", sample.split_whitespace().count()).unwrap();
        writeln!(expected, "{}", sample.split_whitespace().count()).unwrap();
        for word in sample.split_whitespace() {
            writeln!(expected, "{word}").unwrap();
        }
        program.verify(sample.as_bytes(), &expected, None);
    }
}

#[test]
fn log_checker_acceptance_matrix() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/0.5/log_check");
    let program = Program::build(tempfile::tempdir().unwrap(), package);
    for (input, expected) in [
        ("INFO 熊猫🐼".as_bytes(), "正常\n"),
        ("前缀 ERROR 后缀".as_bytes(), "发现错误\n"),
        (b"error", "正常\n"),
        (b"", "正常\n"),
        (b"\0ERROR", "发现错误\n"),
        (b"\xff", "输入错误\n"),
        (b"ERROR\xc3", "输入错误\n"),
    ] {
        program.verify(input, expected, None);
    }
}

#[test]
fn dynamic_text_survives_partial_mutation_and_early_failure() {
    let source = r#"fn update(mut saved: String)
  fails InputError
  uses Console

  saved = try do read_stdin()
  fail InputError

fn main()
  uses Console

  mut saved = "initial"
  match do update(mut saved)
    Ok(_) -> do print("wrong")
    Err(_) -> do print(saved)"#;
    let program = Program::new(source);
    for input in ["replacement".as_bytes(), b"\xff"] {
        program.verify(input, "initial\n", None);
        for optimize in [false, true] {
            let report = trace(source, "rollback.panda", optimize)
                .unwrap()
                .execute_with_input(input, io::sink())
                .unwrap();
            assert_eq!(report["memory"]["liveBlocks"], 0);
        }
    }
}

#[test]
fn explicit_entry_runs_once_and_reports_only_an_escaping_failure() {
    let program = Program::new(
        r#"fn main()
  fails InputError
  uses Console

  let text = try do read_stdin()
  do print(text)"#,
    );
    program.verify("🐼".as_bytes(), "🐼\n", None);
    program.verify(&[0xff], "", Some("main failed: InputError"));
    let program = Program::new(
        r#"type ExitError
  Rejected
  Expired

fn main()
  fails ExitError
  uses Console

  do print("started")
  fail Expired"#,
    );
    program.verify(&[], "started\n", Some("main failed: Expired"));
}

#[test]
fn stdin_preserves_utf8_nul_and_snapshots() {
    let program = Program::new(
        r#"fn replace(mut text: String)
  text = "new"

fn main()
  uses Console

  match do read_stdin()
    Ok(line) ->
      mut copy = line
      replace(mut copy)
      do print(copy)
      do print(line)
      match do read_stdin()
        Ok(rest) -> do print(rest)
        Err(_) -> do print(-1)
    Err(_) -> do print("invalid")"#,
    );
    for text in ["", "\u{feff}🐼\0#\r\n", "e\u{301}"] {
        program.verify(text.as_bytes(), &format!("new\n{text}\n\n"), None);
    }
    program.verify(&[0x61, 0xff], "invalid\n", None);
    let text = format!("{}😀", "a".repeat(65535));
    program.verify(text.as_bytes(), &format!("new\n{text}\n\n"), None);
}

const READ: &str = "fn main()
  uses Console

  match do read_stdin()
    Ok(_) -> do print(1)
    Err(_) -> do print(0)";

#[test]
fn bounded_input_accepts_exactly_the_limit() {
    let program = Program::new(READ);
    let bytes = vec![b'x'; INPUT_LIMIT + 1];
    program.verify(&bytes[..INPUT_LIMIT], "1\n", None);
    program.verify(&bytes, "0\n", None);
    let data = [bytes.as_slice(), b"untouched"].concat();
    let mut remaining = data.as_slice();
    execute_with_input(&compile(READ).unwrap(), &mut remaining, io::sink()).unwrap();
    assert_eq!(remaining, b"untouched");
}

#[test]
fn reader_failures_are_values_and_profiling_observes_cleanup() {
    struct Denied;
    impl Read for Denied {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
    let mut output = vec![];
    execute_with_input(&compile(READ).unwrap(), Denied, &mut output).unwrap();
    assert_eq!(output, b"0\n");
    let report = trace(READ, "read.panda", true)
        .unwrap()
        .execute_with_input("🐼".as_bytes(), io::sink())
        .unwrap();
    assert_eq!(report["memory"]["allocations"], 1);
    assert_eq!(report["memory"]["liveBlocks"], 0);
    assert_eq!(report["memory"]["liveBytes"], 0);
}

#[test]
fn stdin_requires_an_explicit_effect_and_failure_decision() {
    for (body, code) in [
        ("fn f()\n  do read_stdin()", Code::EFFECT),
        ("fn f()\n  uses Console\n  read_stdin()", Code::MARKER),
        ("fn f()\n  uses Console\n  do read_stdin()", Code::UNHANDLED),
        (
            "fn f() -> String\n  uses Console\n  try do read_stdin()",
            Code::PROPAGATION,
        ),
    ] {
        assert_eq!(check(body).unwrap_err().code, code);
    }
}

#[test]
fn word_count_agrees_across_runners() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/0.7/word_count");
    let program = Program::build(tempfile::tempdir().unwrap(), package);
    for (input, output) in [
        ("", "0\n"),
        (" \t\n\u{2003}", "0\n"),
        ("red blue red", "2\nred\n2\nblue\n1\n"),
        (
            "熊猫　🐼\n熊猫\tcafé\u{a0}cafe\u{301}",
            "4\n熊猫\n2\n🐼\n1\ncafé\n1\ncafe\u{301}\n1\n",
        ),
        ("a, A a a,", "3\na,\n2\nA\n1\na\n1\n"),
    ] {
        program.verify(input.as_bytes(), output, None);
    }
    program.verify(&[0xff], "", Some("main failed: InputError"));
}

#[test]
fn calculator_checks_every_operand_operation_and_exit_on_each_host() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/0.7/calculator");
    let program = Program::build(tempfile::tempdir().unwrap(), package);
    for (input, output) in [
        ("+3 + -4", "-1\n"),
        ("2 - -3", "5\n"),
        ("123 * 456", "56088\n"),
        ("6 / -2", "-3\n"),
        ("-5 // 2", "-3\n"),
        ("5 // -2", "-3\n"),
        ("5 % -2", "-1\n"),
        ("-9223372036854775808 % -1", "0\n"),
        ("  5　decimal\t2\n", "2.5\n"),
        ("1 round2 8", "0.12\n"),
        ("3 round2 8", "0.38\n"),
        ("-1 round2 3", "-0.33\n"),
        ("-9223372036854775808 decimal -1", "9223372036854775808\n"),
    ] {
        program.verify(input.as_bytes(), output, None);
    }
    for (input, error) in [
        ("", "ExpectedExpression"),
        ("1+2", "ExpectedExpression"),
        ("1 + 2 3", "ExpectedExpression"),
        ("1 ^ 2", "UnknownOperator"),
        ("🐼 / 2", "InvalidInteger"),
        ("1 + -", "InvalidInteger"),
    ] {
        program.verify(
            input.as_bytes(),
            "",
            Some(&format!("main failed: calculator.ExpressionError.{error}")),
        );
    }
    for (input, error) in [
        ("5 / 2", "InexactDivision"),
        ("1 decimal 3", "InexactDivision"),
        ("5 / 0", "DivisionByZero"),
        ("1 round2 0", "DivisionByZero"),
        ("-9223372036854775808 // -1", "Overflow"),
        ("9223372036854775807 + 1", "Overflow"),
        ("9223372036854775808 - 1", "Overflow"),
        ("-9223372036854775809 * 0", "Overflow"),
    ] {
        program.verify(input.as_bytes(), "", Some(&format!("main failed: {error}")));
    }
    program.verify(&[0xff], "", Some("main failed: InputError"));
}

impl Program {
    fn granted(&self, args: &[&str], expected: &str, error: Option<&str>) {
        self.with_grants(args, i32::from(error.is_some()), expected, error);
    }

    fn grant_commands(&self) -> [Command; 3] {
        let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
        embedded.arg("run").arg(&self.source);
        let mut node = Command::new("node");
        node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
            .arg(&self.wasm);
        [embedded, node, Command::new(&self.native)]
    }

    fn with_grants(&self, args: &[&str], status: i32, expected: &str, error: Option<&str>) {
        for mut command in self.grant_commands() {
            let out = command
                .current_dir(self.work.path())
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(status), "{command:?} {out:?}");
            assert_eq!(out.stdout, expected.as_bytes(), "{command:?}");
            if let Some(e) = error {
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains(e),
                    "{command:?} {out:?}"
                );
                assert!(!String::from_utf8_lossy(&out.stderr).contains("secret"));
            } else {
                assert!(out.stderr.is_empty(), "{command:?} {out:?}")
            }
        }
    }
}

#[test]
fn repeated_read_grants_are_exact_for_reads_metadata_and_program_arguments() {
    let program = Program::new(
        r#"use std.fs

fn main()
  fails fs.FileError
  uses FileSystem.Read, Console

  let orders = try do fs.read("orders.txt")
  let size = try do fs.size("价格.txt")
  let prices = try do fs.read("价格.txt")
  do print(orders)
  do print(size)
  do print(prices)
"#,
    );
    for (name, value) in [("orders.txt", "A"), ("价格.txt", "🐼"), ("other", "secret")] {
        fs::write(program.work.path().join(name), value).unwrap();
    }
    let read = "--allow-read";
    for grants in [
        [read, "orders.txt", read, "价格.txt"],
        [read, "价格.txt", read, "orders.txt"],
    ] {
        program.granted(&grants, "A\n4\n🐼\n", None);
    }
    for args in [
        &[read, "orders.txt", read, "./价格.txt"][..],
        &[read, "other", read, "价格.txt"],
        &[read, "orders.txt", "--", read, "价格.txt"],
        &[read, "orders.txt"],
    ] {
        program.granted(args, "", Some("main failed: std.fs.FileError"));
    }
    for args in [
        &[read, "orders.txt", read, "orders.txt"][..],
        &[read, "orders.txt", read],
        &[read, "orders.txt", read, "--"],
    ] {
        program.with_grants(args, 2, "", Some("Usage:"));
    }
}

#[test]
fn explicit_file_and_fake_network_grants_are_scoped_to_one_execution() {
    let source = r#"use std.fs
use std.net

fn main()
  fails fs.FileError, net.NetworkError
  uses FileSystem.Read, Network, Console

  let text = try do fs.read("config.json")
  do print(text)
  do print(try do net.request(text))
"#;
    let program = Program::new(source);
    let file = program.work.path().join("config.json");
    fs::write(&file, "🐼\0熊猫").unwrap();
    fs::write(program.work.path().join("other"), "secret").unwrap();
    let denied = Some("main failed: std.fs.FileError");
    program.granted(&[], "", denied);
    program.granted(&["--allow-read", "other"], "", denied);
    program.granted(&["--allow-read", "./config.json"], "", denied);
    program.granted(
        &["--allow-read", "config.json"],
        "🐼\0熊猫\n",
        Some("main failed: std.net.NetworkError"),
    );
    let grants = ["--allow-read", "config.json", "--mock-network", "receipt"];
    program.granted(&grants, "🐼\0熊猫\nreceipt\n", None);
    program.granted(&[], "", denied);
    fs::write(&file, [255]).unwrap();
    program.granted(&grants, "", denied);
    fs::write(&file, vec![b'x'; INPUT_LIMIT + 1]).unwrap();
    program.granted(&grants, "", denied);
    fs::remove_file(&file).unwrap();
    program.granted(&grants, "", denied);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("other", &file).unwrap();
        program.granted(&grants, "", denied);
        fs::remove_file(&file).unwrap();
    }
    fs::create_dir(&file).unwrap();
    program.granted(&grants, "", denied);
    assert_eq!(
        check(&source.replace("FileSystem.Read, ", ""))
            .unwrap_err()
            .code,
        Code::EFFECT
    );
    assert!(check(&source.replace("use std.net\n", "")).is_err());
    assert_eq!(
        check(&source.replace("try do fs.read", "try fs.read"))
            .unwrap_err()
            .code,
        Code::MARKER
    );
    assert_eq!(
        check(&source.replace("\n\n  let text", "\n  forbids HeapAlloc\n\n  let text"))
            .unwrap_err()
            .code,
        Code::ALLOCATION
    );
}

#[test]
fn mock_payment_never_grants_ambient_network_access() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/0.8/mock_payment");
    let program = Program::build(tempfile::tempdir().unwrap(), root);
    program.granted(&[], "", Some("main failed: std.net.NetworkError"));
    program.granted(&["--mock-network", "paid"], "paid\n", None);
    let source = include_str!("../examples/0.8/mock_payment/src/main.panda")
        .replace("pub ", "")
        .replace("payment.charge(order)", "net.request(order)");
    let e = check(&source).unwrap_err();
    assert_eq!(e.code, Code::EFFECT);
    assert_eq!(
        e.json("main.panda")["missingEffects"],
        serde_json::json!(["Network"])
    );
}

const JSON_CONFIG: &str = r#"use std.json

type Config
  pub init
  pub host: String
  pub port: Int = 8080

extend Config as json.Encodable
  derive

extend type Config as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let config = try json.decode[Config](try do read_stdin())
  do print(try json.encode(config))
"#;

#[test]
fn derived_json_preserves_exact_integers_and_distinguishes_absence() {
    let program = Program::new(JSON_CONFIG);
    for (wire, expected) in [
        (r#"{"host":"local"}"#, r#"{"host":"local","port":8080}"#),
        (
            r#"{"port":9000,"host":"local"}"#,
            r#"{"host":"local","port":9000}"#,
        ),
        (
            r#"{"host":"a","port":9007199254740993}"#,
            r#"{"host":"a","port":9007199254740993}"#,
        ),
        (
            r#"{"host":"a","port":9223372036854775807}"#,
            r#"{"host":"a","port":9223372036854775807}"#,
        ),
        (
            r#"{"host":"a","port":-9223372036854775808}"#,
            r#"{"host":"a","port":-9223372036854775808}"#,
        ),
        (
            r#"{"host":"\ud83d\udc3c\u0000e\u0301\n\"\\","port":1.25e2}"#,
            r#"{"host":"🐼\u0000é\n\"\\","port":125}"#,
        ),
    ] {
        program.verify(wire.as_bytes(), &format!("{expected}\n"), None);
    }
    for (wire, path) in [
        ("{}", "$.host"),
        (r#"{"host":null}"#, "$.host"),
        (r#"{"host":"a","host":"b"}"#, "$.host"),
        (r#"{"host":"a","h\u006fst":"b"}"#, "$.host"),
        (r#"{"host":"a","extra":1}"#, "$.extra"),
        (r#"{"host":"a","port":null}"#, "$.port"),
        (r#"{"host":"a","port":9223372036854775808}"#, "$.port"),
        (r#"{"host":"a","port":1.2}"#, "$.port"),
        (r#"{"host":"a","port":"8080"}"#, "$.port"),
        (r#"{"host":"\udead"}"#, "$.host"),
        (r#"{"host":"a","port":01}"#, "$.port"),
        ("[]", "$"),
        ("null", "$"),
        ("", "$"),
        (r#"{"host":"a",}"#, "$"),
        (r#"{"host":"a"}{}"#, "$"),
    ] {
        program.verify(
            wire.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at {path}")),
        );
    }
}

#[test]
fn json_nested_derived_arrays_keep_defaults_exact_values_and_error_precedence() {
    let source = r#"use std.json

type Quote
  pub init
  pub symbol: String = "Z"
  pub units: Int = -2
  pub price: Decimal = 0.125d
  pub ratio: Float = 0.5
  pub active: Bool = true
  pub points: Array[Int] = [1, 2]

type Batch
  pub init
  pub quotes: Array[Option[Quote]]
  pub note: Option[String]

extend Quote as json.Encodable
  derive

extend type Quote as json.Decodable
  derive

extend Batch as json.Encodable
  derive

extend type Batch as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let batches = try json.decode[Array[Batch]](try do read_stdin())
  do print(try json.encode(batches))
"#;
    let module = check(source).unwrap();
    let native = panda_lang::native::emit(&module).unwrap();
    for name in ["Quote", "Batch"] {
        let id = module.records.iter().position(|r| r.name == name).unwrap();
        for direction in ["Encode", "Decode"] {
            assert!(native.contains(&format!("impl Wire{direction} for super::R{id} ")));
        }
    }
    let program = Program::new(source);
    program.verify(
        br#"[{"quotes":[{}]}]"#,
        concat!(r#"[{"quotes":[{"symbol":"Z","units":-2,"price":0.125,"ratio":0.5,"active":true,"points":[1,2]}],"note":null}]"#, "\n"),
        None,
    );
    program.verify(
        br#"[{"quotes":[{"units":0e2147483648,"price":-0.0E-2147483649,"ratio":-0e2147483648}]}]"#,
        concat!(r#"[{"quotes":[{"symbol":"Z","units":0,"price":0,"ratio":-0,"active":true,"points":[1,2]}],"note":null}]"#, "\n"),
        None,
    );
    let wire = r#"[{"quotes":[null,{"symbol":"🐼\n\u0000","units":-9223372036854775808,"price":1234567890123456789.125,"ratio":0.5,"active":true,"points":[]}],"note":null}]"#;
    let expected = format!("{wire}\n");
    for input in [
        wire.to_owned(),
        wire.replace("-9223372036854775808", "-92233720368547758080e-1")
            .replace("🐼", r#"\ud83d\udc3c"#)
            .replace(r#""quotes""#, r#""qu\u006ftes""#),
        wire.replace(r#""quotes":"#, r#""note":null, "quotes" : "#)
            .replace(r#"],"note":null"#, "]"),
        wire.replace(r#","note":null"#, ""),
        wire.replace(r#","active":true"#, "")
            .replace(r#","note":null"#, ""),
    ] {
        program.verify(input.as_bytes(), &expected, None);
    }
    let present = wire.replace(r#""note":null"#, r#""note":"ready""#);
    program.verify(present.as_bytes(), &format!("{present}\n"), None);
    for (input, path) in [
        (wire.replace("0.5", "1e1000"), "$[0].quotes[1].ratio"),
        (
            wire.replace("1234567890123456789.125", "1e-35"),
            "$[0].quotes[1].price",
        ),
        (
            wire.replace("1234567890123456789.125", "1e34"),
            "$[0].quotes[1].price",
        ),
        (wire.replace("true", "0"), "$[0].quotes[1].active"),
        (wire.replace(r#""note":null"#, ""), "$[0]"),
        (
            wire.replace("true", r#"true,"extra":1"#),
            "$[0].quotes[1].extra",
        ),
        (
            wire.replace("true", r#"true,"activ\u0065":true"#),
            "$[0].quotes[1].active",
        ),
        // Whole-document syntax takes precedence over earlier field type errors.
        (
            wire.replace("true", "0")
                .replace(r#""note":null"#, r#""note":"\ud800""#),
            "$[0].note",
        ),
        (format!("{wire} false"), "$"),
    ] {
        program.verify(
            input.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at {path}")),
        );
    }
}

#[test]
fn json_recursive_arrays_count_depth_from_the_document_root() {
    let program = Program::new(
        r#"use std.json

type Tree
  pub init
  pub nodes: Array[Tree]

extend Tree as json.Encodable
  derive

extend type Tree as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let input = try do read_stdin()
  let rows = try json.decode[Array[Tree]](input)
  do print(try json.encode(rows))
"#,
    );
    let tree = |levels| {
        format!(
            "{}[]{}",
            r#"[{"nodes":"#.repeat(levels),
            "}]".repeat(levels)
        )
    };
    // Each record and child array adds two steps. The outer array is depth zero.
    let exact = tree(32);
    program.verify(exact.as_bytes(), &format!("{exact}\n"), None);
    let path = format!(
        "main failed: std.json.DecodeError at ${}[0]",
        "[0].nodes".repeat(32)
    );
    program.verify(tree(33).as_bytes(), "", Some(&path));
}

#[test]
fn json_map_streams_preserve_key_identity_order_updates_and_snapshots() {
    let source = r#"use std.json

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  mut rows = try json.decode[Map[String, Int]](try do read_stdin())
  let saved = rows
  match rows.get("k0")
    Some(n) -> do print(n)
    None -> do print(0)
  rows.set!("k0", 77)
  rows.set!("new", 88)
  do print(try json.encode(saved))
  do print(try json.encode(rows))
"#;
    let module = check(source).unwrap();
    let code = panda_lang::native::emit(&module).unwrap();
    let id = module
        .records
        .iter()
        .position(|r| r.name == "Map[String, Int]")
        .unwrap();
    for direction in ["Decode", "Encode"] {
        assert!(code.contains(&format!("impl Wire{direction} for super::R{id} ")));
    }
    let program = Program::new(source);
    program.verify(b"{}", "0\n{}\n{\"k0\":77,\"new\":88}\n", None);
    let mut fields = (1..260)
        .rev()
        .map(|i| format!("\"k{i}\":{i}"))
        .collect::<Vec<_>>();
    fields.push(r#""\u006b0":-9223372036854775808"#.into());
    fields.push(r#""🐼.\n\"":2"#.into());
    let wire = format!("{{ {} }}", fields.join(", "));
    let saved = format!("{{{}}}", fields.join(",").replace(r#"\u006b0"#, "k0"));
    let updated = saved
        .replace("-9223372036854775808", "77")
        .replace('}', ",\"new\":88}");
    program.verify(
        wire.as_bytes(),
        &format!("{}\n{saved}\n{updated}\n", i64::MIN),
        None,
    );
    for (bad, path) in [
        (r#"{"k0":1,"\u006b0":2}"#, "$.k0"),
        (r#"{"bad.key":false}"#, r#"$["bad.key"]"#),
        (r#"{"n":9223372036854775808}"#, "$.n"),
        (r#"{"n":false,"k":1,"k":2}"#, "$.k"),
    ] {
        program.verify(
            bad.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at {path}")),
        );
    }
}

#[test]
fn json_nested_manual_codecs_are_respected_per_direction() {
    let source = r#"use std.json

type Incoming
  pub init
  pub value: Int

extend type Incoming as json.Decodable
  fn decode(text wire: String) -> Self
    fails json.DecodeError

    Incoming(value: try json.decode[Int](wire))

extend Incoming as json.Encodable
  derive

type Outgoing
  pub init
  pub value: Int

extend type Outgoing as json.Decodable
  derive

extend Outgoing as json.Encodable
  fn encode() -> String
    fails json.EncodeError

    try json.encode(@value)

type Packet
  pub init
  pub input: Incoming
  pub output: Outgoing

extend type Packet as json.Decodable
  derive

extend Packet as json.Encodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let packets = try json.decode[Array[Packet]](try do read_stdin())
  do print(try json.encode(packets))
"#;
    let module = check(source).unwrap();
    let native = panda_lang::native::emit(&module).unwrap();
    let grouped = source.replace("Array[Packet]", "Map[String, Packet]");
    let grouped_module = check(&grouped).unwrap();
    let map = grouped_module
        .records
        .iter()
        .position(|r| r.name == "Map[String, Packet]")
        .unwrap();
    let grouped_code = panda_lang::native::emit(&grouped_module).unwrap();
    for direction in ["Decode", "Encode"] {
        assert!(!grouped_code.contains(&format!("impl Wire{direction} for super::R{map} ")));
    }
    Program::new(&grouped).verify(
        br#"{"x":{"input":8,"output":{"value":10}}}"#,
        "{\"x\":{\"input\":{\"value\":8},\"output\":10}}\n",
        None,
    );
    for (name, encode, decode) in [
        ("Incoming", true, false),
        ("Outgoing", false, true),
        ("Packet", false, false),
    ] {
        let id = module.records.iter().position(|r| r.name == name).unwrap();
        assert_eq!(
            native.contains(&format!("impl WireEncode for super::R{id} ")),
            encode,
            "{name}"
        );
        assert_eq!(
            native.contains(&format!("impl WireDecode for super::R{id} ")),
            decode,
            "{name}"
        );
    }
    let program = Program::new(source);
    program.verify(
        br#"[{"input":7,"output":{"value":9}}]"#,
        "[{\"input\":{\"value\":7},\"output\":9}]\n",
        None,
    );
    program.verify(
        br#"[{"input":-0e2147483648,"output":{"value":9007199254740993.0}}]"#,
        "[{\"input\":{\"value\":0},\"output\":9007199254740993}]\n",
        None,
    );
    program.verify(
        br#"[{"input":0.01e-2147483649,"output":{"value":9}}]"#,
        "",
        Some("main failed: std.json.DecodeError at $[0].input"),
    );
    program.verify(
        br#"[{"input":{"value":7},"output":{"value":9}}]"#,
        "",
        Some("main failed: std.json.DecodeError at $[0].input"),
    );
}

#[test]
fn json_nested_wire_validation_and_nullable_fields_keep_exact_paths() {
    let program = Program::new(
        r#"use std.json

fn acceptable?(s: String) => s.contains?("@")
type Email = String where acceptable?(@)
type Port = Int[1..=65535]

type Server
  pub init
  pub email: Email
  pub port: Port

type Settings
  pub init
  pub server: Server
  pub token: Option[String]
  pub cost: Decimal
  pub scale: Float
  pub enabled: Bool = true

extend Server as json.Encodable
  derive

extend type Server as json.Decodable
  derive

extend Settings as json.Encodable
  derive

extend type Settings as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let s = try json.decode[Settings](try do read_stdin())
  do print(try json.encode(s))
"#,
    );
    let input = r#"{"scale":0.5,"server":{"port":444,"email":"a@b"},"cost":12345678901234567890.000000000001}"#;
    let expected = r#"{"server":{"email":"a@b","port":444},"token":null,"cost":12345678901234567890.000000000001,"scale":0.5,"enabled":true}"#;
    program.verify(input.as_bytes(), &format!("{expected}\n"), None);
    program.verify(expected.as_bytes(), &format!("{expected}\n"), None);
    let supplied = expected
        .replace("null", r#""hi🐼""#)
        .replace("true", "false");
    program.verify(supplied.as_bytes(), &format!("{supplied}\n"), None);
    for (source, path) in [
        (input.replace("444", "0"), "$.server.port"),
        (input.replace("a@b", "secret"), "$.server.email"),
        (input.replace("444", "65536"), "$.server.port"),
        (input.replace("444", "null"), "$.server.port"),
        (input.replace("444", "1.00001"), "$.server.port"),
        (expected.replace("null", "2"), "$.token"),
        (expected.replace("true", "null"), "$.enabled"),
        (expected.replace("0.5", "1e9999"), "$.scale"),
        (
            input.replace("12345678901234567890.000000000001", "1e-35"),
            "$.cost",
        ),
        (
            input.replace("a@b\"", "a@b\",\"extra\":2"),
            "$.server.extra",
        ),
    ] {
        program.verify(
            source.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at {path}")),
        );
    }
}

#[test]
fn storing_two_json_failures_preserves_both_paths_and_their_error_class() {
    let (decl, _) = JSON_CONFIG.split_once("fn main").unwrap();
    let source = format!(
        "{decl}{}",
        r#"fn main()
  uses Console

  let first = json.decode[Config]("{}")
  let second = json.decode[Config]("{\"host\":\"a\",\"port\":null}")
  match first
    Ok(_) -> do print("unexpected")
    Err(one) -> do print(one.path())
  match second
    Ok(_) -> do print("unexpected")
    Err(two) -> do print(two.path())
  match first
    Ok(_) -> do print("unexpected")
    Err(json.DecodeError) -> do print("caught")
"#
    );
    Program::new(&source).verify(b"", "$.host\n$.port\ncaught\n", None);
}

#[test]
fn json_codecs_are_independent_explicit_and_manual_bodies_use_the_same_wire() {
    let (decl, _) = JSON_CONFIG.split_once("fn main").unwrap();
    let manual = r#"type Internal
  host: String
  port: Int
  private_state: Int

extend Internal as json.Encodable
  fn encode() -> String
    fails json.EncodeError

    try json.encode(Config(host: @host, port: @port))

extend type Internal as json.Decodable
  fn decode(text: String) -> Self
    fails json.DecodeError

    let value = try json.decode[Config](text)
    Internal(host: value.host, port: value.port, private_state: 7)

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let wire = try do read_stdin()
  let internal = try json.decode[Internal](wire)
  do print(try json.encode(internal))
  do print(try json.encode(try json.decode[Config](wire)))
"#;
    let program = Program::new(&format!("{decl}{manual}"));
    program.verify(
        br#"{"host":"api"}"#,
        "{\"host\":\"api\",\"port\":8080}\n".repeat(2).as_str(),
        None,
    );
    program.verify(
        br#"{"host":"api","port":null}"#,
        "",
        Some("main failed: std.json.DecodeError at $.port"),
    );
    let invalid = r#"use std.json

type Broken
  hidden: Int

extend Broken as json.Encodable
  fn encode() -> String => "not JSON"

fn main()
  fails json.EncodeError
  uses Console

  do print(try json.encode(Broken(hidden: 1)))
"#;
    Program::new(invalid).verify(b"", "", Some("main failed: std.json.EncodeError at $"));
    let encoder = "extend Config as json.Encodable\n  derive\n";
    let decoder = "extend type Config as json.Decodable\n  derive\n";
    check(&decl.replace(decoder, "").replace("  pub init\n", "")).unwrap();
    check(&decl.replace(encoder, "")).unwrap();
    for bad in [
        decl.replace("  pub init\n",""),decl.replace("pub init","pkg init"),
        decl.replace("pub host","host"), decl.replace("pub port","pkg port"),
        decl.replace("pub port","port"),
        decl.replace("pub host: String","pub host: Map[Int, Int]"),
        decl.replace("pub host: String","pub host: Option[Option[Int]]"),
        decl.replace("  derive","  derive(host)"),
        decl.replace("  derive","  derive\n  fn encode() -> String => \"{}\""),
        decl.replace("  derive",""),
        decl.replace("type Config as json","Config as json"),
        format!("{decl}{encoder}"),format!("{decl}{decoder}"),
        format!("{decl}extend Config as json.Encodable\n  fn encode() -> String => \"1\""),
        "type Bad\n  derive\n".to_owned(),
        "interface Encodable\n  fn encode() -> String\ntype Local\n  pub a: Int\nextend Local as Encodable\n  derive".to_owned(),
        JSON_CONFIG.replace(encoder,""),JSON_CONFIG.replace(decoder,""),
        format!("{decl}alias Other = Config\nextend Other as json.Encodable\n  derive"),
        format!("{decl}fn denied(c: Config) -> String\n  fails json.EncodeError\n  forbids HeapAlloc\n\n  try json.encode(c)"),
    ]{assert!(check(&bad).is_err(),"accepted {bad}");}
}

#[test]
fn json_aliases_can_use_the_underlying_implementation_in_a_generic_record() {
    Program::new(include_str!("fixtures/json_alias.panda")).verify(b"", "[{\"id\":42}]\n", None);
}

#[test]
fn json_derivation_rejects_aliases_of_specialized_records() {
    let decl = r#"use std.json

type Page[T]
  pub init
  pub items: Array[T]

alias IntPage = Page[Int]
alias OtherPage = IntPage
alias NestedPage = Page[Array[Int]]
"#;
    for owner in ["IntPage", "OtherPage", "NestedPage"] {
        for (kind, interface) in [("", "Encodable"), ("type ", "Decodable")] {
            let source = format!("{decl}\nextend {kind}{owner} as json.{interface}\n  derive\n");
            let error = check(&source).unwrap_err();
            assert_eq!(error.code, Code::TYPE);
            assert_eq!(error.span.start, source.rfind(owner).unwrap());
            assert_eq!(
                error.json("unit.panda")["related"][0]["location"]["startByte"],
                source.rfind("derive").unwrap()
            );
        }
    }
}

#[test]
fn standard_scalar_codecs_handle_decimal_exponents_and_nonfinite_output() {
    let source = r#"use std.json

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  do print(try json.encode(try json.decode[Int](" 1.25e2 ")))
  do print(try json.encode(try json.decode[String]("\"🐼\"")))
  do print(try json.encode(try json.decode[Decimal]("9.007199254740993e15")))
  do print(try json.encode(try json.decode[Bool]("true")))
  do print(try json.encode(try json.decode[Float]("-0")))
  do print(try json.encode(try json.decode[Array[Float]](try do read_stdin())))
  do print(try json.encode(1.0 / 0.0))
"#;
    // The exponents cancel the long mantissas. The last two tokens are
    // halfway between 1 and its successor and just above that midpoint.
    let zeros = "0".repeat(700_000);
    let half = "1.00000000000000011102230246251565404236316680908203125";
    let tail = "0".repeat(800);
    let input = format!("[1{zeros}e-700000,-0.{zeros}125E+700003,{half}{tail},{half}{tail}1]");
    Program::new(source).verify(
        input.as_bytes(),
        "125\n\"🐼\"\n9007199254740993\ntrue\n-0\n[1,-125,1,1.0000000000000002]\n",
        Some("main failed: std.json.EncodeError at $"),
    );
}

#[test]
fn config_contract_and_grants_work_together_on_all_targets() {
    let pkg = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/0.8/config");
    let program = Program::build(tempfile::tempdir().unwrap(), pkg);
    let file = program.work.path().join("config.json");
    fs::write(&file, include_str!("../examples/0.8/config/config.json")).unwrap();
    let granted = ["--allow-read", "config.json"];
    program.granted(&[], "", Some("main failed: std.fs.FileError"));
    program.granted(
        &granted,
        "{\"host\":\"local\",\"port\":8080,\"enabled\":true}\n",
        None,
    );
    fs::write(&file, r#"{"port":0,"host":"secret"}"#).unwrap();
    program.granted(
        &granted,
        "",
        Some("main failed: std.json.DecodeError at $.port"),
    );
}

#[test]
fn json_derivation_requires_each_nested_direction_and_reports_field_origins() {
    let inner = r#"use std.json

type Inner
  pub value: Int

extend Inner as json.Encodable
  derive

type Outer
  pub init
  pub child: Inner

extend Outer as json.Encodable
  derive
"#;
    check(inner).unwrap();
    let nested = format!("{inner}\nextend type Outer as json.Decodable\n  derive\n");
    let d = check(&nested).unwrap_err();
    assert_eq!(d.code, Code::TYPE);
    assert_eq!(d.span.start, nested.rfind("derive").unwrap());
    assert_eq!(
        d.json("unit.panda")["related"][0]["location"]["startByte"],
        nested.find("child:").unwrap()
    );
    let decode = inner
        .replace("  pub value", "  pub init\n  pub value")
        .replace("extend ", "extend type ")
        .replace("Encodable", "Decodable");
    check(&decode).unwrap();
    let bad = format!("{decode}\nextend Outer as json.Encodable\n  derive\n");
    assert_eq!(check(&bad).unwrap_err().code, Code::TYPE);
}

#[test]
fn derived_decode_uses_folded_defaults_and_checks_inline_domains() {
    let source = JSON_CONFIG
        .replacen("type Config", "const base = 8\ntype Config", 1)
        .replace(
            "pub port: Int = 8080",
            "pub port: Int[1..=65535] = base * 1000 + 80",
        );
    let program = Program::new(&source);
    program.verify(
        br#"{"host":"api"}"#,
        "{\"host\":\"api\",\"port\":8080}\n",
        None,
    );
    program.verify(
        br#"{"host":"api","port":65536}"#,
        "",
        Some("std.json.DecodeError at $.port"),
    );
}

#[test]
fn json_wide_records_keep_nested_join_groups_live() {
    let mut fields = String::new();
    let mut pairs = Vec::new();
    for i in 0..24 {
        let (ty, wire) = match i % 4 {
            0 => ("Bool", "false"),
            1 => ("String", r#""🌍\n\"""#),
            2 => ("Bool", "true"),
            _ => ("Int", "-9007199254740993"),
        };
        fields.push_str(&format!("  pub v{i}: {ty}\n"));
        pairs.push(format!(r#""v{i}":{wire}"#));
    }
    let source = format!(
        r#"use std.json

type Row
  pub init
{fields}
extend Row as json.Encodable
  derive

extend type Row as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let row = try json.decode[Row](try do read_stdin())
  do print(try json.encode([row, row]))
"#
    );
    let wire = format!("{{{}}}", pairs.join(","));
    let expected = format!("[{wire},{wire}]\n");
    Program::new(&source).verify(wire.as_bytes(), &expected, None);
    for last_use in [true, false] {
        let mut output = Vec::new();
        let report = trace(&source, "wide.panda", last_use)
            .unwrap()
            .execute_with_input(wire.as_bytes(), &mut output)
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(output, expected.as_bytes());
    }
}

#[test]
fn json_record_joins_keep_byte_limits_failure_order_and_cleanup() {
    let source = r#"use std.json

type Message
  pub payload: String

extend Message as json.Encodable
  derive

type Rejected
  code: Int

extend Rejected as json.Encodable
  fn encode() -> String
    fails json.EncodeError

    fail json.EncodeError

type Pair
  pub payload: String
  pub rejected: Rejected

extend Pair as json.Encodable
  derive

fn main()
  fails InputError, json.EncodeError
  uses Console

  let input = try do read_stdin()
  match json.encode(Message(payload: input))
    Ok(wire) -> do print(wire.bytes().length())
    Err(problem) -> do print(problem.path())
  match json.encode(Pair(payload: input, rejected: Rejected(code: 1)))
    Ok(_) -> do print("unexpected")
    Err(problem) -> do print(problem.path())
  do print(try json.encode(Message(payload: "ok")))
"#;
    let program = Program::new(source);
    let budget = INPUT_LIMIT - r#"{"payload":""}"#.len();
    let mut input = vec![0; budget / 6];
    input.extend(vec![b'x'; budget % 6]);
    let last = "{\"payload\":\"ok\"}\n";
    program.verify(&input, &format!("{INPUT_LIMIT}\n$.rejected\n{last}"), None);
    input.push(b'x');
    program.verify(&input, &format!("$\n$.rejected\n{last}"), None);
    // Now even the first key and value exceed the wire limit. This
    // subtree must fail before the second field's custom codec runs.
    input.push(b'x');
    program.verify(&input, &format!("$\n$\n{last}"), None);
    for last_use in [true, false] {
        let report = trace(source, "joins.panda", last_use)
            .unwrap()
            .execute_with_input(input.as_slice(), io::sink())
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
    }
}

#[test]
fn json_strings_round_trip_across_word_boundaries_and_reject_raw_controls() {
    let p = Program::new(
        r#"use std.json

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let input = try do read_stdin()
  let rows = try json.decode[Array[String]](input)
  do print(try json.encode(rows))
"#,
    );
    let mut rows = vec!["".to_owned(), "東京 🐼".repeat(2048)];
    for offset in 0..16 {
        let mut value = "a".repeat(offset);
        value.push_str("🍐é\"\\");
        value.extend((0..=31).map(char::from));
        value.push('終');
        rows.push(value);
    }
    let wire = serde_json::to_string(&rows).unwrap();
    let escaped = wire.replace('🐼', r"\ud83d\udc3c");
    let expected = format!("{wire}\n");
    p.verify(wire.as_bytes(), &expected, None);
    p.verify(escaped.as_bytes(), &expected, None);
    for malformed in [
        "[\"ok\",\"1234567\u{001f}text\"]",
        r#"["ok","🐼🐼\ud800!"]"#,
        r#"["ok","123456789012345\q"]"#,
    ] {
        p.verify(
            malformed.as_bytes(),
            "",
            Some("std.json.DecodeError at $[1]"),
        );
    }
}

#[test]
fn json_escape_expansion_checks_the_final_array_delimiters_on_all_hosts() {
    let p = Program::new(
        r#"use std.json

fn main()
  fails InputError, json.EncodeError
  uses Console

  let input = try do read_stdin()
  match json.encode([input])
    Ok(wire) -> do print(wire.bytes().length())
    Err(problem) -> do print(problem.path())
  do print(try json.encode(["again"]))
"#,
    );
    // A zero byte requires six bytes in the wire string. Brackets and
    // quotes account for the remaining four bytes of the 16 MiB limit.
    let mut input = vec![0; (INPUT_LIMIT - 4) / 6];
    assert_eq!(input.len() * 6 + 4, INPUT_LIMIT);
    p.verify(&input, &format!("{INPUT_LIMIT}\n[\"again\"]\n"), None);
    input.push(b'x');
    p.verify(&input, "$\n[\"again\"]\n", None);
}

#[test]
fn json_arrays_preserve_item_values_and_report_indexed_paths() {
    let source = r#"use std.json

type Config
  pub init
  pub ports: Array[Int]
  pub tags: Array[String]

extend Config as json.Encodable
  derive

extend type Config as json.Decodable
  derive

fn main()
  fails InputError, json.DecodeError, json.EncodeError
  uses Console

  let config = try json.decode[Config](try do read_stdin())
  do print(try json.encode(config))
  do print(try json.encode(try json.decode[Array[String]]("[]")))
  do print(try json.encode(try json.decode[Array[Int]]("[1e1]")))
"#;
    let program = Program::new(source);
    for wire in [
        r#"{"ports":[],"tags":[]}"#,
        r#"{"ports":[-9223372036854775808,9007199254740993,9223372036854775807],"tags":["🐼","","a\u0000\n","\""]}"#,
    ] {
        program.verify(wire.as_bytes(), &format!("{wire}\n[]\n[10]\n"), None);
        for optimize in [true, false] {
            let report = trace(source, "arrays.panda", optimize)
                .unwrap()
                .execute_with_input(wire.as_bytes(), io::sink())
                .unwrap();
            assert_eq!(report["memory"]["liveBlocks"], 0);
        }
    }
    for (wire, field) in [
        (r#"{"ports":[1,1.2],"tags":[]}"#, "ports[1]"),
        (r#"{"ports":[1,9223372036854775808],"tags":[]}"#, "ports[1]"),
        (r#"{"ports":[],"tags":[true]}"#, "tags[0]"),
        (r#"{"ports":[],"tags":{}}"#, "tags"),
    ] {
        program.verify(
            wire.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at $.{field}")),
        );
    }
}

const CREATE_BYTES: &str = r#"use std.fs

fn main()
  fails fs.FileError, Bounds
  uses FileSystem.Write

  mut bytes = Buffer[Byte](4, 255)
  try bytes.set!(2, 0)
  try do fs.create("artifact.bin", data: try bytes.view(1..4))
"#;

#[test]
fn binary_artifacts_require_a_separate_exact_create_grant_and_never_replace_files() {
    let program = Program::new(CREATE_BYTES);
    let path = program.work.path().join("artifact.bin");
    for args in [
        &[][..],
        &["--allow-read", "artifact.bin"],
        &["--allow-create", "./artifact.bin"],
        &["--allow-create", "other"],
    ] {
        program.granted(args, "", Some("main failed: std.fs.FileError"));
        assert!(!path.exists());
    }
    let grant = ["--allow-create", "artifact.bin"];
    let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
    embedded
        .arg("run")
        .arg(&program.source)
        .args(["--profile", "memory"]);
    let mut node = Command::new("node");
    node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(&program.wasm);
    let work = program.work.path();
    for mut command in [embedded, node, Command::new(&program.native)] {
        let before = fs::read_dir(work).unwrap().count();
        let result = command.current_dir(work).args(grant).output().unwrap();
        assert!(result.status.success(), "{command:?} {result:?}");
        assert!(result.stdout.is_empty());
        assert_eq!(fs::read(&path).unwrap(), [255, 0, 255]);
        fs::write(&path, b"secret").unwrap();
        program.granted(&grant, "", Some("main failed: std.fs.FileError"));
        assert_eq!(fs::read(&path).unwrap(), b"secret");
        fs::remove_file(&path).unwrap();
        assert_eq!(fs::read_dir(work).unwrap().count(), before);
    }
    #[cfg(unix)]
    {
        let prior = work.join("existing");
        fs::write(&prior, "prior").unwrap();
        std::os::unix::fs::symlink(&prior, &path).unwrap();
        program.granted(&grant, "", Some("main failed: std.fs.FileError"));
        assert!(path.is_symlink());
        assert_eq!(fs::read(&prior).unwrap(), b"prior");
    }
}

#[test]
fn file_creation_keeps_authority_data_and_cost_contracts_explicit() {
    check(CREATE_BYTES).unwrap();
    for (from, to, expected) in [
        ("FileSystem.Write", "FileSystem.Read", Code::EFFECT),
        ("fs.FileError, ", "", Code::PROPAGATION),
        ("data: ", "", Code::LABEL),
        ("try bytes.view(1..4)", "\"text\"", Code::TYPE),
    ] {
        let error = check(&CREATE_BYTES.replace(from, to)).unwrap_err();
        assert_eq!(error.code, expected, "{error:?}");
    }
    let app = "use std.fs\nfn main()\n  fails fs.FileError\n  uses FileSystem.Write\n  forbids HeapAlloc\n\n  try do fs.create(\"out\", data: \"\".bytes())";
    let error = check(app).unwrap_err();
    assert!(
        matches!(error.code, Code::ALLOCATION | Code::UNPROVEN),
        "{error:?}"
    );
}

#[test]
fn racing_hosts_publish_exactly_one_complete_binary_artifact() {
    use std::process::Stdio;
    let program = Program::new(
        r#"use std.fs

fn main()
  fails InputError, fs.FileError
  uses Console, FileSystem.Write

  let input = try do read_stdin()
  try do fs.create("共享.bin", data: input.bytes())
"#,
    );
    let work = program.work.path();
    let mut inputs = Vec::new();
    for i in 0..6 {
        let path = work.join(format!("input{i}"));
        let data = format!("winner {i}\n{}", "Panda 🐼\0".repeat(12_345));
        fs::write(&path, data.as_bytes()).unwrap();
        inputs.push((path, data));
    }
    let mut children = Vec::new();
    for (i, (path, _)) in inputs.iter().enumerate() {
        let mut command = match i % 3 {
            0 => {
                let mut c = Command::new(env!("CARGO_BIN_EXE_panda"));
                c.arg("run").arg(&program.source);
                c
            }
            1 => {
                let mut c = Command::new("node");
                c.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
                    .arg(&program.wasm);
                c
            }
            _ => Command::new(&program.native),
        };
        children.push(
            command
                .current_dir(work)
                .args(["--allow-create", "共享.bin"])
                .stdin(fs::File::open(path).unwrap())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    let results = children
        .into_iter()
        .map(|p| p.wait_with_output().unwrap())
        .collect::<Vec<_>>();
    let mut winners = 0;
    for (i, out) in results.iter().enumerate() {
        assert!(out.stdout.is_empty(), "{out:?}");
        if out.status.success() {
            assert!(out.stderr.is_empty(), "{out:?}");
            winners += 1;
            assert_eq!(
                fs::read(work.join("共享.bin")).unwrap(),
                inputs[i].1.as_bytes()
            );
        } else {
            assert_eq!(out.status.code(), Some(1));
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("main failed: std.fs.FileError"),
                "{out:?}"
            );
        }
    }
    assert_eq!(winners, 1);
    assert!(!fs::read_dir(work).unwrap().any(|p| {
        p.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".panda-create-")
    }));
}

#[test]
fn json_collections_compose_with_checked_bounds_and_preserve_error_paths() {
    let source = r#"use std.json

type Line
  pub init
  pub amount: Decimal
  pub name: String

extend Line as json.Encodable
  derive

extend type Line as json.Decodable
  derive

type Order
  pub init
  pub id: Int
  pub groups: Map[String, Array[Line]]
  pub labels: Array[Option[String]]
  pub sales: Array[Array[Decimal]]

extend Order as json.Encodable
  derive

extend type Order as json.Decodable
  derive

fn decode[T: json.Decodable](input: String) -> Array[T]
  fails json.DecodeError

  try json.decode[Array[T]](input)

fn encode[T: json.Encodable](item: T) -> String
  fails json.EncodeError

  try item.encode()

fn main()
  fails json.EncodeError, json.DecodeError, InputError
  uses Console

  let orders = try decode[Order](try do read_stdin())
  do print(try encode(orders))
  do print(try json.encode(try json.decode[Option[Bool]]("  null  ")))
"#;
    let program = Program::new(source);
    let wire = r#"[{"id":9223372036854775807,"groups":{"α🐼":[{"name":"a","amount":16.50}],"bad.key":[]},"labels":[null,"buy"],"sales":[[],[1.25]]}]"#;
    let expected = wire.replace(
        r#""name":"a","amount":16.50"#,
        r#""amount":16.5,"name":"a""#,
    );
    program.verify(wire.as_bytes(), &format!("{expected}\nnull\n"), None);
    program.verify(b"[]", "[]\nnull\n", None);
    for (bad, path) in [
        (
            wire.replace("16.50", "false"),
            r#"$[0].groups["α🐼"][0].amount"#,
        ),
        (
            wire.replace(r#""bad.key":[]"#, r#""bad.key":[{}]"#),
            r#"$[0].groups["bad.key"][0].amount"#,
        ),
        (wire.replace("1.25", "null"), "$[0].sales[1][0]"),
        (wire.replace("\"buy\"", "123"), "$[0].labels[1]"),
        (
            wire.replace("\"bad.key\":[]", r#""x":[],"\u0078":[]"#),
            "$[0].groups.x",
        ),
    ] {
        program.verify(
            bad.as_bytes(),
            "",
            Some(&format!("main failed: std.json.DecodeError at {path}")),
        );
        for last_use in [true, false] {
            let mut out = vec![];
            let report = trace(&source.replace("let orders = try decode[Order](try do read_stdin())", "let orders = match decode[Order](try do read_stdin())\n    Ok(value) -> value\n    Err(problem) ->\n      do print(problem.path())\n      Array[Order]()"),"rows.panda",last_use)
                .unwrap().execute_with_input(bad.as_bytes(), &mut out).unwrap();
            assert_eq!(out, format!("{path}\n[]\nnull\n").as_bytes());
            assert_eq!(report["memory"]["liveBlocks"], 0);
        }
    }
    for bad in [
        "Map[Int, String]",
        "Array[Option[Option[Bool]]]",
        "Array[Unit]",
    ] {
        assert!(
            check(&source.replace("Array[Option[String]]", bad)).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn manual_element_failures_keep_their_container_index() {
    let source = r#"use std.json

type Entry
  valid: Bool

extend Entry as json.Encodable
  fn encode() -> String
    if @valid
      "42"
    else
      "invalid"

fn main()
  uses Console

  mut groups = Map[String, Array[Entry]]()
  groups.set!("key", [Entry(valid: true), Entry(valid: false)])
  match json.encode(groups)
    Ok(wire) -> do print(wire)
    Err(problem) -> do print(problem.path())
"#;
    Program::new(source).verify(b"", "$.key[1]\n", None);
}

#[test]
fn loop_exit_hints_cover_nested_and_natural_exits_across_hosts() {
    let source = r#"fn select(ready: Bool) -> Option[Int]
  loop
    let inner: Option[String] = while ready
      break None
    else
      break None
    match inner
      Some(_) -> break None
      None -> break Some(42)

fn sum(value: Int) -> Result[Int, Overflow]
  loop
    break value + 1

fn main()
  uses Console

  for flag in [true, false]
    match select(flag)
      Some(n) -> do print(n)
      None -> do print(0)
  for number in [10, Int.max]
    match sum(number)
      Ok(answer) -> do print(answer)
      Err(_) -> do print("overflow")
"#;
    Program::new(source).verify(b"", "42\n0\n11\noverflow\n", None);
}

#[test]
fn utf8_from_a_byte_view_is_checked_and_owns_its_text() {
    let source = r#"use std.text

fn show(bytes: View[Byte])
  uses Console

  match text.from_utf8(bytes)
    Ok(value) -> do print(value)
    Err(_) -> do print("invalid")

fn main()
  fails Bounds, text.TextError
  uses Console

  let source = "x🐼\0y"
  let bytes = source.bytes()
  do show(try bytes.view(1..6))
  do show(try bytes.view(1..3))
  do show(try bytes.view(3..5))
  do show(try bytes.view(7..7))
  mut raw = Buffer[Byte](4, 65)
  try raw.set!(0, 239)
  try raw.set!(1, 187)
  try raw.set!(2, 191)
  let saved = try text.from_utf8(raw.view())
  try raw.set!(1, 255)
  do show(raw.view())
  do print(saved)
  try raw.set!(0, 192)
  try raw.set!(1, 128)
  do show(try raw.view(0..2))
  try raw.set!(0, 237)
  try raw.set!(1, 160)
  try raw.set!(2, 128)
  do show(raw.view())
  discard try text.from_utf8(raw.view())
"#;
    Program::new(source).verify(
        b"",
        "🐼\0\ninvalid\ninvalid\n\ninvalid\n\u{feff}A\ninvalid\ninvalid\n",
        Some("std.text.TextError"),
    );
    let forbidden = "use std.text\nfn copy(data: View[Byte]) -> String\n  fails text.TextError\n  forbids HeapAlloc\n\n  try text.from_utf8(data)";
    assert!(check(forbidden).unwrap_err().message.contains("HeapAlloc"));
}

#[test]
fn text_paths_math_and_utc_are_consistent_across_hosts() {
    let source = r#"use std.time
use std.text
use std.math
use std.path

fn main()
  fails text.TextError, path.PathError, time.ClockError, NonFinite, Overflow
  uses Console

  let input = text.trim("　🐼::hello::::world\r\n")
  do print(try text.join(try text.split(input, by: "::"), with: ","))
  do print(text.upper_ascii(try text.replace(input, "::", with: "$&")))
  do print(try text.join(try text.lines("a\r\n\nb\r"), with: "|"))
  do print(try text.parse_int("-9223372036854775808"))
  do print(try text.parse_int("+0000"))
  match text.parse_int("9223372036854775808")
    Ok(_) -> do print(-1)
    Err(_) -> do print("overflow")
  match text.split(input, by: "")
    Ok(_) -> do print(-1)
    Err(_) -> do print("separator")
  do print(try time.utc(-1))
  do print(try time.utc(951782400000))
  do print(try time.utc(-62167219200000))
  do print(try time.utc(253402300799999))
  do print(try math.sqrt(2.25))
  do print(math.min(4, 10))
  do print(try math.abs(-21))
  do print(path.extension(try path.join("a", "b.txt")))
  do print(path.name("a\\b\\one"))
  do print(path.parent("/a"))
  do print(text.from_decimal(4.20d))
  do print(text.from_float(-0.25))
  do print(try text.concat("max ", text.from_int(math.max(5, 6))))
  if text.starts_with?(input, "🐼")
    if text.ends_with?(input, "world")
      do print(text.compare("🐼", "中"))
  do print(text.lower_ascii("ℤA"))
"#;
    let expected = "🐼,hello,,world\n🐼$&HELLO$&$&WORLD\na||b\r\n-9223372036854775808\n0\noverflow\nseparator\n1969-12-31T23:59:59.999Z\n2000-02-29T00:00:00.000Z\n0000-01-01T00:00:00.000Z\n9999-12-31T23:59:59.999Z\n1.5\n4\n21\ntxt\none\n/\n4.2\n-0.25\nmax 6\n1\nℤa\n";
    Program::new(source).verify(b"", expected, None);
    let report = trace(source, "standard.panda", true)
        .unwrap()
        .execute(io::sink())
        .unwrap();
    assert_eq!(report["memory"]["liveBlocks"], 0);
    for (s, reason) in [
        ("math.abs(Int.min)", "Overflow"),
        ("math.sqrt(-1.0)", "NonFinite"),
        ("time.utc(Int.max)", "std.time.ClockError"),
        ("path.join(\"x\", \"/root\")", "std.path.PathError"),
    ] {
        let source = format!(
            "use std.math\nuse std.time\nuse std.path\nfn main()\n  fails Overflow, NonFinite, time.ClockError, path.PathError\n\n  discard try {s}"
        );
        let error = panda_lang::execute(&compile(&source).unwrap(), io::sink()).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

#[test]
fn program_arguments_and_grants_do_not_cross_boundaries() {
    let source = r#"use std.env
use std.time
use std.text
use std.fs

fn main()
  fails text.TextError
  uses Arguments, Environment, Clock, Console, FileSystem.Read

  let args = do env.args()
  do print(try text.join(args, with: "|"))
  match do fs.size("d/a")
    Ok(size) -> do print(size)
    Err(_) -> do print("no size")
  match do fs.list("d")
    Ok(files) -> do print(try text.join(files, with: ","))
    Err(_) -> do print("no list")
  match do env.value("PANDA_TEST_VALUE")
    Ok(s) -> do print(s)
    Err(_) -> do print("no env")
  match do time.unix_millis()
    Ok(t) ->
      if t > 0
        do print("clock")
    Err(_) -> do print("no clock")
"#;
    let program = Program::new(source);
    let dir = program.work.path().join("d");
    fs::create_dir(&dir).unwrap();
    for name in ["🐼", "b", "a"] {
        fs::write(dir.join(name), "123").unwrap();
    }
    let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
    embedded.arg("run").arg(&program.source);
    let mut node = Command::new("node");
    node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(&program.wasm);
    for mut command in [embedded, node, Command::new(&program.native)] {
        let out = command
            .current_dir(program.work.path())
            .env("PANDA_TEST_VALUE", "🐼")
            .args([
                "--allow-read",
                "d/a",
                "--allow-env",
                "PANDA_TEST_VALUE",
                "--allow-clock",
                "--allow-list",
                "d",
                "--",
                "",
                "-q",
                "a b",
                "--allow-env",
                "🐼",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{command:?} {out:?}");
        assert_eq!(
            out.stdout,
            "|-q|a b|--allow-env|🐼\n3\na,b,🐼\n🐼\nclock\n".as_bytes(),
            "{command:?} {out:?}"
        );
    }
    program.granted(
        &["--", "--allow-clock", "--allow-list", "d"],
        "--allow-clock|--allow-list|d\nno size\nno list\nno env\nno clock\n",
        None,
    );
    program.granted(
        &["--allow-list", "d"],
        "\nno size\na,b,🐼\nno env\nno clock\n",
        None,
    );
    for changed in [
        source.replace("Arguments, ", ""),
        source.replace("Environment, ", ""),
        source.replace("Clock, ", ""),
        source.replace("do env.args()", "env.args()"),
        source.replace("with: \"|\"", "\"|\""),
    ] {
        assert!(check(&changed).is_err());
    }
}

#[test]
fn stable_sort_composes_with_user_ordering_json_and_shared_rows() {
    let source = include_str!("fixtures/sorted.panda");
    let expected = r#"[{"rank":1,"name":"a"},{"rank":2,"name":"b"},{"rank":2,"name":"c"}]
[{"rank":2,"name":"b"},{"rank":1,"name":"a"},{"rank":2,"name":"c"}]
[1,2,2,3,5,7,9]
[0.9,1.7,3]
["🐼","A","B"]
["A","A","B","🐼","🐼"]
"#;
    Program::new(source).verify(b"", expected, None);
    for optimize in [true, false] {
        let report = trace(source, "sort.panda", optimize)
            .unwrap()
            .execute(io::sink())
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
    }
    let missing = source.replace(" as collections.Ordered", "");
    assert!(check(&missing).unwrap_err().message.contains("Ordered"));
    let invalid = source.replace("collections.sorted(rows)", "collections.unique(rows)");
    assert!(check(&invalid).unwrap_err().message.contains("map key"));
}

#[test]
fn http_grants_match_one_url_and_never_follow_redirects() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut paths = vec![];
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let Some(first) = lines.next() else {
                break;
            };
            let request = first.unwrap();
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let path = request
                .strip_prefix("GET ")
                .unwrap()
                .split_once(' ')
                .unwrap()
                .0;
            paths.push(path.to_owned());
            let response:&[u8]=match path{
                "/a?q=1" => "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\n🐼!\r\n0\r\n\r\n".as_bytes(),
                "/redirect"=>b"HTTP/1.1 302 Found\r\nLocation: /forbidden\r\nContent-Length: 0\r\n\r\n",
                "/error"=>b"HTTP/1.1 500 Server Error\r\nContent-Length: 6\r\n\r\nsecret",
                "/binary"=>b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n\xFF",
                "/large"=>b"HTTP/1.1 200 OK\r\nContent-Length: 16777217\r\n\r\n",
                _=>b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            };
            stream.write_all(response).unwrap();
        }
        paths
    });
    let program = Program::new(
        r#"use std.net
use std.env

fn main()
  fails Bounds, net.NetworkError
  uses Arguments, Console, Network

  let url = try (do env.args()).first().require(Bounds)
  do print(try do net.request(url))
"#,
    );
    let denied = Some("main failed: std.net.NetworkError");
    let url = format!("http://{addr}/a?q=1");
    program.granted(&["--", &url], "", denied);
    program.granted(
        &["--allow-http", &url, "--", &format!("{url}1")],
        "",
        denied,
    );
    program.granted(
        &["--mock-network", "offline", "--", &url],
        "offline\n",
        None,
    );
    program.granted(&["--allow-http", &url, "--", &url], "🐼!\n", None);
    for path in ["redirect", "binary", "large", "error"] {
        let other = format!("http://{addr}/{path}");
        program.granted(&["--allow-http", &other, "--", &other], "", denied);
    }
    drop(TcpStream::connect(addr).unwrap());
    let paths = server.join().unwrap();
    for path in ["/a?q=1", "/redirect", "/binary", "/large", "/error"] {
        assert_eq!(paths.iter().filter(|s| *s == path).count(), 3);
    }
    assert_eq!(paths.len(), 15);
    for input in [
        "file:///tmp/a",
        "http://person@example.org",
        "https://host/name#fragment",
        "http://127.0.0.1/\nfoo",
        "http://",
    ] {
        let grants = panda_lang::Grants {
            allow_http: Some(input.into()),
            ..Default::default()
        };
        assert!(!grants.valid_network());
    }
    let conflict = Command::new(env!("CARGO_BIN_EXE_panda"))
        .arg("run")
        .arg(&program.source)
        .args(["--mock-network", "offline", "--allow-http", &url])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(2));
}

#[test]
fn streaming_input_distinguishes_empty_invalid_and_final_lines() {
    let source = r#"use std.io

fn main()
  uses Console

  loop
    match do io.read_line()
      Ok(Some(line)) -> do print(line.bytes().length())
      Ok(None) -> break
      Err(_) -> do print(-1)
  match do io.read_line()
    Ok(None) -> do print(-2)
    Ok(Some(_)) -> do print(-3)
    Err(_) -> do print(-4)"#;
    let program = Program::new(source);
    program.verify(b"", "-2\n", None);
    program.verify(b"\n\r\n\r\r\nx\r", "0\n0\n1\n2\n-2\n", None);
    program.verify("小熊猫\n\0\n🐼".as_bytes(), "9\n1\n4\n-2\n", None);
    program.verify(b"x\xff\nok\n\xe8", "-1\n2\n-1\n-2\n", None);
    let mut data = vec![b'x'; 65535];
    data.extend("🐼\r\n".as_bytes());
    data.extend(std::iter::repeat_n(b'a', 65530));
    data.extend(b"\r\nok\n");
    program.verify(&data, "65539\n65530\n2\n-2\n", None);
    data.clear();
    data.resize(INPUT_LIMIT, b'a');
    data.extend(b"\r\n");
    data.extend(std::iter::repeat_n(b'b', INPUT_LIMIT + 65537));
    data.extend(b"\ninvalid\xff\r\nok\n");
    program.verify(&data, &format!("{INPUT_LIMIT}\n-1\n-1\n2\n-2\n"), None);
}

#[test]
fn streaming_output_keeps_utf8_boundaries_and_drains_the_last_partial_buffer() {
    let program = Program::new(
        r#"use std.io

fn main()
  uses Console

  loop
    match do io.read_line()
      Ok(Some(line)) -> do print(line)
      Ok(None) -> break
      Err(_) -> do print("invalid")
  do print(-42)
  do print(true)
  do print(3.25)"#,
    );
    let mut data = Vec::new();
    let mut expected = String::new();
    for n in [65534, 65535, 65536, 65537, 131072] {
        let line = format!("{}🐼", "x".repeat(n - 4));
        data.extend(line.as_bytes());
        data.extend(b"\r\n");
        expected.push_str(&line);
        expected.push('\n');
    }
    data.extend(b"a\0b\n\xff\n\r\ntail\r");
    expected.push_str("a\0b\ninvalid\n\ntail\r\n-42\ntrue\n3.25\n");
    program.verify(&data, &expected, None);
}

#[test]
fn streaming_reads_share_a_cursor_and_preserve_previous_values() {
    let source = r#"use std.io.read_line

fn main()
  fails InputError
  uses Console

  let first = try do read_line()
  let rest = try do read_stdin()
  match first
    Some(line) -> do print(line)
    None -> do print("EOF")
  do print(rest)
  match try do read_line()
    Some(_) -> do print(-1)
    None -> do print(0)"#;
    let program = Program::new(source);
    program.verify(b"", "EOF\n\n0\n", None);
    program.verify(b"\n", "\n\n0\n", None);
    program.verify("🐼\r\nnext\n\r".as_bytes(), "🐼\nnext\n\r\n0\n", None);
    program.verify(b"kept\n\xff\n", "", Some("main failed: InputError"));
    program.verify(b"bad\xff\nok\n", "", Some("main failed: InputError"));
    let data = format!("first\n{}\r\nlast", "郡".repeat(27000));
    program.verify(data.as_bytes(), &format!("{data}\n0\n"), None);
    for optimized in [false, true] {
        let report = trace(source, "input.panda", optimized)
            .unwrap()
            .execute_with_input(data.as_bytes(), io::sink())
            .unwrap();
        assert_eq!(report["memory"]["liveBlocks"], 0);
        assert_eq!(report["memory"]["liveBytes"], 0);
        let site = report["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["operation"] == "std.io.read_line")
            .unwrap();
        assert_eq!(site["allocations"], 1);
    }
}

#[test]
fn streaming_input_is_lazy_checked_and_effectful() {
    struct OneLine(bool);
    impl Read for OneLine {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.0 = true;
            buf[..4].copy_from_slice(b"one\n");
            Ok(4)
        }
    }
    let source = r#"use std.io

fn main()
  uses Console

  match do io.read_line()
    Ok(Some(line)) -> do print(line)
    Ok(None) -> do print("EOF")
    Err(_) -> do print("unavailable")"#;
    let bytes = compile(source).unwrap();
    for (denied, expected) in [(false, "one\n"), (true, "unavailable\n")] {
        let mut output = vec![];
        execute_with_input(&bytes, OneLine(denied), &mut output).unwrap();
        assert_eq!(output, expected.as_bytes());
    }
    for (body, code) in [
        ("fn f()\n  do io.read_line()", Code::EFFECT),
        ("fn f()\n  uses Console\n  io.read_line()", Code::MARKER),
        (
            "fn f()\n  uses Console\n  do io.read_line()",
            Code::UNHANDLED,
        ),
        (
            "fn f()\n  uses Console\n  discard try do io.read_line()",
            Code::PROPAGATION,
        ),
        (
            "fn f()\n  fails InputError\n  uses Console\n  forbids HeapAlloc\n\n  discard try do io.read_line()",
            Code::ALLOCATION,
        ),
        (
            "fn f()\n  uses Console\n\n  do io.read_line(1)",
            Code::ARITY,
        ),
    ] {
        assert_eq!(
            check(&format!("use std.io\n\n{body}")).unwrap_err().code,
            code,
            "{body}"
        );
    }
}

#[test]
fn literal_search_matches_utf8_reference_for_short_and_periodic_inputs() {
    let mut input = String::new();
    let mut expected = String::new();
    let mut case = |text: &str, needle: &str| {
        input.push_str(text);
        input.push('\n');
        input.push_str(needle);
        input.push('\n');
        expected.push_str(if text == needle {
            "2\n"
        } else if text.contains(needle) {
            "1\n"
        } else {
            "0\n"
        });
    };
    // All strings of up to seven scalars over a two-symbol alphabet,
    // including many ways the two halves can overlap at a byte boundary.
    let words: Vec<String> = (1..256u32)
        .map(|bits| {
            (0..bits.ilog2())
                .map(|i| if bits & (1 << i) == 0 { '猫' } else { '🐼' })
                .collect()
        })
        .collect();
    for text in &words {
        for needle in &words {
            case(text, needle);
        }
    }
    // Repeated prefixes daisy-chain both successful and failed matches.
    // Generate independent deterministic cases with arbitrary NUL bytes.
    let mut seed = 2026u32;
    let mut word = |n| {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                ['a', 'b', 'a', '\0', 'e', '\u{301}', '🙂', 'ß'][(seed >> 29) as usize]
            })
            .collect::<String>()
    };
    for n in 0..2048 {
        let prefix = word(1 + n % 27).repeat(1 + n % 6);
        let needle = format!("{prefix}{}", word(n % 11));
        let before = word(n % 8);
        let after = word(n % 16);
        case(&format!("{before}{prefix}{prefix}{after}"), &needle);
        case(&format!("{before}{prefix}{needle}{after}"), &needle);
    }
    for (text, needle) in [("a", "aa"), ("ab", "ba"), ("ba", "ab"), ("caa", "aba")] {
        let run = text.repeat(32768);
        let pattern = format!("{}b", needle.repeat(1024));
        case(&run, &pattern);
        case(&format!("{run}{pattern}"), &pattern);
    }
    Program::new(include_str!("fixtures/literal_search.panda")).verify(
        input.as_bytes(),
        &expected,
        None,
    );
}

#[test]
fn stable_sort_reuses_two_row_blocks_and_bypasses_merges_on_ordered_input() {
    for (input, sorted, writes) in [
        ("[]", "", 0),
        ("[7]", "7\n", 0),
        ("[1, 2, 2, 3]", "1\n2\n2\n3\n", 0),
        (
            "[9, 8, 7, 6, 5, 4, 3, 2, 1]",
            "1\n2\n3\n4\n5\n6\n7\n8\n9\n",
            36,
        ),
    ] {
        let source = format!(
            "use std.collections\n\nfn main()\n  uses Console\n\n  let rows = {input}\n  for n in collections.sorted(rows)\n    do print(n)\n"
        );
        for optimize in [true, false] {
            let mut output = vec![];
            let report = trace(&source, "sort.panda", optimize)
                .unwrap()
                .execute(&mut output)
                .unwrap();
            assert_eq!(output, sorted.as_bytes());
            let m = &report["memory"];
            assert_eq!(m["allocations"], if writes == 0 { 0 } else { 2 });
            assert_eq!(m["poolHits"], 0);
            assert_eq!(m["liveBlocks"], 0);
            assert_eq!(m["inPlaceWrites"], writes);
            assert!(m["retains"].as_u64().unwrap() <= 1);
        }
    }
}

#[test]
fn boolean_output_uses_static_text_on_all_hosts() {
    let source = r#"alias Ready = Bool

fn main()
  uses Console

  do print(true)
  do print(false)
  do print("Panda".contains?("and"))
  do print("🐼".contains?("p"))
  let ready: Ready = 1 < 4
  do print(ready)
  do print(false == ready)
"#;
    let expected = "true\nfalse\ntrue\nfalse\ntrue\nfalse\n";
    let program = Program::new(source);
    program.verify(b"", expected, None);
    let bytes = fs::read(&program.wasm).unwrap();
    let module = wasmi::Module::new(&wasmi::Engine::default(), &bytes[..]).unwrap();
    let imports: Vec<_> = module.imports().map(|i| (i.module(), i.name())).collect();
    assert_eq!(imports, [("panda", "print_text")]);
    for last_use in [false, true] {
        let mut output = vec![];
        let report = trace(source, "bool.panda", last_use)
            .unwrap()
            .execute(&mut output)
            .unwrap();
        assert_eq!(output, expected.as_bytes());
        for key in [
            "allocations",
            "poolHits",
            "copiedBytes",
            "heapBytes",
            "liveBlocks",
        ] {
            assert_eq!(report["memory"][key], 0, "{key}");
        }
    }
}

#[test]
fn boolean_output_evaluates_once_and_skips_failed_values_on_all_hosts() {
    let source = r#"fn tick?(mut count: Int)
  fails Overflow
  uses Console

  do print("tick")
  try count += 1
  count == 1

fn main()
  fails Overflow
  uses Console

  mut count = 0
  do print(try do tick?(mut count))
  do print(try do tick?(mut count))
  do print(count)
  count = Int.max
  do print(try do tick?(mut count))
"#;
    Program::new(source).verify(
        b"",
        "tick\ntrue\ntick\nfalse\n2\ntick\n",
        Some("main failed: Overflow"),
    );
}

#[test]
fn boolean_output_respects_print_contracts_and_nominal_types() {
    use serde_json::json;
    let catalog = panda_lang::project::capabilities(Some("print"));
    let item = &catalog.json["symbols"][0];
    assert_eq!(item["uses"], json!(["Console"]));
    assert_eq!(item["fails"], json!([]));
    assert_eq!(item["forbids"], json!([]));
    assert_eq!(
        item["constraints"],
        json!(["T is Int, Float, Decimal, Bool or String"])
    );
    for (source, code) in [
        ("fn main()\n  do print(true)", Code::EFFECT),
        ("fn main()\n  uses Console\n  print(false)", Code::MARKER),
        (
            "fn main()\n  uses Console\n  forbids HeapAlloc\n  do print(true)",
            Code::UNPROVEN,
        ),
        (
            "fn main()\n  uses Console\n  forbids HeapAlloc\n  do print([true].length() > 0)",
            Code::ALLOCATION,
        ),
        (
            "fn main()\n  uses Console\n  do print([true].get(0))",
            Code::TYPE,
        ),
        (
            "type Flag = Int\nfn main()\n  uses Console\n  do print(Flag(1))",
            Code::TYPE,
        ),
        (
            "fn ready?()\n  fails Overflow\n  fail Overflow\nfn main()\n  uses Console\n  do print(ready?())",
            Code::UNHANDLED,
        ),
    ] {
        assert_eq!(check(source).unwrap_err().code, code, "{source}");
    }
    check("alias Count = Int[0..=10]\nfn main()\n  uses Console\n  let count: Count = 1\n  do print(count)").unwrap();
}

#[test]
fn ordered_arguments_and_default_omissions_agree_on_every_backend() {
    let mut source = String::from(
        r#"const first = 1

fn report(a: Int = first, b: Int = 2, *, c: Int = 3, d: Int = 4)
  uses Console

  do print(a)
  do print(b)
  do print(c)
  do print(d)

fn mark(n: Int) -> Int
  uses Console

  do print(n)
  n

fn main()
  uses Console

"#,
    );
    let mut expected = String::new();
    for mask in 0..16 {
        let mut args = vec![];
        for (i, key) in ["a", "b", "c", "d"].iter().enumerate() {
            let value = if mask & (1 << i) != 0 {
                args.push(format!("{key}: {}", 10 + i));
                10 + i
            } else {
                i + 1
            };
            expected.push_str(&format!("{value}\n"));
        }
        source.push_str(&format!("  do report({})\n", args.join(", ")));
    }
    source.push_str("  do report(a: do mark(7), do mark(8), d: do mark(9))\n");
    expected.push_str("7\n8\n9\n7\n8\n3\n9\n");
    Program::new(&source).verify(b"", &expected, None);
}

#[test]
fn default_binding_composes_with_generics_methods_closures_and_pipelines() {
    let source = r#"fn choose[T](data: T, *, keep: Bool = true) -> T => data
fn pick(index: Int = 5, *, text: String = "default") -> String => text

type Item
  number: Int

extend type Item
  fn make(*, value n: Int = 7) -> Self => Item(number: n)

extend Item
  fn read(offset: Int = 0, *, use_offset: Bool = false) -> Int
    if use_offset
      offset
    else
      @number

fn grow(items: Array[Int] = [1, 2]) -> Int
  mut copy = items
  copy.append!(5)
  copy.length()

fn main()
  uses Console

  const base = 5
  let offset = 9
  let add = fn(x = base * 2, *, enabled = true)
    if enabled
      x
    else
      offset
  let label = fn(value) => pick(text: value)
  do print(add())
  do print(add(enabled: false))
  do print(label("hello"))
  let outer = fn()
    let inner = fn(length: Int = base) => length
    inner()
  do print(outer())
  do print(choose(data: Item.make()).read())
  let next = 8 |> Item.make(value: $)
  do print(next.read())
  do print(Item.make().read(4, use_offset: true))
  do print(grow())
  do print(grow())
"#;
    Program::new(source).verify(b"", "10\n9\nhello\n5\n7\n8\n4\n3\n3\n", None);
}

#[test]
fn defaults_survive_static_and_interface_value_dispatch() {
    let source = r#"interface Reader
  fn read(*, at index: Int = 1 + 2) -> Int

type Page
  n: Int

extend Page as Reader
  fn read(*, at position: Int = 3) -> Int => position

fn invoke[T: Reader](target: T) -> Int => target.read()

fn main()
  uses Console

  let page = Page(n: 11)
  let view: Reader = page as Reader
  do print(view.read())
  do print(view.read(at: 7))
  do print(invoke(page))
"#;
    Program::new(source).verify(b"", "3\n7\n3\n", None);
}
