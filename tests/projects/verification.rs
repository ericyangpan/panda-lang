use super::*;

#[test]
fn help_and_parser_share_the_documented_command_set() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let help = String::from_utf8(panda(&app, &["--help"], 0).stdout).unwrap();
    let commands: Vec<_> = help
        .lines()
        .filter_map(|line| line.strip_prefix("  ")?.split_whitespace().next())
        .collect();
    let documented: Vec<_> = include_str!("../../docs/tooling/cli.md")
        .lines()
        .skip_while(|s| !s.starts_with("| Group | Command |"))
        .take_while(|s| s.starts_with("| "))
        .filter(|s| s.starts_with("| ") && s.contains(" | `"))
        .map(|s| s.split('`').nth(1).unwrap())
        .collect();
    assert_eq!(commands.len(), 18);
    assert_eq!(commands, documented);
    for cmd in commands {
        let usage = panda(&app, &[cmd, "--help"], 0);
        assert_eq!(usage.stdout, panda(&app, &["help", cmd], 0).stdout);
        assert!(
            usage
                .stdout
                .starts_with(format!("Usage: panda {cmd}").as_bytes())
        );
    }
    for sub in [
        "add", "update", "fetch", "remove", "lock", "pack", "bind", "generate",
    ] {
        assert_eq!(
            panda(&app, &["pkg", sub, "--help"], 0).stdout,
            panda(&app, &["help", "pkg", sub], 0).stdout
        );
    }
    for args in [
        &["new", "unused"][..],
        &["ci"],
        &["add", "lib", "--path", "../lib"],
        &["remove", "lib"],
        &["lock"],
        &["refs", "square"],
        &["callers", "square"],
        &["impact", "square"],
        &["inspect", "square", "--impact", "--refs"],
        &["diff", "--contracts", "."],
        &["diff", "--against", "."],
        &["fmt", "--check"],
        &["fix", "--check"],
        &["fix", "--safe"],
        &["verify", "--fix"],
        &["verify", "--host"],
        &["verify", "--host", "native"],
        &["verify", "--host", "batch", "--host", "serve"],
        &["check", "--host", "serve"],
        &["pkg"],
        &["pkg", "update"],
        &["generate", "--input", "options.json"],
    ] {
        panda(&app, args, 2);
    }
    let diff = json_output(
        &temp.0,
        &["diff", "demo", "--project", "demo", "--locked", "--json"],
        0,
    );
    assert_eq!(diff["changes"], json!([]));
    panda(
        &temp.0,
        &["inspect", "square", "--project", "demo", "--refs"],
        0,
    );
}

#[test]
fn standalone_commands_and_project_discovery_use_the_same_source_extension() {
    let temp = Temp::new();
    let app = temp.package("adopted.pnd", false);
    let original = "fn main()\n  uses Console\n\n  do   print(42)";
    for name in [
        "alternate.pd",
        "alternate.pnd",
        "alternate.pandai",
        "alternate.pandao",
        "alternate.PANDA",
        "alternate",
        "alternate.txt",
    ] {
        let path = app.join("src").join(name);
        fs::write(&path, original).unwrap();
        for cmd in ["check", "lint", "fmt", "fix"] {
            let report = json_output(&app.join("src"), &[cmd, name, "--json"], 1);
            let error = &report["diagnostics"][0];
            assert_eq!(error["code"], "E0001");
            assert_eq!(error["primary"]["file"], name);
            assert!(error["message"].as_str().unwrap().contains(".panda"));
        }
        for cmd in ["build", "run"] {
            let out = panda(&app.join("src"), &[cmd, name], 1);
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8_lossy(&out.stderr).contains(".panda"));
        }
        assert!(!path.with_extension("wasm").exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        if name == "alternate.PANDA" {
            panda(&app, &["verify"], 1);
            fs::remove_file(path).unwrap();
        }
    }
    panda(&temp.0, &["verify", "adopted.pnd"], 0);
    panda(&app, &["fmt"], 0);
    assert_eq!(
        fs::read_to_string(app.join("src/alternate.pnd")).unwrap(),
        original
    );
    fs::write(app.join("src/valid.panda"), original).unwrap();
    panda(&app, &["check"], 1); // A script is only valid in the root main module.
    panda(&app, &["check", "src/valid.panda"], 0);
}

#[test]
fn lowercase_arguments_cannot_edit_or_run_uppercase_sources() {
    let temp = Temp::new();
    let path = temp.0.join("file.PANDA");
    let original = "fn main()\n  uses Console\n\n  do   print(42)";
    fs::write(&path, original).unwrap();
    for cmd in ["check", "lint", "fmt", "fix", "build", "run"] {
        let out = panda(&temp.0, &[cmd, "file.panda"], 1);
        if temp.0.join("file.panda").exists() {
            assert!(String::from_utf8_lossy(&out.stderr).contains(".panda extension"));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
    assert!(!temp.0.join("file.wasm").exists());
}

#[test]
fn missing_option_values_never_consume_flags_or_write_files() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lock = app.join("Panda.lock");
    fs::write(&lock, "# stale\n").unwrap();
    fs::write(app.join("--locked"), "keep").unwrap();
    for args in [
        &["build", "-o", "--locked"][..],
        &["build", "-o", "--help"],
        &["doc", "-o", "--json"],
        &["doc", "-o", "--"],
        &["doc", "-o", ""],
        &["build", "--target", "-o", "out"],
        &["run", "--profile", "--no-last-use"],
        &["inspect", "square", "--project", "--locked"],
        &["pkg", "add", "lib", "--path", "--version", "*"],
        &["pkg", "add", "lib", "--version", "--path", "../lib"],
    ] {
        let output = panda(&app, args, 2);
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("missing"),
            "{args:?}"
        );
    }
    assert_eq!(fs::read_to_string(lock).unwrap(), "# stale\n");
    assert_eq!(fs::read_to_string(app.join("--locked")).unwrap(), "keep");
    for name in ["--help", "--json", "--", "out", "target"] {
        assert!(!app.join(name).exists(), "{name}");
    }
    panda(&app, &["doc", "--json", "-o", "./--json"], 0);
    let doc: Value = serde_json::from_slice(&fs::read(app.join("--json")).unwrap()).unwrap();
    assert_eq!(doc["package"], "demo");
}

