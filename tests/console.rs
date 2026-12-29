use panda_lang::{Code, INPUT_LIMIT, check, compile, execute_with_input, trace};
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    process::Command,
};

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
        let source = work.path().join("demo.pnd");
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
    let source = r#"fn update(mut _ saved: String)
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
            let report = trace(source, "rollback.pnd", optimize)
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
        r#"fn replace(mut _ text: String)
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
    let report = trace(READ, "read.pnd", true)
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
        let mut embedded = Command::new(env!("CARGO_BIN_EXE_panda"));
        embedded.arg("run").arg(&self.source);
        let mut node = Command::new("node");
        node.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
            .arg(&self.wasm);
        for mut command in [embedded, node, Command::new(&self.native)] {
            let out = command
                .current_dir(self.work.path())
                .args(args)
                .output()
                .unwrap();
            assert_eq!(
                out.status.code(),
                Some(i32::from(error.is_some())),
                "{command:?} {out:?}"
            );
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
    let source = include_str!("../examples/0.8/mock_payment/src/main.pnd")
        .replace("pub ", "")
        .replace("payment.charge(order)", "net.request(order)");
    let e = check(&source).unwrap_err();
    assert_eq!(e.code, Code::EFFECT);
    assert_eq!(
        e.json("main.pnd")["missingEffects"],
        serde_json::json!(["Network"])
    );
}
