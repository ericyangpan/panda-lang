use panda_lang::{Code, check, compile};
use std::{fs, process::Command};

#[test]
fn script_visibility_points_to_the_declaration_instead_of_executable_code() {
    for qualifier in ["pub", "pkg"] {
        let source = format!("{qualifier} fn main() => ()\n");
        let entry = check(&source).unwrap_err();
        assert_eq!(entry.code, Code::ENTRY);
        assert!(entry.message.contains("private") && entry.message.contains("main"));
        for declaration in [
            "fn ready?() => true",
            "type Item\n  tag: Int",
            "alias Id = Int",
        ] {
            let source = format!("{qualifier} {declaration}\nfn main() => ()\n");
            let issue = check(&source).unwrap_err();
            assert_eq!(issue.code, Code::SYNTAX, "{source}\n{issue:?}");
            assert_eq!(&source[issue.span.start..issue.span.end], qualifier);
            assert!(issue.message.contains("package") && issue.message.contains("single-file"));
        }
    }
    check("fn main()\n  forbids HeapAlloc\n\n  ()\n").unwrap();
    let issue = check("fn main() -> Int => 0\n").unwrap_err();
    assert!(issue.message.contains("forbids"));
    assert!(
        check("do print(1)\n")
            .unwrap_err()
            .message
            .contains("top-level execution")
    );
}

#[test]
fn entry_contract_is_checked_before_execution() {
    for (source, code) in [
        ("do print(1)", "E0205"),
        ("fn main()\n  ()\ndo print(2)", "E0205"),
        ("x = 1\nfn main()\n  ()", "E0205"),
        ("fn main(_ n: Int)\n  ()", "E0205"),
        ("fn main() -> Int\n  1", "E0205"),
        ("fn main()\n  ()\nfn main()\n  ()", Code::DUPLICATE.0),
        ("fn main()\n  do print(1)", Code::EFFECT.0),
        ("fn main()\n  uses Console\n  print(1)", Code::MARKER.0),
        ("fn main()\n  fail Overflow", Code::PROPAGATION.0),
    ] {
        let err = check(source).unwrap_err();
        assert_eq!(err.code.0, code, "{source}\n{err:?}");
        assert!(source.get(err.span.start..err.span.end).is_some());
    }
    for library in ["", "fn helper()\n  ()"] {
        check(library).unwrap();
        assert_eq!(compile(library).unwrap_err().code.0, "E0205");
    }
}

#[test]
fn packages_run_only_their_own_entry_and_never_during_tests() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cli = |args: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_panda"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args:?} {out:?}");
        out
    };
    cli(&["init", "libdemo", "--lib"], true);
    cli(&["verify", "libdemo"], true);
    for args in [
        vec!["run", "libdemo"],
        vec!["build", "libdemo"],
        vec!["build", "libdemo", "--target", "native"],
        vec!["run", "libdemo", "--profile", "memory"],
    ] {
        let out = cli(&args, false);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("an executable requires"),
            "{out:?}"
        );
    }
    fs::write(
        root.join("libdemo/src/main.panda"),
        "fn main()\n  uses Console\n\n  do print(999)\n",
    )
    .unwrap();
    cli(&["init", "demo"], true);
    fs::write(root.join("demo/Panda.toml"),"[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nlibdemo = { path = \"../libdemo\", version = \"^0.1\" }\n").unwrap();
    let entry = root.join("demo/src/main.panda");
    fs::write(&entry, "fn main()\n  uses Console\n\n  do print(12345)\n").unwrap();
    cli(&["pkg", "lock", "demo"], true);
    for command in ["check", "test", "verify", "doc"] {
        let out = cli(&[command, "demo"], true);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!text.contains("12345") && !text.contains("999"), "{out:?}");
    }
    assert_eq!(cli(&["run", "demo"], true).stdout, b"12345\n");
    fs::write(&entry, "pub fn main()\n  ()\n").unwrap();
    let out = cli(&["check", "demo", "--json"], false);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["diagnostics"][0]["code"], "E0205");
    assert_eq!(report["diagnostics"][0]["primary"]["startByte"], 7);
}