#[test]
fn verify_shares_one_locked_project_and_runs_only_root_tests() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("lib", true);
    fs::write(
        dep.join("src/math/square_test.panda"),
        "fn test_bad()\n    assert(false)",
    )
    .unwrap();
    edit_dependency(&app, "lib", Some(("../lib", "*"))).unwrap();
    let success = json_output(&temp.0, &["verify", "demo", "--json"], 0);
    assert_eq!(success["ok"], true);
    assert_eq!(success["diagnostics"], json!([]));
    for stage in ["check", "lint", "test"] {
        assert_eq!(success["stages"][stage]["status"], "passed");
    }
    assert_eq!(
        success["tests"],
        json_output(&temp.0, &["test", "demo", "--locked", "--json"], 0)["tests"]
    );
    let lock = app.join("Panda.lock");
    let locked = fs::read(&lock).unwrap();
    fs::write(
        dep.join("src/math/square_test.panda"),
        "fn test_bad()\n  assert(true)\n",
    )
    .unwrap();
    for missing in [false, true] {
        if missing {
            fs::remove_file(&lock).unwrap();
        }
        let failure = json_output(&app, &["verify", "--json"], 1);
        assert_eq!(failure["ok"], false);
        assert_eq!(failure["stages"]["check"]["status"], "failed");
        for stage in ["lint", "test"] {
            assert_eq!(
                failure["stages"][stage],
                json!({"status":"blocked","prerequisite":"check"})
            );
        }
        assert_eq!(failure["tests"], json!([]));
        assert!(
            failure["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains("panda pkg lock")
        );
        if missing {
            assert!(!lock.exists());
        } else {
            assert_eq!(fs::read(&lock).unwrap(), locked);
        }
    }
    panda(&app, &["pkg", "lock"], 0);
    panda(&app, &["verify"], 0);
    assert!(!app.join("target").exists());
}

#[test]
fn verify_checks_the_requested_worker_host_without_invoking_main() {
    let temp = Temp::new();
    let app = temp.package("worker", false);
    let path = app.join("src/main.panda");
    let lock = app.join("Panda.lock");
    let original = fs::read(&lock).unwrap();
    let batch = "fn main()\n  uses Console\n\n  do print(42)\n";
    let serve = r#"use std.http

fn main()
  fails http.HttpError
  uses Http

  try do http.respond(status: 200, body: "ok", content_type: "text/plain")
"#;
    for (source, selected, other, required) in [
        (batch, "batch", "serve", "Http"),
        (serve, "serve", "batch", "Console"),
    ] {
        fs::write(&path, source).unwrap();
        let plain = json_output(&app, &["verify", "--json"], 0);
        assert!(plain.get("host").is_none());
        let mut report = json_output(&app, &["verify", "--host", selected, "--json"], 0);
        assert_eq!(
            report.as_object_mut().unwrap().remove("host"),
            Some(json!(selected))
        );
        assert_eq!(report, plain);
        let report = json_output(&app, &["verify", "--json", "--host", other], 1);
        let diagnostic = &report["diagnostics"][0];
        assert_eq!(report["host"], other);
        assert_eq!(diagnostic["code"], "E0205");
        assert_eq!(diagnostic["host"], other);
        assert_eq!(diagnostic["requiredEffects"], json!([required]));
        assert_eq!(
            diagnostic["primary"]["startByte"],
            source.find("main").unwrap()
        );
        assert_eq!(report["stages"]["check"]["status"], "failed");
        assert_eq!(report["stages"]["lint"]["status"], "blocked");
        assert_eq!(report["stages"]["test"]["status"], "blocked");
        assert_eq!(report["tests"], json!([]));
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
    fs::write(&path, "use std.time\n\nfn main()\n  fails time.ClockError\n  uses Console, Clock\n\n  do print(try do time.unix_millis())\n").unwrap();
    json_output(&app, &["verify", "--json"], 0);
    let report = json_output(&app, &["verify", "--host", "batch", "--json"], 1);
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["declaredEffects"], json!(["Clock", "Console"]));
    let failure = panda(&app, &["batch"], 1);
    assert!(
        String::from_utf8(failure.stderr)
            .unwrap()
            .contains(diagnostic["message"].as_str().unwrap())
    );
    assert_eq!(fs::read(&lock).unwrap(), original);
    fs::remove_file(&lock).unwrap();
    let stale = json_output(&app, &["verify", "--host", "batch", "--json"], 1);
    assert_eq!(stale["host"], "batch");
    assert_eq!(stale["diagnostics"][0]["code"], "E0001");
    assert!(!lock.exists());
    let library = temp.package("library", true);
    json_output(&library, &["verify", "--json"], 0);
    let missing = json_output(&library, &["verify", "--host", "serve", "--json"], 1);
    assert_eq!(missing["diagnostics"][0]["code"], "E0205");
}

