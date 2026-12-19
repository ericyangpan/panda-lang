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
    let p = Project::new("do print(9007199254740993)");
    p.success(&["check", "program.panda"], "");
    assert!(!p.0.join("program.wasm").exists());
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
        fs::read(p.0.join("program.wasm")).unwrap()
    );
    p.success(&["run", "program.panda"], "9007199254740993\n");
    p.node("other.wasm", "9007199254740993\n");
}

#[test]
fn invalid_source_preserves_output_and_has_no_side_effects() {
    let p = Project::new("do print(42)\nprint(7)");
    let module = p.0.join("program.wasm");
    fs::write(&module, b"previous").unwrap();
    for cmd in ["check", "run", "build"] {
        p.reject(&[cmd, "program.panda"], "program.panda:2:1: error:");
    }
    assert_eq!(fs::read(module).unwrap(), b"previous");
    fs::write(p.0.join("program.panda"), [0xff, 0x80]).unwrap();
    p.reject(&["run", "program.panda"], "program.panda");
}

#[test]
fn command_line_errors_and_paths() {
    let p = Project::new("do print(7)");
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
    p.reject(&["build", "program.panda", "--target", "native"], "wasm");
    p.reject(&["run", "program.panda", "another.panda"], "one source");
    p.reject(&[], "missing command");
    fs::rename(p.0.join("program.panda"), p.0.join("-试 例.panda")).unwrap();
    p.success(&["run", "--", "-试 例.panda"], "7\n");
}
