//! Names crossing the source, package, filesystem and artifact boundaries.
use super::*;

#[test]
fn explicit_package_names_preserve_unicode_paths_and_program_identifiers() {
    let temp = Temp::new();
    let app = temp.0.join("气象站");
    let error = panda(&temp.0, &["init", "气象站"], 1);
    let message = String::from_utf8(error.stderr).unwrap();
    assert!(message.contains("--name") && message.contains("ASCII"));
    assert!(!app.exists());
    panda(&temp.0, &["init", "气象站", "--name", "weather_station"], 0);
    let project = Project::open(&app, Lock::Locked).unwrap();
    assert_eq!(project.name(), "weather_station");
    assert_eq!(project.app_name(), "气象站");

    let lib = temp.0.join("温度计");
    fs::create_dir(&lib).unwrap();
    panda(&lib, &["init", "--lib"], 1);
    assert_eq!(fs::read_dir(&lib).unwrap().count(), 0);
    panda(&lib, &["init", "--name", "sensors", "--lib"], 0);
    assert!(
        !fs::read_to_string(lib.join("Panda.toml"))
            .unwrap()
            .contains("[app]")
    );
    fs::write(
        module_path(&lib, "temperature"),
        "type 温度\n  数值: Int\n\npub fn 读数() -> Int\n  let 结果 = 温度(数值: 23)\n  结果.数值\n",
    )
    .unwrap();
    panda(&app, &["pkg", "add", "sensors", "--path", "../温度计"], 0);
    fs::write(
        app.join("src/main.panda"),
        "use sensors.temperature.读数\n\nfn main()\n  uses Console\n\n  do print(读数())\n",
    )
    .unwrap();
    for dir in [&lib, &app] {
        panda(dir, &["verify"], 0);
    }
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"23\n");
    panda(&app, &["build", "--locked"], 0);
    panda(&app, &["build", "--locked", "--target", "native"], 0);
    assert!(app.join("target/wasm/气象站.wasm").is_file());
    assert!(
        app.join(format!(
            "target/native/气象站{}",
            std::env::consts::EXE_SUFFIX
        ))
        .is_file()
    );
}

#[test]
fn init_never_guesses_or_rewrites_an_explicit_name() {
    let temp = Temp::new();
    for dir in [
        "café",
        "cafe\u{301}",
        "JSON解析器v2",
        "परीक्षण",
        "123",
        "Cafe\u{301}App",
        "_x\u{301}_data",
    ] {
        let out = panda(&temp.0, &["init", dir], 1);
        assert!(String::from_utf8_lossy(&out.stderr).contains("--name"));
        assert!(!temp.0.join(dir).exists());
    }
    for name in [
        "温度",
        "DemoApp",
        "foo-bar",
        "a__b",
        "a_",
        "99",
        "_",
        "nul",
        "com1",
        "a\u{200d}b",
    ] {
        panda(&temp.0, &["init", "DemoApp", "--name", name], 1);
        assert!(!temp.0.join("DemoApp").exists());
    }
    for args in [
        &["init", "DemoApp", "--name"][..],
        &["init", "DemoApp", "--name", "--lib"],
        &["init", "DemoApp", "--name", "one", "--name", "two"],
        &["check", "--name", "one"],
    ] {
        panda(&temp.0, args, 2);
    }
    assert!(!temp.0.join("DemoApp").exists());
    panda(&temp.0, &["init", "--name", "_custom2", "DemoApp"], 0);
    let app = Project::open(&temp.0.join("DemoApp"), Lock::Locked).unwrap();
    assert_eq!(app.name(), "_custom2");
    assert_eq!(app.app_name(), "DemoApp");
}

#[test]
fn non_ascii_module_and_source_filenames_fail_before_edits_or_lock_updates() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lock = fs::read(app.join("Panda.lock")).unwrap();
    for name in [
        "温度.panda",
        "café.panda",
        "cafe\u{301}.panda",
        "x\u{200d}y.panda",
    ] {
        let file = app.join("src").join(name);
        fs::write(&file, "fn main()\n  uses Console\n\n  do  print(42)").unwrap();
        for cmd in ["check", "lint", "fmt", "fix", "build", "run"] {
            for args in [&[cmd][..], &[cmd, file.to_str().unwrap()]] {
                let error = panda(&app, args, 1);
                assert!(
                    String::from_utf8_lossy(&error.stderr).contains("ASCII"),
                    "{args:?}"
                );
            }
        }
        assert_eq!(
            json_output(&app, &["verify", "--json"], 1)["diagnostics"][0]["code"],
            "E0001"
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "fn main()\n  uses Console\n\n  do  print(42)"
        );
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
        fs::remove_file(file).unwrap();
    }
    fs::write(
        app.join("Bad-Name.panda"),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    panda(&app, &["check", "Bad-Name.panda"], 0);
    let lint = json_output(&app, &["lint", "Bad-Name.panda", "--json"], 1);
    assert_eq!(lint["diagnostics"][0]["code"], "E0901");
}