#[test]
fn verify_retains_independent_failures_without_writing_or_running_the_script() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let messy =
        "# 🐼\nfn main()\n  uses Console\n\n  do   print(777)\nfn test_result()\n  assert(false)\n";
    fs::write(&main, messy).unwrap();
    let lint = json_output(&app, &["lint", "--json"], 1);
    let report = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(report["diagnostics"], lint["diagnostics"]);
    assert_eq!(report["diagnostics"][0]["code"], "E0905");
    assert_eq!(
        report["diagnostics"][0]["primary"]["startByte"],
        messy.find("   ").unwrap() + 1
    );
    assert_eq!(report["stages"]["check"]["status"], "passed");
    assert_eq!(report["stages"]["lint"]["status"], "failed");
    assert_eq!(report["stages"]["test"]["status"], "failed");
    assert_eq!(report["tests"][0]["passed"], false);
    assert_eq!(fs::read_to_string(&main).unwrap(), messy);
    fs::write(&main, messy.replace("false", "true")).unwrap();
    let report = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(report["stages"]["test"]["status"], "passed");
    assert_eq!(report["ok"], false);
    panda(&app, &["fmt"], 0);
    panda(&app, &["verify"], 0);

    fs::write(&main, "fn main()\n  uses Console\n\n  do print(unknown)").unwrap();
    let report = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 2);
    assert_eq!(report["diagnostics"][0]["code"], "E0201");
    assert_eq!(report["diagnostics"][1]["code"], "E0905");
    assert_eq!(report["stages"]["lint"]["status"], "blocked");
    assert_eq!(report["stages"]["test"]["status"], "blocked");
    assert_eq!(report["tests"], json!([]));
    fs::write(&main, "fn test_wrong() -> Int\n  1\n").unwrap();
    let report = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(report["stages"]["test"]["status"], "failed");
    assert_eq!(report["diagnostics"][0]["code"], "E1001");
    fs::write(&main, "fn main()\n  uses Console\n\n  do print(777)\n").unwrap();
    fs::remove_file(app.join("src/math/square_test.panda")).unwrap();
    let report = json_output(&app, &["verify", "--json"], 0);
    assert_eq!(report["stages"]["test"]["status"], "skipped");
    assert!(report["stages"]["test"]["reason"].is_string());
}

#[test]
fn fix_removes_unused_collection_imports_without_changing_the_program() {
    let temp = Temp::new();
    let path = temp.0.join("script.panda");
    let empty = "fn main()\n  ()\n";
    let lookup = "fn main()\n  discard lower_bound([1], 1)\n";
    for (imports, body, kept) in [
        ("use std.collections\n\n", empty, ""),
        ("use std.collections\n  Ordered\n  sorted\n\n", empty, ""),
        (
            "use std.collections\n  Ordered\n  lower_bound\n  sorted\n\n",
            lookup,
            "use std.collections\n  lower_bound\n\n",
        ),
    ] {
        let source = format!("{imports}{body}");
        let expected = format!("{kept}{body}");
        let before = panda_lang::compile(&source).unwrap();
        assert_eq!(before, panda_lang::compile(&expected).unwrap());
        fs::write(&path, &source).unwrap();
        let preview = json_output(&temp.0, &["fix", "script.panda", "--dry-run", "--json"], 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        let applied = json_output(&temp.0, &["fix", "script.panda", "--json"], 0);
        assert_eq!(applied["edits"], preview["edits"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    }

    let app = temp.package("app", false);
    let main = app.join("src/main.panda");
    fs::write(&main, format!("use std.collections\n\n{empty}")).unwrap();
    let build = || {
        panda(&app, &["build", "-o", "program.wasm"], 0);
        fs::read(app.join("program.wasm")).unwrap()
    };
    let before = build();
    panda(&app, &["fix"], 0);
    assert_eq!(fs::read_to_string(main).unwrap(), empty);
    assert_eq!(before, build());
}

#[test]
fn fix_combines_layout_import_and_marker_repairs_while_fmt_only_formats() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "data"),
        "pub type State\n  Ready\n  Waiting\n",
    )
    .unwrap();
    let main = app.join("src/main.panda");
    let source = "use math.square  # keep 🐼\nuse data.State\nfn one() -> Int\n    1\nfn main()\n  uses Console\n\n  match Ready\n    Ready -> do print(do one())\n    Waiting -> ()";
    fs::write(&main, source).unwrap();
    let preview = json_output(&app, &["fix", "--dry-run", "--json"], 0);
    assert_eq!(fs::read_to_string(&main).unwrap(), source);
    assert_eq!(preview["preview"], true);
    assert_eq!(
        preview["edits"],
        json_output(&app, &["fix", "--json"], 0)["edits"]
    );
    let expected = "# keep 🐼\nuse data.State\nfn one() -> Int\n  1\nfn main()\n  uses Console\n\n  match Ready\n    Ready -> do print(one())\n    Waiting -> ()\n";
    assert_eq!(fs::read_to_string(&main).unwrap(), expected);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"1\n");
    panda(&app, &["verify"], 0);
    assert_eq!(json_output(&app, &["fix", "--json"], 0)["edits"], json!([]));
    fs::write(&main, source).unwrap();
    panda(&app, &["fmt"], 0);
    assert_eq!(
        fs::read_to_string(main).unwrap(),
        format!("{}\n", source.replace("    1", "  1"))
    );
    panda(&app, &["check"], 1);
}

