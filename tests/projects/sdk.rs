//! Offline SDK packages remain ordinary, movable, locked path dependencies.
use super::*;

fn snapshot(app: &Path) -> [Vec<u8>; 2] {
    ["Panda.toml", "Panda.lock"].map(|file| fs::read(app.join(file)).unwrap())
}

#[test]
fn missing_sdk_imports_explain_both_steps_without_editing_the_project() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let main = app.join("src/main.panda");
    let before = snapshot(&app);
    for name in ["base64", "csv", "hex", "url"] {
        for spelling in [name.to_owned(), format!("std.{name}")] {
            let source = format!("use {spelling}\n\nfn main()\n  fails {name}.Error\n\n  ()\n");
            fs::write(&main, &source).unwrap();
            let report = json_output(&app, &["check", "--locked", "--json"], 1);
            let error = &report["diagnostics"][0];
            assert_eq!(error["code"], "E0204", "{report}");
            assert_eq!(error["primary"]["startByte"], source.find(name).unwrap());
            assert_eq!(
                error["primary"]["endByte"],
                source.find(name).unwrap() + name.len()
            );
            assert!(error.get("suggestions").is_none());
            let message = error["message"].as_str().unwrap();
            assert!(
                message.contains(&format!("'panda pkg add {name} --sdk'")),
                "{message}"
            );
            assert!(message.contains(&format!("'use {name}'")), "{message}");
            let text = panda(&app, &["check"], 1);
            assert!(String::from_utf8_lossy(&text.stderr).contains(message));
            json_output(&app, &["fix", "--json"], 1);
            assert_eq!(snapshot(&app), before);
            assert_eq!(fs::read_to_string(&main).unwrap(), source);
            assert!(!app.join("vendor").exists());
        }
    }
    // Both decisions are explicit, and the resulting project runs offline.
    panda(&app, &["pkg", "add", "csv", "--sdk"], 0);
    fs::write(&main, "use csv\nfn main()\n  fails csv.Error\n  uses Console\n\n  let rows = try csv.parse(\"a,b\")\n  do print(rows.length())\n").unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"1\n");
}

fn no_sdk_hint(root: &Path, source: &str, code: &str) -> Value {
    fs::write(root.join("src/main.panda"), source).unwrap();
    let report = json_output(root, &["check", "--json"], 1);
    assert_eq!(report["diagnostics"][0]["code"], code, "{source}\n{report}");
    assert!(!report.to_string().contains("--sdk"), "{source}\n{report}");
    report["diagnostics"][0].clone()
}

#[test]
fn sdk_advice_is_limited_to_unambiguous_root_package_imports() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    for source in [
        "use gui",
        "use std.unknown",
        "use csv.parse",
        "use std.csv.parse",
        "use other.csv",
        "use csv\n  parse",
        "use CSV",
        "use std.csv\nfn csv() => ()",
        "use csv\nfn main()\n  let csv = 1",
        "use csv\nfn f(_ csv: String) => csv",
        "use std.csv\nuse other.csv",
        "use csv\nuse std.csv",
    ] {
        no_sdk_hint(&app, source, "E0204");
    }
    fs::write(module_path(&app, "csv"), "fn parse() => ()\n").unwrap();
    no_sdk_hint(&app, "use csv\nfn main() => csv.parse()", "E0203");
    no_sdk_hint(&app, "use std.csv", "E0204");
    let formats = temp.package("formats", false);
    fs::write(
        module_path(&formats, "data"),
        "pub type Format\n  csv\n  tsv\n",
    )
    .unwrap();
    no_sdk_hint(&formats, "use csv\nuse data.Format", "E0204");
    let nested = app.join("src/hex/data");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("value.panda"), "pub fn get() => ()\n").unwrap();
    no_sdk_hint(&app, "use hex", "E0204");
    fs::write(app.join("src/main.panda"), "fn main() => ()\n").unwrap();
    fs::write(
        module_path(&app, "tools"),
        "use url\nfn f()\n  fails url.Error\n  ()\n",
    )
    .unwrap();
    let report = json_output(&app, &["check", "--json"], 1);
    assert!(
        report["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("panda pkg add url --sdk")
    );
    for spelling in ["csv", "std.csv"] {
        fs::write(temp.0.join("single.panda"), format!("use {spelling}\n")).unwrap();
        let report = json_output(&temp.0, &["check", "--json", "single.panda"], 1);
        assert!(!report.to_string().contains("--sdk"), "{report}");
    }
}

