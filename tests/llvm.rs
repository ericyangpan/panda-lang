//! Exercise the public CLI, emitted IR and linked program independently.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const CLI: &str = env!("CARGO_BIN_EXE_panda");
const PORTABLE: &str = include_str!("fixtures/llvm/portable.panda");

fn success(result: Output) -> Output {
    assert!(result.status.success(), "{result:?}");
    result
}

fn build(dir: &Path, input: &str) -> Command {
    let mut cmd = Command::new(CLI);
    cmd.current_dir(dir)
        .args(["build", input, "--target", "native"]);
    cmd
}

#[test]
fn llvm_ir_is_deterministic_and_does_not_require_any_toolchain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("demo.panda"), PORTABLE).unwrap();
    for output in ["first.ll", "second.ll"] {
        success(
            build(root, "demo.panda")
                .env("PATH", root)
                .args(["--emit", "llvm-ir", "-o", output])
                .output()
                .unwrap(),
        );
    }
    let ir = fs::read_to_string(root.join("first.ll")).unwrap();
    assert_eq!(ir, fs::read_to_string(root.join("second.ll")).unwrap());
    assert!(ir.contains("define i32 @main()"));
    assert!(ir.contains("@llvm.smul.with.overflow.i64"));
    assert!(ir.contains("@p_sdk_json("));
    assert!(!ir.contains("target triple"));
    assert!(!ir.contains("rustc"));
    assert!(!ir.contains("uncalled"));
    assert!(!ir.contains("double"));
    assert!(!ir.contains(root.to_str().unwrap()));
}

#[test]
fn only_llvm_is_used_and_invalid_options_preserve_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("demo.panda"),
        "fn main()\n  uses Console\n\n  do print(1.5)\n",
    )
    .unwrap();
    fs::write(root.join("keep"), "original").unwrap();
    success(
        build(root, "demo.panda")
            .env("PATH", root)
            .args(["--emit", "llvm-ir", "-o", "float.ll"])
            .output()
            .unwrap(),
    );
    let ir = fs::read_to_string(root.join("float.ll")).unwrap();
    assert!(ir.contains("@p_sdk_standard"));
    for flags in [
        &["--backend", "llvm"][..],
        &["--target", "native", "--backend", "llvm", "-o", "keep"],
        &["--target", "native", "--backend", "rust", "-o", "keep"],
        &["--target", "native", "--emit", "llvm-ir"],
        &["--emit", "llvm-ir", "-o", "keep"],
        &["--target", "native", "--emit", "object", "-o", "keep"],
    ] {
        let out = Command::new(CLI)
            .current_dir(root)
            .args(["build", "demo.panda"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
    }
    assert_eq!(fs::read_to_string(root.join("keep")).unwrap(), "original");
}

#[test]
fn gui_ir_checks_the_host_and_contains_only_reachable_bindings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/desktop/deepseek");
    let project =
        panda_lang::project::Project::open(&root, panda_lang::project::Lock::Locked).unwrap();
    let ordinary = project.llvm_build(false).unwrap();
    assert!(ordinary.contains("@p_sdk_standard"));
    assert!(!ordinary.contains("@p_window_"));
    let ir = project.llvm_build(true).unwrap();
    for symbol in ["open", "poll", "apply"] {
        assert!(ir.contains(&format!("@p_window_{symbol}(")));
    }
    assert!(!ir.contains("@p_sdk_"));
    assert!(ir.contains("@p_json_validate"));
    assert!(!ir.contains("@p_assert"));
    assert!(!ir.contains("@p_int_text"));
    assert!(!ir.contains("objc_msgSend"));
}

#[cfg(feature = "embedded-llvm")]
#[test]
fn in_process_assembler_rejects_missing_targets_and_invalid_ir_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("program.o");
    fs::write(&output, b"keep").unwrap();
    for input in ["bad IR", "define i32 @main() { ret i32 0 }"] {
        let diagnostic = panda_llvm::assemble(input, &output).unwrap_err();
        assert!(diagnostic.to_string().contains("embedded LLVM"));
        assert_eq!(fs::read(&output).unwrap(), b"keep");
    }
}