#[test]
fn fix_removes_only_the_redundant_marker_on_result_queries() {
    let temp = Temp::new();
    let path = temp.0.join("status.panda");
    let source = r#"fn main()
  fails Bounds
  uses Console

  let item = 1 + 2
  discard do item.ok?()
  discard do (do read_stdin()).err?()
  discard try do Some(1).require(Bounds)
  discard (do 1d.divide(8, scale: 2, rounding: HalfEven)).ok?()
"#;
    fs::write(&path, source).unwrap();
    let check = json_output(&temp.0, &["check", "status.panda", "--json"], 1);
    assert_eq!(check["diagnostics"][0]["code"], "E0503");
    let preview = json_output(&temp.0, &["fix", "status.panda", "--dry-run", "--json"], 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let applied = json_output(&temp.0, &["fix", "status.panda", "--json"], 0);
    assert_eq!(preview["edits"], applied["edits"]);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        source
            .replace("discard do ", "discard ")
            .replace("try do ", "try ")
            .replace("(do 1d.", "(1d.")
    );
    panda(&temp.0, &["check", "status.panda"], 0);
}

#[test]
fn lint_and_check_report_disjoint_findings_and_verify_combines_them_once() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    for (source, compiler_code, codes) in [
        (
            "fn main()\n  uses Console\n\n  do print(unknown)\n",
            "E0201",
            vec![],
        ),
        (
            "fn main()\n  uses Console\n\n  do   print(unknown)\n",
            "E0201",
            vec!["E0905"],
        ),
        (
            "fn update()\n  fails Overflow\n  try missingValue += 1\n",
            "E0201",
            vec![],
        ),
        (
            "use math.square\nfn main()\n  let badName = unknown\n",
            "E0201",
            vec!["E0901"],
        ),
        (
            "use missing.name\nfn badName(_ rawInput: Int)\n  uses Console\n  ()\n",
            "E0204",
            vec!["E0901", "E0901"],
        ),
    ] {
        fs::write(&main, source).unwrap();
        let check = json_output(&app, &["check", "--json"], 1);
        let lint = json_output(&app, &["lint", "--json"], 1);
        let verify = json_output(&app, &["verify", "--json"], 1);
        let compiler = check["diagnostics"].as_array().unwrap();
        assert_eq!(compiler.len(), 1);
        assert_eq!(compiler[0]["code"], compiler_code);
        assert_eq!(lint["ok"], false);
        assert_eq!(lint["status"], "blocked");
        assert_eq!(lint["prerequisite"], "check");
        let conventions = lint["diagnostics"].as_array().unwrap();
        assert_eq!(
            conventions
                .iter()
                .map(|d| d["code"].as_str().unwrap())
                .collect::<Vec<_>>(),
            codes
        );
        assert_eq!(
            verify["diagnostics"],
            json!([compiler.as_slice(), conventions.as_slice()].concat())
        );
        assert_eq!(
            verify["stages"]["lint"],
            json!({"status":"blocked","prerequisite":"check"})
        );
        assert_eq!(verify["tests"], json!([]));
        let text = panda(&app, &["lint"], 1);
        assert!(text.stdout.is_empty());
        let message = String::from_utf8(text.stderr).unwrap();
        assert!(message.contains("blocked") && message.contains("panda check"));
        assert!(!message.contains(compiler[0]["code"].as_str().unwrap()));
        assert_eq!(fs::read_to_string(&main).unwrap(), source);
    }
}