#[test]
fn manifests_and_dependency_edits_cannot_introduce_nonportable_identities() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("sensor", true);
    let manifest = app.join("Panda.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    let lock = fs::read(app.join("Panda.lock")).unwrap();
    for name in ["传感器", "café", "con", "LpT1", "a\u{200c}b"] {
        for args in [
            &["pkg", "add", name, "--path", "../sensor"][..],
            &["pkg", "remove", name],
        ] {
            let out = panda(&app, args, 1);
            assert!(String::from_utf8_lossy(&out.stderr).contains("ASCII"));
        }
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
        fs::write(&manifest, original.replacen("demo", name, 1)).unwrap();
        panda(&app, &["pkg", "lock"], 1);
        fs::write(
            &manifest,
            format!("{original}\n\"{name}\" = {{ path = \"../sensor\", version = \"*\" }}\n"),
        )
        .unwrap();
        let out = panda(&app, &["pkg", "lock"], 1);
        assert!(String::from_utf8_lossy(&out.stderr).contains("ASCII"));
        fs::write(&manifest, &original).unwrap();
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
    }
    fs::write(dep.join("src/温度.panda"), "# module\n").unwrap();
    panda(&app, &["pkg", "add", "sensor", "--path", "../sensor"], 1);
    assert_eq!(fs::read_to_string(manifest).unwrap(), original);
    assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
}

#[cfg(unix)]
#[test]
fn source_aliases_cannot_hide_unicode_filenames() {
    let temp = Temp::new();
    fs::write(
        temp.0.join("温度.panda"),
        "fn main()\n  uses Console\n\n  do print(23)\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("温度.panda", temp.0.join("sensor.panda")).unwrap();
    panda(&temp.0, &["check", "sensor.panda"], 1);
}

#[test]
fn canonical_symbol_identity_keeps_the_original_utf8_ranges() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_file(app.join("src/math/square_test.panda")).unwrap();
    let math = app.join("src/math/square.panda");
    let main = app.join("src/main.panda");
    let declaration = "pub fn cafe\u{301}() -> Int\n  42\n";
    fs::write(&math, declaration).unwrap();
    fs::write(
        &main,
        "use math.café\n\nfn main()\n  uses Console\n\n  do print(cafe\u{301}())\n",
    )
    .unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"42\n");
    let refs = json_output(
        &app,
        &["inspect", "demo.math.cafe\u{301}", "--refs", "--json"],
        0,
    );
    assert_eq!(refs["symbol"]["name"], "demo.math.café");
    assert_eq!(refs["references"].as_array().unwrap().len(), 2);
    assert_eq!(
        refs,
        json_output(&app, &["inspect", "café", "--refs", "--json"], 0)
    );
    let old = temp.0.join("old");
    fs::create_dir_all(old.join("src")).unwrap();
    fs::copy(app.join("Panda.toml"), old.join("Panda.toml")).unwrap();
    fs::write(module_path(&old, "math"), "pub fn café() -> Int\n  42\n").unwrap();
    fs::copy(&main, old.join("src/main.panda")).unwrap();
    let diff = json_output(&app, &["diff", "../old", "--json"], 0);
    assert!(diff["changes"].as_array().unwrap().is_empty());
    let doc = json_output(&app, &["doc", "--json"], 0);
    assert_eq!(doc["symbols"][0]["name"], "demo.math.café");
    fs::write(&math, declaration.replace("fn ", "fn   ")).unwrap();
    panda(&app, &["fmt"], 0);
    assert_eq!(fs::read_to_string(&math).unwrap(), declaration);
    fs::write(&math, format!("{declaration}\nfn café() -> Int\n  1\n")).unwrap();
    let check = json_output(&app, &["check", "--json"], 1);
    let error = &check["diagnostics"][0];
    assert_eq!(error["code"], "E0202");
    assert_eq!(error["primary"]["startByte"], declaration.len() + 4);
    fs::write(&math, declaration).unwrap();
    fs::write(&main, "use K.café\n").unwrap();
    let check = json_output(&app, &["check", "--json"], 1);
    assert_eq!(check["diagnostics"][0]["code"], "E0100");
}