#[test]
fn sdk_advice_never_replaces_an_existing_package_or_repairs_a_dependency() {
    let temp = Temp::new();
    let csv = temp.package("csv", false);
    no_sdk_hint(&csv, "use std.csv", "E0204");
    fs::write(csv.join("src/main.panda"), "pub fn read() => ()").unwrap();
    let lib = temp.package("lib", true);
    edit_dependency(&lib, "csv", Some(("../csv", "*"))).unwrap();
    no_sdk_hint(&lib, "use std.csv", "E0204");
    fs::write(
        lib.join("src/main.panda"),
        "use csv\npub fn load() => csv.read()\n",
    )
    .unwrap();
    let app = temp.package("app", false);
    edit_dependency(&app, "lib", Some(("../lib", "*"))).unwrap();
    let issue = no_sdk_hint(&app, "use csv", "E0204");
    assert_eq!(issue["message"], "'csv' is not a direct dependency");
    no_sdk_hint(&app, "use std.csv", "E0204");
    fs::write(lib.join("src/main.panda"), "use hex").unwrap();
    let issue = no_sdk_hint(&app, "fn main() => ()", "E0204");
    assert_eq!(issue["message"], "unknown import 'hex'");
}

#[test]
fn bundled_packages_need_only_the_compiler_and_move_with_the_application() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut manifest = fs::read_to_string(app.join("Panda.toml")).unwrap();
    manifest.push_str("# keep this comment\n");
    fs::write(app.join("Panda.toml"), manifest).unwrap();
    for name in ["base64", "csv", "hex", "url"] {
        let output = Command::new(env!("CARGO_BIN_EXE_panda"))
            .current_dir(&app)
            .env("PATH", "")
            .env("PANDA_SDK", temp.0.join("missing"))
            .args(["pkg", "add", name, "--sdk"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{name}: {output:?}");
        let bundled = app.join("vendor").join(name);
        let original = repo.join("sdk").join(name);
        for file in ["Panda.toml", "Panda.lock", &format!("src/{name}.panda")] {
            assert_eq!(
                fs::read(bundled.join(file)).unwrap(),
                fs::read(original.join(file)).unwrap()
            );
        }
        assert_eq!(
            fs::read(bundled.join("LICENSE")).unwrap(),
            include_bytes!("../../LICENSE")
        );
        assert_eq!(fs::read_dir(bundled.join("src")).unwrap().count(), 1);
        panda(&bundled, &["check", "--locked"], 0);
        let manifest = fs::read_to_string(app.join("Panda.toml")).unwrap();
        assert!(manifest.contains("# keep this comment"));
        assert!(manifest.contains(&format!(
            r#"{name} = {{ path = "vendor/{name}", version = "*" }}"#
        )));
    }
    fs::write(
        app.join("src/main.panda"),
        r#"use base64
use csv
use hex
use url

fn main()
  fails base64.Error, csv.Error, hex.Error, url.Error
  uses Console

  do print(try base64.encode("Hi".bytes()))
  let rows = try csv.parse("one,\ntwo")
  do print(rows.length())
  do print(try hex.encode("Hi".bytes()))
  do print(try url.encode_component("A B"))
"#,
    )
    .unwrap();
    let moved = temp.0.join("moved");
    fs::rename(&app, &moved).unwrap();
    panda(&moved, &["verify"], 0);
    assert_eq!(
        panda(&moved, &["run", "--locked"], 0).stdout,
        b"SGk=\n2\n4869\nA%20B\n"
    );
    panda(&moved, &["pkg", "pack", "--source", "-o", "../portable"], 0);
    panda(&temp.0.join("portable"), &["verify"], 0);
    fs::write(moved.join("vendor/hex/src/hex.panda"), "# edited").unwrap();
    panda(&moved, &["check", "--locked"], 1);
}

#[test]
fn removal_preserves_the_copy_and_readdition_requires_matching_contents() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let add = ["pkg", "add", "hex", "--sdk", "--version", "^0.1"];
    let remove = ["pkg", "remove", "hex"];
    panda(&app, &add, 0);
    let added = snapshot(&app);
    assert!(String::from_utf8_lossy(&added[0]).contains(r#"version = "^0.1""#));
    let source = app.join("vendor/hex/src/hex.panda");
    let original = same_file::Handle::from_path(&source).unwrap();
    panda(&app, &add, 1);
    panda(&app, &remove, 0);
    panda(&app, &add, 0);
    assert_eq!(snapshot(&app), added);
    assert_eq!(same_file::Handle::from_path(&source).unwrap(), original);
    drop(original);
    panda(&app, &remove, 0);
    let removed = snapshot(&app);
    let extra = source.with_file_name("other.panda");
    fs::write(&extra, "pub fn other() => 1\n").unwrap();
    panda(&app, &add, 1);
    assert_eq!(snapshot(&app), removed);
    fs::remove_file(extra).unwrap();
    fs::write(&source, "# local edit\n").unwrap();
    panda(&app, &add, 1);
    assert_eq!(fs::read(&source).unwrap(), b"# local edit\n");
    assert_eq!(snapshot(&app), removed);
}

#[test]
fn sdk_options_and_failed_resolution_leave_no_dependency_or_partial_copy() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let before = snapshot(&app);
    for args in [
        &["pkg", "add", "--sdk"][..],
        &["pkg", "add", "hex", "--sdk", "--sdk"],
        &["pkg", "add", "hex", "--sdk", "--path", "../hex"],
        &[
            "pkg", "add", "hex", "--sdk", "--git", "../hex", "--rev", "main",
        ],
        &["pkg", "add", "hex", "--sdk", "--rev", "main"],
        &["pkg", "remove", "hex", "--sdk"],
    ] {
        panda(&app, args, 2);
    }
    for name in ["zlib", "unknown", "../hex"] {
        panda(&app, &["pkg", "add", name, "--sdk"], 1);
    }
    for requirement in ["^3", "invalid"] {
        panda(
            &app,
            &["pkg", "add", "hex", "--sdk", "--version", requirement],
            1,
        );
        assert!(!app.join("vendor").exists());
        assert_eq!(snapshot(&app), before);
    }
    let library = temp.package("csv", true);
    let original = snapshot(&library);
    panda(&library, &["pkg", "add", "csv", "--sdk"], 1);
    assert_eq!(snapshot(&library), original);
    assert!(!library.join("vendor").exists());
}

#[test]
fn sdk_add_preserves_conflicting_directories_and_never_follows_linked_destinations() {
    for path in ["Vendor", "vendor/Hex", "vendor/hex", "vendor/hex/src"] {
        let temp = Temp::new();
        let app = temp.package("app", false);
        let original = snapshot(&app);
        let dir = app.join(path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("note"), "local").unwrap();
        panda(&app, &["pkg", "add", "hex", "--sdk"], 1);
        assert_eq!(snapshot(&app), original);
        assert_eq!(fs::read(dir.join("note")).unwrap(), b"local");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[cfg(unix)]
    for path in ["vendor", "vendor/hex", "vendor/hex/src"] {
        let temp = Temp::new();
        let app = temp.package("app", false);
        let original = snapshot(&app);
        let dir = app.join(path);
        let outside = temp.0.join("outside");
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &dir).unwrap();
        panda(&app, &["pkg", "add", "hex", "--sdk"], 1);
        assert_eq!(snapshot(&app), original);
        assert!(dir.is_symlink());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
}

#[test]
fn bundled_readme_examples_run_with_only_the_documented_dependency() {
    let temp = Temp::new();
    let cases = [
        (
            "base64",
            include_str!("../../sdk/base64/README.md"),
            "54aK54yr8J-QvA\n熊猫🐼\n",
        ),
        ("csv", include_str!("../../sdk/csv/README.md"), "3\n"),
        ("hex", include_str!("../../sdk/hex/README.md"), "00abff\n"),
        (
            "url",
            include_str!("../../sdk/url/README.md"),
            "tag=%E7%8C%AB&flag&tag=&q=a%2Bb\n",
        ),
    ];
    for (name, doc, expected) in cases {
        let app = temp.package(&format!("demo_{name}"), false);
        let install = format!("panda pkg add {name} --sdk");
        assert!(doc.contains(&install));
        let args: Vec<_> = install.split_whitespace().skip(1).collect();
        panda(&app, &args, 0);
        let api = panda(&app, &["doc", &format!("vendor/{name}"), "--locked"], 0);
        assert!(
            String::from_utf8(api.stdout)
                .unwrap()
                .contains(&format!("fn {name}."))
        );
        let source = doc
            .split_once("```panda\n")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        fs::write(app.join("src/main.panda"), source).unwrap();
        panda(&app, &["verify"], 0);
        let mut command = Command::new(env!("CARGO_BIN_EXE_panda"));
        if name == "csv" {
            command.stdin(
                fs::File::open(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/examples/csv_to_json/orders.csv"
                ))
                .unwrap(),
            );
        }
        let result = command
            .current_dir(&app)
            .args(["run", "--locked"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{name}: {result:?}");
        assert_eq!(result.stdout, expected.as_bytes(), "{name}");
    }
}

#[test]
fn bundled_base64_consumes_a_granted_binary_file() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    panda(&app, &["pkg", "add", "base64", "--sdk"], 0);
    let example = include_str!("../../sdk/base64/README.md")
        .split_once("## Encoding a binary file")
        .unwrap()
        .1
        .split_once("```panda\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    fs::write(app.join("src/main.panda"), example).unwrap();
    panda(&app, &["verify"], 0);
    fs::write(app.join("input.bin"), [0x00, 0xff, 0x41]).unwrap();
    let denied = panda(&app, &["run", "--locked"], 1);
    assert!(denied.stdout.is_empty());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("fs.FileError"));
    let allowed = panda(&app, &["run", "--locked", "--allow-read", "input.bin"], 0);
    assert_eq!(allowed.stdout, b"AP9B\n");
}