#[test]
fn broken_syntax_preserves_path_and_parseable_module_lints_with_local_offsets() {
    let temp = Temp::new();
    let app = temp.package("DemoApp", false);
    rename_package(&app, "DemoApp");
    let dep = temp.package("dep", true);
    fs::write(dep.join("src/math/square.panda"), "fn badDep()\n    ()\n").unwrap();
    edit_dependency(&app, "dep", Some(("../dep", "*"))).unwrap();
    fs::write(app.join("src/BrokenFile.panda"), "fn unfinished(").unwrap();
    let source = "# 🐼\nfn main()\n  let badName = if true\n      1\n  else\n      2\n";
    fs::write(app.join("src/main.panda"), source).unwrap();
    let lint = json_output(&app, &["lint", "--locked", "--json"], 1);
    assert_eq!(lint["status"], "blocked");
    let errors = lint["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 4);
    assert_eq!(errors[0]["name"], "DemoApp");
    assert_eq!(errors[1]["name"], "BrokenFile");
    assert_eq!(errors[2]["name"], "badName");
    assert_eq!(
        errors[2]["primary"]["startByte"],
        source.find("badName").unwrap()
    );
    assert!(
        errors[2]["primary"]["file"]
            .as_str()
            .unwrap()
            .ends_with("main.panda")
    );
    assert_eq!(errors[3]["code"], "E0905");
    let verify = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(verify["diagnostics"][0]["code"], "E0100");
    assert_eq!(&verify["diagnostics"].as_array().unwrap()[1..], errors);
}

#[cfg(unix)]
#[test]
fn single_file_readers_follow_links_but_edits_refuse_them() {
    let temp = Temp::new();
    let source = temp.0.join("source.panda");
    fs::write(&source, "fn main()\n  uses Console\n\n  do print(7)\n").unwrap();
    std::os::unix::fs::symlink(&source, temp.0.join("alias.panda")).unwrap();
    fs::write(
        temp.0.join("other.txt"),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("other.txt", temp.0.join("other.panda")).unwrap();
    for cmd in ["check", "lint"] {
        panda(&temp.0, &[cmd, "alias.panda"], 0);
        panda(&temp.0, &[cmd, "other.panda"], 1);
    }
    for cmd in ["fmt", "fix"] {
        panda(&temp.0, &[cmd, "alias.panda"], 1);
    }
    fs::write(&source, b"#x\n\xff").unwrap();
    let check = json_output(&temp.0, &["check", "alias.panda", "--json"], 1);
    assert_eq!(check["diagnostics"][0]["primary"]["startByte"], 3);
    assert_eq!(
        json_output(&temp.0, &["lint", "alias.panda", "--json"], 1),
        check
    );
}

#[test]
fn blocked_lint_checks_each_declaration_but_skips_updates() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for source in [
        "fn f(_ badName: Int)\n  mut badName = 1\n  badName = 2\n",
        "fn f(_ badName: Int, _ badName: Int)\n  ()\n",
        "fn f(_ badName: Int)\n  for badName in [1]\n    ()\n",
    ] {
        fs::write(app.join("src/main.panda"), source).unwrap();
        let lint = json_output(&app, &["lint", "--json"], 1);
        assert_eq!(lint["status"], "blocked");
        let errors = lint["diagnostics"].as_array().unwrap();
        assert_eq!(errors.len(), 2, "{source}");
        for (error, (start, name)) in errors.iter().zip(source.match_indices("badName")) {
            assert_eq!(error["code"], "E0901");
            assert_eq!(error["primary"]["startByte"], start);
            assert_eq!(error["primary"]["endByte"], start + name.len());
        }
        let verify = json_output(&app, &["verify", "--json"], 1);
        let diagnostics = verify["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics[0]["code"], "E0202");
        assert_eq!(&diagnostics[1..], errors);
    }
}

#[test]
fn naming_requires_a_stem_even_with_an_allowed_suffix() {
    let temp = Temp::new();
    fs::write(temp.0.join("example.panda"), "fn _?()\n  true\n").unwrap();
    let report = json_output(&temp.0, &["lint", "example.panda", "--json"], 1);
    assert_eq!(report["diagnostics"][0]["code"], "E0901");
    assert_eq!(report["diagnostics"][0]["name"], "_?");
}

#[test]
fn assertion_outcomes_are_per_case_and_cannot_be_caught_as_failures() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let helper = app.join("src/helper.panda");
    let code = "# 🐼\nfn checked(_ n: Int)\n  fails Overflow\n  assert(n == 7)\n  fail Overflow\n";
    fs::write(&helper, code).unwrap();
    fs::write(&main,"fn test_false()\n  assert(true)\n  match checked(5)\n    Ok(_) -> assert(true)\n    Err(_) -> assert(true)\n\nfn test_unchecked()\n  if false\n    assert(true)\n\nfn recurse() => recurse()\n\nfn test_trap()\n  assert(true)\n  recurse()\n\nfn test_helper()\n  match checked(7)\n    Ok(_) -> ()\n    Err(_) -> ()\n\nfn test_after()\n  assert(true)\n  assert(true)\n\nfn main()\n  uses Console\n\n  do print(123)\n").unwrap();
    let report = json_output(&app, &["test", "--json"], 1);
    let tests = report["tests"].as_array().unwrap();
    assert!(report["diagnostics"].as_array().unwrap().is_empty());
    for (i, (status, count)) in [
        ("assertionFailed", 2),
        ("unchecked", 0),
        ("trap", 1),
        ("passed", 1),
        ("passed", 2),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(tests[i]["status"], status, "{report}");
        assert_eq!(tests[i]["assertions"], count);
        assert_eq!(tests[i]["passed"], status == "passed");
    }
    let failure = &tests[0]["failureLocation"];
    assert!(failure["file"].as_str().unwrap().ends_with("helper.panda"));
    let start = failure["startByte"].as_u64().unwrap() as usize;
    let end = failure["endByte"].as_u64().unwrap() as usize;
    assert_eq!(&code[start..end], "assert(n == 7)");
    assert_eq!(tests[0]["expression"], &code[start..end]);
    assert_eq!(
        json_output(&app, &["verify", "--json"], 1)["tests"],
        report["tests"]
    );
    assert_eq!(panda(&app, &["run"], 0).stdout, b"123\n");
    panda(&app, &["build", "--locked"], 0);
    let bytes = fs::read(app.join("target/wasm/demo.wasm")).unwrap();
    assert!(
        !bytes
            .windows(b"panda.test".len())
            .any(|w| w == b"panda.test")
    );
}

#[test]
fn production_paths_cannot_invoke_test_only_helpers_or_assertions() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    for source in [
        "fn main() => assert(true)\n",
        "fn helper() => assert(true)\nfn test_ok() => helper()\nfn main() => helper()\n",
        "fn helper() => assert(true)\nfn wrapper() => helper()\nfn test_ok() => wrapper()\npub fn api() => wrapper()\n",
        "fn test_ok() => assert(true)\nfn main() => test_ok()\n",
        "fn main()\n  let run = fn() => assert(true)\n  run()\n",
    ] {
        fs::write(&main, source).unwrap();
        let check = json_output(&app, &["check", "--json"], 1);
        assert_eq!(check["diagnostics"][0]["code"], "E0206", "{source}");
        let report = json_output(&app, &["verify", "--json"], 1);
        assert_eq!(report["stages"]["test"]["status"], "blocked");
        assert_eq!(report["tests"], json!([]));
        panda(&app, &["build"], 1);
    }
    let legacy = "# 🐼\nfn test_ok() -> Bool\n  if true\n    true\n  else\n    false\n";
    fs::write(&main, legacy).unwrap();
    let error = json_output(&app, &["test", "--json"], 1)["diagnostics"][0].clone();
    assert_eq!(error["code"], "E1001");
    assert_eq!(error["primary"]["startByte"], legacy.find("Bool").unwrap());
    assert_eq!(
        error["primary"]["endByte"],
        legacy.find("Bool").unwrap() + 4
    );
    assert!(error.get("suggestions").is_none());
    panda(&app, &["fix"], 0);
    assert_eq!(fs::read_to_string(main).unwrap(), legacy);
}