#[test]
fn invisible_identifier_characters_fail_at_the_exact_scalar() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("src/main.panda");
    let prefix = "# 👩‍💻\nfn 气";
    for c in [
        '\u{200b}',
        '\u{200c}',
        '\u{200d}',
        '\u{fe0f}',
        '\u{034f}',
        '\u{3164}',
        '\u{e0100}',
    ] {
        fs::write(&file, format!("{prefix}{c}温() -> Int\n  1\n")).unwrap();
        let check = json_output(&app, &["check", "--json"], 1);
        let d = &check["diagnostics"][0];
        assert_eq!(d["code"], "E0100");
        assert_eq!(d["primary"]["startByte"], prefix.len());
        assert_eq!(d["primary"]["endByte"], prefix.len() + c.len_utf8());
        assert!(
            d["message"]
                .as_str()
                .unwrap()
                .contains(&format!("U+{:04X}", c as u32))
        );
    }
    fs::write(file, "# 👩‍💻\nfn main()\n  uses Console\n\n  do print(42)\n").unwrap();
    panda(&app, &["check"], 0);
}

#[test]
fn reserved_directories_must_have_the_exact_spelling_before_writes() {
    for name in ["SRC", "TARGET"] {
        let temp = Temp::new();
        let dir = temp.0.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("keep"), "safe").unwrap();
        let before = super::paths::snapshot(&temp.0);
        panda(&temp.0, &["init", "--name", "demo"], 1);
        assert_eq!(super::paths::snapshot(&temp.0), before);

        let app = temp.package("demo", false);
        if name == "SRC" {
            fs::rename(app.join("src"), app.join("saved")).unwrap();
            fs::rename(app.join("saved"), app.join(name)).unwrap();
        } else {
            fs::create_dir(app.join(name)).unwrap();
            fs::write(app.join("TARGET/demo.wasm"), "safe").unwrap();
            fs::write(
                app.join("demo.panda"),
                "fn main()\n  uses Console\n\n  do print(7)\n",
            )
            .unwrap();
            panda(&app, &["build", "demo.panda"], 1);
        }
        let lock = fs::read(app.join("Panda.lock")).unwrap();
        for cmd in ["verify", "check", "build", "fmt", "fix"] {
            panda(&app, &[cmd], 1);
        }
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
        if name == "TARGET" {
            assert_eq!(fs::read(app.join("TARGET/demo.wasm")).unwrap(), b"safe");
        }
    }
}

#[test]
fn dependencies_validate_each_component_before_persisting_the_graph() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::create_dir(temp.0.join("Libs")).unwrap();
    temp.package("Libs/Sensors", true);
    let manifest = app.join("Panda.toml");
    let lock = app.join("Panda.lock");
    let text = fs::read_to_string(&manifest).unwrap();
    let before = fs::read(&lock).unwrap();
    for wrong in [
        "../libs/Sensors",
        "../Libs/sensors",
        "../Libs/sensors/../Sensors",
    ] {
        panda(&app, &["pkg", "add", "sensors", "--path", wrong], 1);
        assert_eq!(fs::read_to_string(&manifest).unwrap(), text);
        fs::write(
            &manifest,
            format!("{text}\nsensors = {{ path = '{wrong}', version = '*' }}\n"),
        )
        .unwrap();
        panda(&app, &["pkg", "lock"], 1);
        fs::write(&manifest, &text).unwrap();
        assert_eq!(fs::read(&lock).unwrap(), before);
    }
    let path = if cfg!(windows) {
        r"..\Libs\.\Sensors"
    } else {
        "../Libs/./Sensors"
    };
    panda(&app, &["pkg", "add", "sensors", "--path", path], 0);
    assert!(
        fs::read_to_string(manifest)
            .unwrap()
            .contains("../Libs/./Sensors")
    );
    panda(&app, &["verify"], 0);
}

