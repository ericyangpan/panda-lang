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
            let out = Command::new(env!("CARGO_BIN_EXE_panda"))
                .arg("build")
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
fn stdin_preserves_utf8_nul_and_snapshots() {
    let program = Program::new(
        r#"fn replace(mut text: String)
  text = "new"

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

const READ: &str = "match do read_stdin()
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