#[test]
fn test_properties_generate_shrink_and_replay_an_exact_case() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("src/main.panda");
    let source = r#"fn test_sign(x: Int, unused: Bool)
  if x > 9
    assert(x < 10)
  else
    assert(true)

fn test_truth(a: Bool, b: Bool)
  assert(a == a and b == b)

fn test_law(x: Int)
  match (x % 2)
    Ok(r) -> assert(r == 0 or r == 1)
    Err(_) -> assert(false)
"#;
    fs::write(&file, source).unwrap();
    let generated = || {
        json_output(
            &app,
            &["test", "--json", "--seed", "18446744073709551615"],
            1,
        )
    };
    let run = generated();
    assert_eq!(run, generated());
    let failed = &run["tests"][0];
    assert_eq!(failed["kind"], "property");
    assert_eq!(failed["generatorVersion"], 1);
    assert_eq!(failed["seed"], "18446744073709551615");
    assert_eq!(failed["status"], "assertionFailed");
    assert_eq!(failed["expression"], "assert(x < 10)");
    assert_eq!(failed["originalInput"][0], i64::MAX.to_string());
    assert_eq!(failed["counterexample"], json!(["10", "false"]));
    assert_eq!(failed["replay"], "demo.test_sign=10,false");
    assert_eq!(run["tests"][1]["caseCount"], 4);
    assert_eq!(run["tests"][1]["assertions"], 4);
    assert_eq!(run["tests"][2]["caseCount"], 128);
    assert_eq!(run["tests"][2]["passed"], true);
    let replay = failed["replay"].as_str().unwrap();
    let single = json_output(&app, &["test", "--replay", replay, "--json"], 1);
    assert_eq!(single["tests"].as_array().unwrap().len(), 1);
    let exact = &single["tests"][0];
    assert_eq!(exact["caseCount"], 1);
    assert_eq!(exact["replayed"], true);
    assert_eq!(exact["originalInput"], failed["counterexample"]);
    assert_eq!(exact["failureLocation"], failed["failureLocation"]);
    let passed = json_output(
        &app,
        &[
            "test",
            "--replay",
            "demo.test_sign=-9223372036854775808,true",
            "--json",
        ],
        0,
    );
    assert_eq!(passed["tests"][0]["caseCount"], 1);
    let output = panda(&app, &["test", "--seed", "42"], 1);
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("panda test --replay demo.test_sign=10,false")
    );
    for invalid in [
        "unknown=1",
        "demo.test_sign=1",
        "demo.test_sign=1,2",
        "demo.test_sign=9223372036854775808,false",
    ] {
        let problem = json_output(&app, &["test", "--json", "--replay", invalid], 1);
        assert_eq!(problem["diagnostics"][0]["code"], "E1002");
    }
    panda(&app, &["test", "--seed", "0", "--replay", replay], 2);
    panda(&app, &["test", "--seed", "18446744073709551616"], 2);
    let verify = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(verify["stages"]["test"]["status"], "failed");
    assert_eq!(
        verify["tests"][0]["counterexample"],
        failed["counterexample"]
    );
}

#[test]
fn test_properties_isolate_checks_and_keep_the_original_failure_site() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        app.join("src/main.panda"),
        r#"fn test_checks(x: Bool)
  if x
    ()
  else
    assert(true)
fn test_origin(x: Int)
  if x == 10
    assert(false)
  else
    assert(x < 11)
fn test_other()
  assert(true)
"#,
    )
    .unwrap();
    let report = json_output(&app, &["test", "--json"], 1);
    let results = &report["tests"];
    assert_eq!(results[0]["caseCount"], 2);
    assert_eq!(results[0]["assertions"], 0);
    assert_eq!(results[0]["status"], "unchecked");
    assert_eq!(results[0]["replay"], "demo.test_checks=true");
    assert_eq!(results[1]["expression"], "assert(x < 11)");
    assert_eq!(results[1]["counterexample"], json!(["11"]));
    assert_eq!(results[2]["kind"], "unit");
    assert_eq!(results[2]["passed"], true);
}

#[test]
fn a_property_trap_replays_without_using_an_unrelated_failure_for_reduction() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        app.join("src/main.panda"),
        r#"fn test_edge(x: Int)
  if x == Int.min
    loop
      ()
  else
    assert(true)