#[test]
fn standalone_inputs_share_exact_spelling_and_artifact_limits() {
    let temp = Temp::new();
    let root = &temp.0;
    let source = "fn main()\n  uses Console\n\n  do  print(1)";
    for (actual, argument) in [
        ("ReadData.panda", "readdata.panda"),
        ("demo.panda.panda", "demo.panda.panda"),
        ("Panda.lock.panda", "Panda.lock.panda"),
        ("Panda.toml.panda", "Panda.toml.panda"),
    ] {
        fs::write(root.join(actual), source).unwrap();
        for cmd in ["check", "lint", "fmt", "fix", "run", "build"] {
            panda(root, &[cmd, argument], 1);
        }
        panda(root, &["build", argument, "--target", "native"], 1);
        assert_eq!(fs::read_to_string(root.join(actual)).unwrap(), source);
    }
    assert!(!root.join("target").exists());
    // A 250-byte stem plus ".panda" is too long to create on many hosts.
    let filename = format!("{}.panda", "a".repeat(249));
    fs::write(
        root.join(&filename),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    for cmd in ["check", "lint", "build"] {
        panda(root, &[cmd, &filename], 0);
    }
}

#[test]
fn hard_links_to_inputs_cannot_be_outputs() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("numbers", true);
    edit_dependency(&app, "numbers", Some(("../numbers", "*"))).unwrap();
    for input in [
        app.join("Panda.lock"),
        app.join("Panda.toml"),
        app.join("src/math/square.panda"),
        dep.join("src/math/square.panda"),
    ] {
        let alias = app.join("alias");
        fs::hard_link(&input, &alias).unwrap();
        for cmd in ["doc", "build"] {
            panda(&app, &[cmd, "-o", "alias"], 1);
            assert!(same_file::is_same_file(&alias, &input).unwrap());
        }
        fs::remove_file(alias).unwrap();
    }
    let standalone = app.join("standalone.panda");
    fs::write(&standalone, "fn main()\n  uses Console\n\n  do print(7)\n").unwrap();
    let alias = app.join("alias");
    fs::hard_link(&standalone, &alias).unwrap();
    for target in ["wasm", "native"] {
        let out = panda(
            &app,
            &[
                "build",
                "standalone.panda",
                "--target",
                target,
                "-o",
                "alias",
            ],
            1,
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("distinct"));
        assert!(same_file::is_same_file(&alias, &standalone).unwrap());
    }
}

#[test]
fn reserved_and_invisible_output_names_are_rejected() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for (name, protected) in [
        ("panda.toml", "Panda.toml"),
        ("PANDA.LOCK", "Panda.lock"),
        ("PANDA.PANDAI", "Panda.pandai"),
        ("panda.pandao", "Panda.pandao"),
        ("data.PANDA", ".panda sources"),
    ] {
        let conflict = format!("distinct from {protected}");
        let source = format!("{name}.panda");
        fs::write(
            temp.0.join(&source),
            "fn main()\n  uses Console\n\n  do print(1)\n",
        )
        .unwrap();
        let error = panda(&temp.0, &["check", &source], 1);
        assert!(String::from_utf8_lossy(&error.stderr).contains(&conflict));
        let error = panda(&temp.0, &["init", name, "--name", "demo"], 1);
        assert!(String::from_utf8_lossy(&error.stderr).contains(&conflict));
        assert!(!temp.0.join(name).exists());
        for cmd in ["build", "doc"] {
            let before = fs::read(app.join(name)).ok();
            let error = panda(&app, &[cmd, "-o", name], 1);
            assert!(String::from_utf8_lossy(&error.stderr).contains(&conflict));
            assert_eq!(fs::read(app.join(name)).ok(), before);
        }
    }
    for name in [
        ".panda",
        ".PANDA",
        "\u{200d}",
        "\u{3164}",
        " \u{301}",
        "safe\u{202e}txt",
        "\u{2067}demo",
    ] {
        for cmd in ["build", "doc"] {
            panda(&app, &[cmd, "-o", name], 1);
            assert!(!app.join(name).exists());
        }
    }
    panda(&app, &["build", "-o", "气象站👩‍💻.wasm"], 0);
}

#[test]
fn queries_distinguish_ascii_qualifiers_from_unicode_owners_and_members() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    rename_package(&app, "Kit");
    fs::write(module_path(&app, "K"), "pub fn value() -> Int\n  42\n").unwrap();
    fs::write(
        app.join("src/main.panda"),
        "type K\n  n: Int\nextend K\n  fn café() -> Int\n    @n\n",
    )
    .unwrap();
    for invalid in ["Kit.K.value", "Kit.K.value", "K.value", "Kit.K.café"] {
        panda(&app, &["inspect", invalid], 1);
    }
    for valid in ["Kit.K.value", "K.value", "Kit.K.cafe\u{301}", "K.café"] {
        panda(&app, &["inspect", valid], 0);
    }
}

