use super::*;

const PROGRAM: &str = include_str!("../../examples/0.9/features/generate.panda");
const MAIN: &str = include_str!("../../examples/0.9/features/src/main.panda");
const EXPECTED: &str = include_str!("../../examples/0.9/features/src/generated.panda");
const COMMAND: &[&str] = &["pkg", "generate", "--input", "options.json", "--json"];
const OUTPUT: &str = "src/generated.panda";

fn app(temp: &Temp) -> PathBuf {
    let dir = temp.package("features", false);
    for (path, text) in [
        ("generate.panda", PROGRAM),
        ("src/main.panda", MAIN),
        ("options.json", "{\"enabled\":true}\n"),
    ] {
        fs::write(dir.join(path), text).unwrap();
    }
    dir
}

#[test]
fn generation_is_explicit_reproducible_and_checked_across_targets() {
    use sha2::{Digest, Sha256};
    let first = Temp::new();
    let dir = app(&first);
    let output = dir.join(OUTPUT);
    panda(&dir, &["build", "--locked"], 1);
    assert!(!output.exists());
    let plan = json_output(&dir, COMMAND, 0);
    assert_eq!(plan["changed"], true);
    for step in ["generator", "input", "output"] {
        let file = dir.join(plan[step]["file"].as_str().unwrap());
        assert_eq!(
            plan[step]["sha256"],
            format!("{:x}", Sha256::digest(fs::read(file).unwrap()))
        );
    }
    let before = same_file::Handle::from_path(&output).unwrap();
    let again = json_output(&dir, COMMAND, 0);
    assert_eq!(again["changed"], false);
    assert_eq!(before, same_file::Handle::from_path(&output).unwrap());
    // Release the observation handle before the later replacement on Windows.
    drop(before);
    let second = Temp::new();
    let other = app(&second);
    assert_eq!(json_output(&other, COMMAND, 0), plan);
    for root in [&dir, &other] {
        panda(root, &["verify"], 0);
        assert_eq!(fs::read_to_string(root.join(OUTPUT)).unwrap(), EXPECTED);
        panda(root, &["build", "--locked", "-o", "app.wasm"], 0);
    }
    assert_eq!(
        fs::read(dir.join("app.wasm")).unwrap(),
        fs::read(other.join("app.wasm")).unwrap()
    );
    let want = b"logging enabled\n";
    assert_eq!(panda(&dir, &["run", "--locked"], 0).stdout, want);
    let node = Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(dir.join("app.wasm"))
        .output()
        .unwrap();
    assert!(node.status.success(), "{node:?}");
    assert_eq!(node.stdout, want);
    panda(&dir, &["build", "--locked", "--target", "native"], 0);
    let native = Command::new(
        dir.join("target/native/features")
            .with_extension(std::env::consts::EXE_EXTENSION),
    )
    .output()
    .unwrap();
    assert!(native.status.success(), "{native:?}");
    assert_eq!(native.stdout, want);
    fs::write(dir.join("options.json"), "{\"enabled\":false}").unwrap();
    // The source does not change as a side effect of ordinary operations.
    assert_eq!(panda(&dir, &["run", "--locked"], 0).stdout, want);
    let edited = json_output(&dir, COMMAND, 0);
    assert_eq!(edited["changed"], true);
    assert_eq!(edited["generator"], plan["generator"]);
    assert_ne!(edited["input"], plan["input"]);
    assert_ne!(edited["output"], plan["output"]);
    assert_eq!(
        panda(&dir, &["run", "--locked"], 0).stdout,
        b"logging disabled\n"
    );
}

