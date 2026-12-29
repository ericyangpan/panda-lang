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
        lib.join("src/temperature.pnd"),
        "type 温度\n  数值: Int\n\npub fn 读数() -> Int\n  结果 = 温度(23)\n  结果.数值\n",
    )
    .unwrap();
    panda(&app, &["pkg", "add", "sensors", "--path", "../温度计"], 0);
    fs::write(
        app.join("src/main.pnd"),
        "use sensors.temperature.读数\n\ndo print(读数())\n",
    )
    .unwrap();
    for dir in [&lib, &app] {
        panda(dir, &["verify"], 0);
    }
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"23\n");
    panda(&app, &["build", "--locked"], 0);
    panda(&app, &["build", "--locked", "--target", "native"], 0);
    assert!(app.join("target/气象站.wasm").is_file());
    assert!(
        app.join(format!("target/气象站{}", std::env::consts::EXE_SUFFIX))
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
    for name in ["温度.pnd", "café.pnd", "cafe\u{301}.pnd", "x\u{200d}y.pnd"] {
        let file = app.join("src").join(name);
        fs::write(&file, "do  print(42)").unwrap();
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
        assert_eq!(fs::read_to_string(&file).unwrap(), "do  print(42)");
        assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
        fs::remove_file(file).unwrap();
    }
    fs::write(app.join("Bad-Name.pnd"), "do print(7)\n").unwrap();
    panda(&app, &["check", "Bad-Name.pnd"], 0);
    let lint = json_output(&app, &["lint", "Bad-Name.pnd", "--json"], 1);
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
    fs::write(dep.join("src/温度.pnd"), "# module\n").unwrap();
    panda(&app, &["pkg", "add", "sensor", "--path", "../sensor"], 1);
    assert_eq!(fs::read_to_string(manifest).unwrap(), original);
    assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
}

#[cfg(unix)]
#[test]
fn source_aliases_cannot_hide_unicode_filenames() {
    let temp = Temp::new();
    fs::write(temp.0.join("温度.pnd"), "do print(23)\n").unwrap();
    std::os::unix::fs::symlink("温度.pnd", temp.0.join("sensor.pnd")).unwrap();
    panda(&temp.0, &["check", "sensor.pnd"], 1);
}

#[test]
fn canonical_symbol_identity_keeps_the_original_utf8_ranges() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let math = app.join("src/math.pnd");
    let main = app.join("src/main.pnd");
    let declaration = "pub fn cafe\u{301}() -> Int\n  42\n";
    fs::write(&math, declaration).unwrap();
    fs::write(&main, "use math.café\n\ndo print(cafe\u{301}())\n").unwrap();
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
    fs::write(old.join("src/math.pnd"), "pub fn café() -> Int\n  42\n").unwrap();
    fs::copy(&main, old.join("src/main.pnd")).unwrap();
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
    let file = app.join("src/main.pnd");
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
    fs::write(file, "# 👩‍💻\ndo print(42)\n").unwrap();
    panda(&app, &["check"], 0);
}