#[test]
fn unicode_case_conventions_apply_to_the_stem_after_a_private_prefix() {
    let temp = Temp::new();
    let file = temp.0.join("demo.panda");
    for (name, valid) in [
        ("_1bad", false),
        ("_1", false),
        ("_a", false),
        ("_温度", true),
        ("ǅata", true),
        ("_Value", true),
    ] {
        fs::write(&file, format!("type {name}\n  value: Int\n")).unwrap();
        panda(&temp.0, &["check", "demo.panda"], 0);
        let lint = json_output(
            &temp.0,
            &["lint", "demo.panda", "--json"],
            i32::from(!valid),
        );
        if !valid {
            assert_eq!(lint["diagnostics"][0]["code"], "E0902");
        }
    }
    for name in ["ǅata", "rawǅata", "_ǅata"] {
        fs::write(&file, format!("fn {name}() -> Int\n  0\n")).unwrap();
        let lint = json_output(&temp.0, &["lint", "demo.panda", "--json"], 1);
        assert_eq!(lint["diagnostics"][0]["code"], "E0901");
    }
}

#[test]
fn marks_on_separators_require_an_explicit_name() {
    for dir in [
        "Foo_\u{301}Bar",
        "Foo-\u{301}Bar",
        "Foo_\u{20dd}Bar",
        "Foo_\u{903}Bar",
    ] {
        let temp = Temp::new();
        let result = panda(&temp.0, &["init", dir], 1);
        assert!(String::from_utf8_lossy(&result.stderr).contains("--name"));
        assert!(!temp.0.join(dir).exists());
        fs::create_dir(temp.0.join(dir)).unwrap();
        panda(&temp.0, &["init", dir, "--lib"], 1);
        assert_eq!(fs::read_dir(temp.0.join(dir)).unwrap().count(), 0);
        panda(&temp.0, &["init", dir, "--name", "foo_bar"], 0);
        let project = Project::open(&temp.0.join(dir), Lock::Locked).unwrap();
        assert_eq!(project.name(), "foo_bar");
        assert_eq!(project.app_name(), dir);
    }
    for dir in [
        "Foo1\u{20e3}Bar",
        "Foo1\u{fe0f}\u{20e3}Bar",
        "Foo_\u{34f}Bar",
    ] {
        let temp = Temp::new();
        panda(&temp.0, &["init", dir], 0);
        assert_eq!(
            Project::open(&temp.0.join(dir), Lock::Locked)
                .unwrap()
                .name(),
            "foo_bar"
        );
    }
}

#[test]
fn adopting_a_directory_preserves_the_supplied_unicode_app_name() {
    for name in ["Café".to_owned(), "Cafe\u{301}".to_owned(), "é".repeat(100)] {
        for existing in [false, true] {
            let temp = Temp::new();
            let root = temp.0.join(&name);
            if existing {
                fs::create_dir(&root).unwrap();
            }
            panda(&temp.0, &["init", &name, "--name", "station"], 0);
            assert_eq!(Project::open(&root, Lock::Locked).unwrap().app_name(), name);
            let artifact = root.join("target/wasm").join(format!("{name}.wasm"));
            for _ in 0..2 {
                panda(&root, &["build", "--locked"], 0);
                assert!(fs::read(&artifact).unwrap().starts_with(b"\0asm"));
            }
            // macOS exFAT can list a decomposed spelling that unlink rejects.
            // Clean up by the original names and check both deletions.
            fs::remove_file(artifact).unwrap();
            fs::remove_dir_all(root).unwrap();
        }
    }
    for arg in [".", ".."] {
        let temp = Temp::new();
        let root = temp.0.join("Café");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        let cwd = if arg == "." { &root } else { &child };
        panda(cwd, &["init", arg, "--name", "cafe"], 0);
        assert_eq!(
            Project::open(&root, Lock::Locked).unwrap().app_name(),
            "Café"
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn unstable_singletons_are_rejected_before_creating_files() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let manifest = app.join("Panda.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    for (name, stored) in [
        ("report\u{0387}v1", "report·v1"),
        ("tag\u{037e}1", "tag;1"),
        ("a\u{0340}", "a\u{0300}"),
        ("dataK", "dataK"),
    ] {
        panda(&temp.0, &["init", name, "--name", "test_app"], 1);
        for cmd in ["build", "doc"] {
            let error = panda(&app, &[cmd, "-o", name], 1);
            assert!(String::from_utf8_lossy(&error.stderr).contains("portable output"));
        }
        for path in [name, stored] {
            assert!(!temp.0.join(path).exists());
            assert!(!app.join(path).exists());
        }
        let mut doc = original.parse::<toml_edit::DocumentMut>().unwrap();
        doc["app"]["name"] = toml_edit::value(name);
        fs::write(&manifest, doc.to_string()).unwrap();
        panda(&app, &["build"], 1);
        assert!(!app.join("target").exists());
        fs::write(&manifest, &original).unwrap();
    }
}