"#,
    )
    .unwrap();
    let report = json_output(&app, &["test", "--json"], 1);
    let failure = &report["tests"][0];
    assert_eq!(failure["status"], "trap", "{report}");
    assert_eq!(failure["caseCount"], 4);
    assert_eq!(failure["originalInput"], json!([i64::MIN.to_string()]));
    assert_eq!(failure["counterexample"], failure["originalInput"]);
    let replay = json_output(
        &app,
        &[
            "test",
            "--replay",
            failure["replay"].as_str().unwrap(),
            "--json",
        ],
        1,
    );
    assert_eq!(replay["tests"][0]["error"], failure["error"]);
}

#[test]
fn executable_documentation_keeps_real_ranges_and_never_runs_during_doc_or_check() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_dir_all(app.join("src/math")).unwrap();
    let file = app.join("src/main.panda");
    let source = r#"## 中文 🐼
## ```text
## not panda
## ```
##
## ```panda
## let x = identity("北极")
## if x == "北极"
##   assert(true)
## else
##   assert(false)
## ```
## ```panda
## assert(identity("雪") == "雾")
## ```
pub fn identity(_ text: String) -> String => text

## ```panda
## assert(false)
## ```
fn hidden() => ()
"#;
    fs::write(&file, source).unwrap();
    json_output(&app, &["check", "--json"], 0);
    let doc = json_output(&app, &["doc", "--json"], 0);
    assert!(doc.to_string().contains("```panda"));
    let result = json_output(&app, &["test", "--json"], 1);
    let cases = result["tests"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    assert_eq!(cases[0]["name"], "demo.identity#1");
    assert_eq!(cases[0]["kind"], "documentation");
    assert_eq!(cases[0]["assertions"], 1);
    assert_eq!(cases[0]["passed"], true);
    assert_eq!(cases[1]["status"], "assertionFailed");
    let assertion = "assert(identity(\"雪\") == \"雾\")";
    let start = source.find(assertion).unwrap();
    assert_eq!(cases[1]["expression"], assertion);
    assert_eq!(cases[1]["failureLocation"]["startByte"], start);
    assert_eq!(
        cases[1]["failureLocation"]["endByte"],
        start + assertion.len()
    );
    let report = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(report["stages"]["check"]["status"], "passed");
    assert_eq!(report["stages"]["test"]["status"], "failed");
    assert_eq!(report["tests"], result["tests"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

#[test]
fn documentation_examples_have_a_public_api_scope_and_precise_compilation_errors() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_dir_all(app.join("src/math")).unwrap();
    let file = app.join("src/main.panda");
    let source = r#"pub type Meter
  pub init
  pub count: Int

extend Meter
  ## ```panda
  ## let m = Meter(count: 42)
  ## assert(m.read() == 42)
  ## ```
  pub fn read() -> Int => @count

  fn secret() -> Int => @count

fn private_fn() -> Int => 42
pkg fn package_fn() -> Int => 42
"#;
    fs::write(&file, source).unwrap();
    let run = json_output(&app, &["test", "--json"], 0);
    assert_eq!(run["tests"][0]["name"], "demo.Meter.read#1", "{run}");
    for (bad, culprit) in [
        (source.replace("m.read()", "m.secret()"), "m.secret"),
        (source.replace("m.read()", "private_fn()"), "private_fn"),
        (source.replace("m.read()", "package_fn()"), "package_fn"),
        (source.replace("pub init\n  ", ""), "Meter(count:"),
        (source.replace("m.read()", "~"), "~"),
        (source.replace("## ```\n", "##\n"), "```panda"),
    ] {
        fs::write(&file, &bad).unwrap();
        json_output(&app, &["doc", "--json"], 0);
        let result = json_output(&app, &["test", "--json"], 1);
        let issue = &result["diagnostics"][0];
        assert_eq!(issue["code"], "E1003", "{result}");
        assert_eq!(
            issue["primary"]["startByte"],
            bad.find(culprit).unwrap(),
            "{result}"
        );
        let report = json_output(&app, &["verify", "--json"], 1);
        assert_eq!(report["stages"]["check"]["status"], "passed");
        assert_eq!(report["stages"]["test"]["status"], "failed");
        assert_eq!(report["tests"], json!([]));
    }
}

#[test]
fn examples_check_member_visibility_and_need_an_executed_assertion() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("src/main.panda");
    let source = r#"pub type Color
  ## ```panda
  ## let color = Red
  ## match color
  ##   Red -> assert(true)
  ##   Blue -> assert(false)
  ## ```
  Red
  Blue

pub type Meter
  ## ```panda
  ## let m = empty()
  ## assert(m.count == 0)
  ## ```
  pub count: Int

pub fn empty() -> Meter => Meter(count: 0)
"#;
    fs::write(&file, source).unwrap();
    let run = json_output(&app, &["test", "--json"], 0);
    let names: Vec<_> = run["tests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["kind"] == "documentation")
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["demo.Color.Red#1", "demo.Meter.count#1"]);
    let private = r#"## ```panda
## let m = empty()
## assert(m.count == 0)
## ```
pub type Meter
  count: Int

pub fn empty() -> Meter => Meter(count: 0)
"#;
    fs::write(&file, private).unwrap();
    let fail = json_output(&app, &["test", "--json"], 1);
    assert_eq!(fail["diagnostics"][0]["causeCode"], "E0203", "{fail}");
    fs::write(
        &file,
        source.replace("assert(m.count == 0)", "discard m.count"),
    )
    .unwrap();
    let fail = json_output(&app, &["test", "--json"], 1);
    assert!(
        fail["tests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "documentation" && v["status"] == "unchecked")
    );
}

#[test]
fn json_derive_on_a_specialized_alias_reports_the_source_in_check_and_verify() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        app.join("src/main.panda"),
        "type Page[T]\n  pub items: Array[T]\n\nalias IntPage = Page[Int]\n\nfn main() => ()\n",
    )
    .unwrap();
    let codec = app.join("src/codec.panda");
    let source = "use std.json\n\n# 分页\nextend IntPage as json.Encodable\n  derive\n";
    fs::write(&codec, source).unwrap();
    let check = json_output(&app, &["check", "--locked", "--json"], 1);
    let verify = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(verify["diagnostics"], check["diagnostics"]);
    assert_eq!(verify["stages"]["test"]["status"], "blocked");
    let issue = &check["diagnostics"][0];
    assert_eq!(issue["code"], "E0301", "{check}");
    for (location, token) in [
        (&issue["primary"], "IntPage"),
        (&issue["related"][0]["location"], "derive"),
    ] {
        assert!(Path::new(location["file"].as_str().unwrap()).ends_with("src/codec.panda"));
        let start = source.find(token).unwrap();
        assert_eq!(location["startByte"], start);
        assert_eq!(location["endByte"], start + token.len());
    }
    assert_eq!(fs::read_to_string(codec).unwrap(), source);
}