#[cfg(all(feature = "embedded-llvm", target_os = "macos"))]
#[test]
fn a_rejected_link_allows_the_next_link_in_the_same_process() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let object = root.join("program.o");
    let output = root.join("program");
    let mut link = panda_llvm::Linker::new("ld64.lld");
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    link.args([
        "-Z",
        "-arch",
        arch,
        "-platform_version",
        "macos",
        "13.0",
        "13.0",
    ])
    .arg(&object)
    .arg("-o")
    .arg(&output);
    assert!(link.run().unwrap_err().to_string().contains("program.o"));
    assert!(!output.exists());
    let ir = format!(
        "target triple = \"{arch}-apple-macosx13.0.0\"\ndefine i32 @main() {{ ret i32 0 }}\n"
    );
    panda_llvm::assemble(&ir, &object).unwrap();
    for _ in 0..2 {
        link.run().unwrap();
        assert!(Command::new(&output).status().unwrap().success());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod linked {
    use super::*;
    use std::{io::Write, os::unix::fs::symlink};

    // Expose only LLVM utilities and the OS linker to application builds.
    fn tools(dir: &Path) -> bool {
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let required: &[&str] = if cfg!(feature = "embedded-llvm") {
            &[]
        } else if cfg!(target_os = "macos") {
            &["xcrun"]
        } else {
            &["opt", "llc", "ld"]
        };
        for &tool in required {
            let Some(exe) = std::env::split_paths(&paths)
                .map(|p| p.join(tool))
                .find(|p| p.is_file())
            else {
                assert!(std::env::var_os("CI").is_none(), "CI needs {tool}");
                eprintln!("skipping linked LLVM test without {tool}");
                return false;
            };
            symlink(exe, dir.join(tool)).unwrap();
        }
        true
    }

    #[test]
    fn portable_binary_matches_the_wasm_host_without_rustc() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !tools(root) {
            return;
        }
        for source in [PORTABLE, include_str!("../examples/0.1/countdown.panda")] {
            fs::write(root.join("demo.panda"), source).unwrap();
            let reference = success(
                Command::new(CLI)
                    .current_dir(root)
                    .args(["run", "demo.panda"])
                    .output()
                    .unwrap(),
            );
            for mode in [None, Some("size"), Some("balanced"), Some("speed")] {
                let mut command = build(root, "demo.panda");
                if let Some(mode) = mode {
                    command.args(["--optimize", mode]);
                }
                let exe = root.join(format!("demo-{}", mode.unwrap_or("default")));
                success(
                    command
                        .env("PATH", root)
                        .arg("-o")
                        .arg(&exe)
                        .output()
                        .unwrap(),
                );
                let native = success(Command::new(exe).output().unwrap());
                assert_eq!(native.stdout, reference.stdout, "{mode:?}");
                assert!(native.stderr.is_empty());
            }
        }
    }

    #[test]
    fn input_validation_and_json_error_paths_match_wasm() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !tools(root) {
            return;
        }
        fs::write(
            root.join("decoder.panda"),
            include_str!("fixtures/llvm/decoder.panda"),
        )
        .unwrap();
        success(
            build(root, "decoder.panda")
                .env("PATH", root)
                .args(["-o", "decoder"])
                .output()
                .unwrap(),
        );
        for wire in [
            &br#"{"name":"\ud83d\udc3c","port":4.430e2,"popup":true,"label":null}"#[..],
            br#"{"name":"\u0000","port":-9223372036854775808,"popup":false}"#,
            br#"{"name":"a","port":9223372036854775807,"popup":true,"label":"ok"}"#,
            br#"{"name":"a","port":9223372036854775808,"popup":true}"#,
            br#"{"name":"a","port":443.1,"popup":true}"#,
            br#"{"name":"a","port":443,"popup":true,"label":false}"#,
            br#"{"name":"a","port":443,"popup":true,"extra.key":1}"#,
            br#"{"name":"a","\u006eame":"b","port":443,"popup":true}"#,
            br#"{"name":"\ud800"}"#,
            b"{}",
            b"\xf4\x90\x80\x80",
        ] {
            let input = root.join("wire");
            fs::write(&input, wire).unwrap();
            let reference = Command::new(CLI)
                .current_dir(root)
                .args(["run", "decoder.panda"])
                .stdin(fs::File::open(&input).unwrap())
                .output()
                .unwrap();
            let native = Command::new(root.join("decoder"))
                .stdin(fs::File::open(&input).unwrap())
                .output()
                .unwrap();
            assert_eq!(native.status.code(), reference.status.code(), "{wire:?}");
            assert_eq!(native.stdout, reference.stdout);
            // The CLI prefixes entry failures with the input filename.
            let expected = if reference.status.success() {
                &reference.stderr[..]
            } else {
                reference.stderr.strip_prefix(b"decoder.panda: ").unwrap()
            };
            assert_eq!(native.stderr, expected, "{}", String::from_utf8_lossy(wire));
        }
    }

    #[test]
    fn real_panda_gui_loop_with_offline_platform_events() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !tools(root) {
            return;
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let input = repo.join("examples/desktop/deepseek");
        success(
            build(root, input.to_str().unwrap())
                .env("PATH", root)
                .args([
                    "--locked", "--host", "gui", "--emit", "llvm-ir", "-o", "app.ll",
                ])
                .output()
                .unwrap(),
        );
        let mut cc = if cfg!(target_os = "macos") {
            let mut cmd = Command::new("xcrun");
            cmd.args(["--sdk", "macosx", "clang"]);
            cmd
        } else {
            Command::new("clang")
        };
        success(
            cc.current_dir(repo)
                .args([
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-Wno-override-module",
                    "-Oz",
                ])
                .arg(root.join("app.ll"))
                .args([
                    "sdk/llvm/runtime.c",
                    "sdk/llvm/rows.c",
                    "sdk/llvm/json.c",
                    "sdk/llvm/window.c",
                    "tests/fixtures/llvm/window.c",
                    "-o",
                ])
                .arg(root.join("app"))
                .output()
                .unwrap(),
        );

        let mut events = fs::File::create(root.join("events")).unwrap();
        let mut expected = String::from("home\n");
        for (host, origin) in [
            ("chat.deepseek.com", 1),
            ("a.chat.deepseek.com", 2),
            ("chat.deepseek.com.evil.org", 2),
            ("docs.example.org", 2),
            ("xn--bcher-kva.de", 2),
            ("[::1]", 0),
            ("127.0.0.1", 0),
            ("a..org", 0),
            ("a@b.org", 0),
            ("熊猫.org", 0),
            ("a.org\0", 0),
        ] {
            for scheme in ["http", "https"] {
                for port in [-1, 0, 443, 8443] {
                    for flags in 0..8 {
                        let (credentials, click, popup) =
                            (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
                        let wire = serde_json::json!({"scheme":scheme, "host":host, "port":port,
                            "credentials":credentials, "user_initiated":click, "new_window":popup});
                        writeln!(events, "{wire}").unwrap();
                        let safe = scheme == "https" && matches!(port, 0 | 443) && !credentials;
                        expected.push_str(match (safe, origin, click, popup) {
                            (true, 1, _, true) => "current\n",
                            (true, 1, _, false) => "allow\n",
                            (true, 2, true, _) => "external\n",
                            _ => "block\n",
                        });
                    }
                }
            }
        }
        writeln!(events, "reload\nclose").unwrap();
        expected.push_str("reload\nclose\n");
        drop(events);
        let run = || {
            Command::new(root.join("app"))
                .stdin(fs::File::open(root.join("events")).unwrap())
                .output()
                .unwrap()
        };
        assert_eq!(success(run()).stdout, expected.as_bytes());
        // Malformed events use the same wire paths as the full JSON codec,
        // even if a second error would sort before the first duplicate key.
        for (event, path) in [
            (r#"{"odd.key":[0 1]}"#, r#"$["odd.key"][0]"#),
            (r#"{"a":[false,42"#, "$.a[1]"),
            (r#"{"zeta":1,"a":2,"\u007aeta":3,"a":4}"#, "$.zeta"),
            (r#"{"x":[{"id":1,"id":{"other":}}]}"#, "$.x[0].id"),
        ] {
            fs::write(root.join("events"), event).unwrap();
            let output = run();
            assert_eq!(output.status.code(), Some(1), "{event}");
            assert_eq!(output.stdout, b"home\n", "{event}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!("main failed: std.json.DecodeError at {path}\n"),
                "{event}"
            );
        }
        for bytes in [
            &b"{}\n"[..],
            br#"{"host":1,"\u0068ost":2}"#,
            br#"{"host":"\ud800"}"#,
            b"\xff",
            b"\xed\xa0\x80",
            &[b'a'; 4097],
            b"external\n",
        ] {
            fs::write(root.join("events"), bytes).unwrap();
            let output = run();
            assert_eq!(output.status.code(), Some(1));
            assert_eq!(output.stdout, b"home\n");
            assert!(String::from_utf8_lossy(&output.stderr).contains("main failed: "));
        }
    }
}