#[test]
fn generator_read_bytes_uses_only_the_declared_utf8_snapshot() {
    let temp = Temp::new();
    let dir = app(&temp);
    let script = r#"use std.fs

fn main()
  fails fs.FileError
  uses FileSystem.Read, Console

  let input = try do fs.read_bytes("options.json")
  if input.get(0).value_or(-1) == 123
    do print("fn logging?() => true")
"#;
    let generator = dir.join("generate.panda");
    fs::write(&generator, script).unwrap();
    panda(&dir, COMMAND, 0);
    let output = fs::read(dir.join(OUTPUT)).unwrap();
    fs::write(dir.join("options.json"), [0xff]).unwrap();
    panda(&dir, COMMAND, 1);
    assert_eq!(fs::read(dir.join(OUTPUT)).unwrap(), output);
    fs::write(dir.join("options.json"), "{}").unwrap();
    fs::write(dir.join("secret.txt"), "{").unwrap();
    fs::write(&generator, script.replace("options.json", "secret.txt")).unwrap();
    let report = json_output(&dir, COMMAND, 1);
    assert!(
        report["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("undeclared input")
    );
    assert_eq!(fs::read(dir.join(OUTPUT)).unwrap(), output);
}

#[test]
fn generator_cannot_inherit_resources_or_catch_a_grant_violation() {
    let temp = Temp::new();
    let dir = app(&temp);
    fs::write(dir.join("secret.txt"), "fn logging?() => true").unwrap();
    let try_catch = r#"use std.fs

fn main()
  uses FileSystem.Read, Console

  match do fs.read("secret.txt")
    Err(_) -> do print("fn logging?() => true")
    Ok(text) -> do print(text)
"#;
    for (script, expected) in [
        (try_catch, "undeclared input"),
        (
            "use std.fs\n\nfn main()\n  fails fs.FileError\n  uses FileSystem.Write\n\n  try do fs.create(\"output\", data: \"text\".bytes())",
            "permits only",
        ),
        (
            "fn main()\n  fails InputError\n  uses Console\n\n  discard try do read_stdin()",
            "no stdin",
        ),
        (
            "use std.io\nfn main()\n  fails InputError\n  uses Console\n\n  discard try do io.read_line()",
            "no stdin",
        ),
        (
            "use std.net\n\nfn main()\n  fails net.NetworkError\n  uses Network\n\n  discard try do net.request(\"test\")",
            "permits only",
        ),
        (
            "fn main()\n  uses Clock, Console\n\n  do print(\"fn logging?() => true\")",
            "permits only",
        ),
    ] {
        fs::write(dir.join("generate.panda"), script).unwrap();
        let report = json_output(&dir, COMMAND, 1);
        assert!(
            report["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains(expected),
            "{report}"
        );
        assert!(!dir.join(OUTPUT).exists());
    }
    for args in [
        &["pkg", "generate"][..],
        &["pkg", "generate", "--input", "a", "--input", "b"],
        &[
            "pkg",
            "generate",
            "--input",
            "a",
            "--allow-read",
            "secret.txt",
        ],
        &["pkg", "generate", "--input", "a", "-o", "src/main.panda"],
        &[
            "pkg",
            "generate",
            "--input",
            "a",
            "--allow-create",
            "output",
        ],
    ] {
        panda(&dir, args, 2);
    }
}

#[test]
fn bounded_generation_preserves_prior_output_on_trap_or_invalid_program() {
    let temp = Temp::new();
    let dir = app(&temp);
    json_output(&dir, COMMAND, 0);
    let overflow = format!(
        "fn main()\n  uses Console\n\n  while true\n    do print(\"{}\")",
        "x".repeat(1024)
    );
    for (script, expected, path) in [
        (
            "fn main()\n  while true\n    continue",
            "fuel",
            "generate.panda",
        ),
        (
            "fn main()\n  let x = Buffer[Byte](16777216, 0)\n  discard x.length()",
            "growth",
            "generate.panda",
        ),
        (&overflow[..], "output exceeds", "generate.panda"),
        (
            "fn main()\n  uses Console\n\n  do print(\"   \")",
            "no source",
            "generated.panda",
        ),
        (
            "fn main()\n  uses Console\n\n  do print(\"fn logging?() => 42\")",
            "Bool",
            "generated.panda",
        ),
        (
            "fn main()\n  uses Console\n\n  do print(\"fn unused?() => true\")",
            "unknown function",
            "main.panda",
        ),
        (
            "fn main()\n  uses Console\n\n  do print(\"do print(100)\")",
            "top-level",
            "generated.panda",
        ),
        (
            "fn main()\n  uses Console\n\n  do print(\"fn logging?() => true\")\n  assert(false)",
            "only tests",
            "generate.panda",
        ),
        (
            "fn main()\n  fails Bounds\n  uses Console\n\n  do print(\"fn logging?() => true\")\n  fail Bounds",
            "main failed: Bounds",
            "generate.panda",
        ),
    ] {
        fs::write(dir.join("generate.panda"), script).unwrap();
        let report = json_output(&dir, COMMAND, 1);
        let d = &report["diagnostics"][0];
        assert!(
            d["message"].as_str().unwrap().contains(expected),
            "{report}"
        );
        assert!(
            d["primary"]["file"].as_str().unwrap().ends_with(path),
            "{report}"
        );
        assert_eq!(fs::read_to_string(dir.join(OUTPUT)).unwrap(), EXPECTED);
    }
    fs::write(dir.join("generate.panda"), PROGRAM).unwrap();
    fs::write(dir.join("options.json"), "{\"enabled\":0}").unwrap();
    let report = json_output(&dir, COMMAND, 1);
    assert!(report.to_string().contains("$.enabled"), "{report}");
    assert_eq!(fs::read_to_string(dir.join(OUTPUT)).unwrap(), EXPECTED);
}

#[test]
fn generation_protects_paths_lock_and_edited_source() {
    let temp = Temp::new();
    let dir = app(&temp);
    for name in [
        "../options.json",
        "src/main.panda",
        "/options.json",
        "..\\input.json",
        "Panda.lock",
        "generate.panda",
        "Panda.toml",
        "Options.json",
    ] {
        json_output(&dir, &["pkg", "generate", "--input", name, "--json"], 1);
        assert!(!dir.join(OUTPUT).exists());
    }
    fs::write(dir.join("options.json"), vec![b'x'; 1024 * 1024 + 1]).unwrap();
    let report = json_output(&dir, COMMAND, 1);
    assert!(report.to_string().contains("1048576"));
    fs::write(dir.join("options.json"), "{\"enabled\":false}").unwrap();
    for original in [
        "fn logging?() => true\n".to_owned(),
        format!("{EXPECTED}# edited\n"),
    ] {
        fs::write(dir.join(OUTPUT), &original).unwrap();
        let report = json_output(&dir, COMMAND, 1);
        assert!(report.to_string().contains("edited source"), "{report}");
        assert_eq!(fs::read_to_string(dir.join(OUTPUT)).unwrap(), original);
    }
    fs::write(dir.join(OUTPUT), EXPECTED).unwrap();
    fs::write(dir.join("Panda.lock"), "stale").unwrap();
    let report = json_output(&dir, COMMAND, 1);
    assert!(report.to_string().contains("stale lockfile"));
    assert_eq!(fs::read_to_string(dir.join("Panda.lock")).unwrap(), "stale");
    assert_eq!(fs::read_to_string(dir.join(OUTPUT)).unwrap(), EXPECTED);
}

#[cfg(unix)]
#[test]
fn generation_rejects_symlinked_scripts_inputs_and_outputs() {
    use std::os::unix::fs::symlink;
    for name in ["generate.panda", "options.json", OUTPUT] {
        let temp = Temp::new();
        let dir = app(&temp);
        let file = dir.join(name);
        let outside = temp.0.join("outside");
        if file.exists() {
            fs::rename(&file, &outside).unwrap()
        } else {
            fs::write(&outside, EXPECTED).unwrap()
        }
        let before = fs::read(&outside).unwrap();
        symlink(&outside, &file).unwrap();
        json_output(&dir, COMMAND, 1);
        assert_eq!(fs::read(&outside).unwrap(), before);
        assert!(file.is_symlink());
    }
}

#[test]
fn host_byte_budget_counts_repeated_reads_of_the_same_snapshot() {
    let temp = Temp::new();
    let dir = app(&temp);
    fs::write(dir.join("options.json"), vec![b'x'; 1024 * 1024]).unwrap();
    fs::write(
        dir.join("generate.panda"),
        r#"use std.fs

fn main()
  fails fs.FileError
  uses FileSystem.Read

  while true
    discard try do fs.read("options.json")
"#,
    )
    .unwrap();
    let r = json_output(&dir, COMMAND, 1);
    assert!(r.to_string().contains("host data budget exceeded"), "{r}");
    assert!(!dir.join(OUTPUT).exists());
}