#[test]
fn check_reports_independent_errors_and_skips_poisoned_statements() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let helper = app.join("src/work.panda");
    let source = "fn main()\n  let x = missing\n  let follows = x\n  do print(follows)\n  let n = 1\n  n = 4\n  work()\n\nfn test_never_runs() => assert(false)\n";
    let work = "fn work()\n  let a = absent\n  let b = another\n";
    fs::write(&main, source).unwrap();
    fs::write(&helper, work).unwrap();
    let checked = json_output(&app, &["check", "--json", "--locked"], 1);
    let d = checked["diagnostics"].as_array().unwrap();
    assert_eq!(d.len(), 4, "{checked}");
    for (item, (code, s, word)) in d.iter().zip([
        ("E0201", source, "missing"),
        ("E0401", source, "n = 4"),
        ("E0201", work, "absent"),
        ("E0201", work, "another"),
    ]) {
        assert_eq!(item["code"], code);
        assert_eq!(item["primary"]["startByte"], s.find(word).unwrap());
    }
    assert_eq!(d[2]["reviewImpact"][0]["from"], "demo.main");
    let verify = json_output(&app, &["verify", "--json"], 1);
    assert_eq!(
        &verify["diagnostics"].as_array().unwrap()[..4],
        d.as_slice()
    );
    assert_eq!(verify["stages"]["test"]["status"], "blocked");
    assert_eq!(verify["tests"], serde_json::json!([]));
    assert_eq!(checked, json_output(&app, &["check", "--json"], 1));
    assert_eq!(fs::read_to_string(&main).unwrap(), source);
    fs::write(&main, "fn main(\n").unwrap();
    fs::write(&helper, "fn work(\n").unwrap();
    let parse = json_output(&app, &["check", "--json"], 1);
    assert_eq!(parse["diagnostics"].as_array().unwrap().len(), 2);
    assert_ne!(
        parse["diagnostics"][0]["primary"]["file"],
        parse["diagnostics"][1]["primary"]["file"]
    );
}

#[test]
fn diagnostics_are_bounded_and_ownership_checks_are_independent() {
    let temp = Temp::new();
    let path = temp.0.join("one.panda");
    let mut source = "fn main()\n".to_owned();
    for n in 0..60 {
        source.push_str(&format!("  let x{n} = bad{n}\n"));
    }
    fs::write(&path, &source).unwrap();
    let report = json_output(&temp.0, &["check", "one.panda", "--json"], 1);
    assert_eq!(report["diagnostics"].as_array().unwrap().len(), 32);
    assert!(
        report["diagnostics"][31]["message"]
            .as_str()
            .unwrap()
            .contains("bad31")
    );
    let body = "  let x = Buffer(2, 1)\n  let saved = take x\n  discard x.length()\n";
    fs::write(&path, format!("fn main()\n{body}\nfn another()\n{body}")).unwrap();
    let result = json_output(&temp.0, &["check", "one.panda", "--json"], 1);
    assert_eq!(
        result["diagnostics"].as_array().unwrap().len(),
        2,
        "{result}"
    );
    assert_eq!(
        result["diagnostics"][0]["code"],
        result["diagnostics"][1]["code"]
    );
}

#[test]
fn standard_integer_properties_cover_both_orders_and_extremes() {
    let temp = Temp::new();
    let app = temp.package("laws", false);
    let source = include_str!("../fixtures/standard_properties.panda");
    fs::write(app.join("src/main.panda"), source).unwrap();
    let run = json_output(&app, &["test", "--json", "--seed", "1729"], 0);
    for name in ["test_extrema", "test_midpoint", "test_sign_and_magnitude"] {
        let law = run["tests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == format!("laws.{name}"))
            .unwrap();
        assert_eq!(law["kind"], "property");
        assert_eq!(law["caseCount"], 128);
        assert_eq!(law["status"], "passed");
    }
}
