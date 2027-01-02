//! Project tests use separate roots to exercise relocation and avoid shared state.
use panda_lang::project::{Lock, Project, create, edit_dependency};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "panda-project-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn package(&self, name: &str, library: bool) -> PathBuf {
        let path = self.0.join(name);
        create(&path, library).unwrap();
        path
    }
}

// Nonconforming manifests can still be authored by hand.
fn rename_package(root: &Path, name: &str) {
    let path = root.join("Panda.toml");
    let mut doc = fs::read_to_string(&path)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    doc["package"]["name"] = toml_edit::value(name);
    fs::write(path, doc.to_string()).unwrap();
    Project::open(root, Lock::Update).unwrap();
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn lock_is_relocatable_and_checks_dependency_contents() {
    let mut locks = vec![];
    for _ in 0..2 {
        let temp = Temp::new();
        let app = temp.package("my-app", false);
        let lib = temp.package("numbers", true);
        edit_dependency(&app, "numbers", Some(("../numbers", "^0.1"))).unwrap();
        let project = Project::open(&app, Lock::Locked).unwrap();
        assert_eq!(project.name(), "my_app");
        assert_eq!(project.files().count(), 5);
        let lock = app.join("Panda.lock");
        let first = fs::read_to_string(&lock).unwrap();
        assert!(first.contains("sha256"));
        assert!(!first.contains(".."));
        fs::write(
            app.join("src/main.panda"),
            "fn main()\n  uses Console\n\n  do print(7)\n",
        )
        .unwrap();
        Project::open(&app, Lock::Locked).unwrap();
        fs::write(
            lib.join("src/math/square_test.panda"),
            "fn test_example()\n  assert(true)\n",
        )
        .unwrap();
        let issue = Project::open(&app, Lock::Locked).unwrap_err();
        assert!(issue.rendered.contains("stale"));
        assert_eq!(fs::read_to_string(&lock).unwrap(), first);
        Project::open(&app, Lock::Update).unwrap();
        assert_ne!(fs::read_to_string(&lock).unwrap(), first);
        locks.push(first);
    }
    assert_eq!(locks[0], locks[1]);
}

#[test]
fn format_one_hashes_sorted_length_prefixed_utf8_bytes() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let lib = temp.package("numbers", true);
    fs::remove_file(lib.join("src/math/square_test.panda")).unwrap();
    fs::write(lib.join("src/values.panda"), "# 🐼\r\n").unwrap();
    fs::write(
        lib.join("src/math/square.panda"),
        "pub fn seven() -> Int\n  7\n",
    )
    .unwrap();
    edit_dependency(&app, "numbers", Some(("../numbers", "*"))).unwrap();
    let lock = fs::read_to_string(app.join("Panda.lock")).unwrap();
    // SHA-256 of math.square, its source, values and its source, each prefixed with
    // the UTF-8 byte count as a big-endian u64. Line endings are significant.
    assert!(lock.contains("8eb8d31fbdb4531c0104eb923478035e282501eaaf1e78fec61966094aeee93c"));
}

#[test]
fn dependencies_are_transactional_and_check_every_requirement() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let lib = temp.package("numbers", true);
    let manifest = app.join("Panda.toml");
    let original = format!("# keep\n{}", fs::read_to_string(&manifest).unwrap());
    fs::write(&manifest, &original).unwrap();
    let lock = app.join("Panda.lock");
    let before = fs::read(&lock).unwrap();
    for (name, path, version, reason) in [
        ("numbers", "../numbers", "^1", "does not satisfy"),
        ("fake", "../numbers", "*", "expected package"),
        ("numbers", "../numbers", "xx", "invalid version"),
        ("numbers", "/unrelated", "*", "relative path"),
        ("numbers", "C:unrelated", "*", "relative path"),
        ("numbers", "C:/unrelated", "*", "relative path"),
        ("missing", "../missing", "*", "missing"),
        ("app", ".", "*", "cycle"),
    ] {
        let e = edit_dependency(&app, name, Some((path, version))).unwrap_err();
        assert!(e.rendered.contains(reason), "{e}");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), original);
        assert_eq!(fs::read(&lock).unwrap(), before);
    }
    edit_dependency(&app, "numbers", Some(("../numbers", "=0.1.0"))).unwrap();
    assert!(fs::read_to_string(&manifest).unwrap().starts_with("# keep"));
    assert!(
        edit_dependency(&lib, "app", Some(("../app", "*")))
            .unwrap_err()
            .rendered
            .contains("cycle")
    );
    assert!(edit_dependency(&app, "numbers", Some(("../numbers", "*"))).is_err());
    edit_dependency(&app, "numbers", None).unwrap();
    assert_eq!(fs::read(&lock).unwrap(), before);
    assert!(edit_dependency(&app, "numbers", None).is_err());
}

#[test]
fn diamond_deduplicates_one_package_but_rejects_a_second_source_or_an_incompatible_edge() {
    let tmp = Temp::new();
    let app = tmp.package("app", false);
    let left = tmp.package("left", true);
    let right = tmp.package("right", true);
    tmp.package("shared", true);
    edit_dependency(&left, "shared", Some(("../shared", "*"))).unwrap();
    edit_dependency(&right, "shared", Some(("../shared", "^0.1"))).unwrap();
    edit_dependency(&app, "left", Some(("../left", "*"))).unwrap();
    edit_dependency(&app, "right", Some(("../right", "*"))).unwrap();
    let p = Project::open(&app, Lock::Locked).unwrap();
    assert_eq!(p.files().count(), 9);
    let manifest = right.join("Panda.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, text.replace("^0.1", "^2")).unwrap();
    assert!(
        Project::open(&app, Lock::Read)
            .unwrap_err()
            .rendered
            .contains("does not satisfy")
    );
    create(&right.join("shared"), true).unwrap();
    fs::write(&manifest, text.replace("../shared", "shared")).unwrap();
    assert!(
        Project::open(&app, Lock::Read)
            .unwrap_err()
            .rendered
            .contains("conflicting sources")
    );
}

#[test]
fn dependency_depth_includes_the_tail_of_a_shared_package() {
    let temp = Temp::new();
    let package = |name: &str, dependencies: &[&str]| {
        let path = temp.0.join(name);
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("src/lib.panda"), "").unwrap();
        let mut text = format!("[package]\nname='{name}'\nversion='0.1.0'\n[dependencies]\n");
        for dep in dependencies {
            text.push_str(&format!("{dep} = {{path='../{dep}', version='*'}}\n"));
        }
        fs::write(path.join("Panda.toml"), text).unwrap();
        path
    };
    package("leaf", &[]);
    package("common", &["leaf"]);
    let mut next = String::from("common");
    for i in 0..62 {
        let name = format!("p{i}");
        package(&name, &[&next]);
        next = name;
    }
    // 'common' is visited first and reused deep in the longer branch.
    let valid = package("valid", &["common", "p60"]);
    assert_eq!(
        Project::open(&valid, Lock::Read).unwrap().files().count(),
        64
    );
    for (name, dependencies) in [("shared", vec!["common", "p61"]), ("direct", vec!["p61"])] {
        let root = package(name, &dependencies);
        let err = Project::open(&root, Lock::Update).unwrap_err();
        assert!(err.rendered.contains("nesting limit"), "{err}");
        assert!(!root.join("Panda.lock").exists());
    }
}

#[test]
fn project_filenames_require_exact_spelling_and_all_case_aliases_are_protected() {
    for (original, alias) in [
        ("Panda.toml", "panda.toml"),
        ("Panda.lock", "PANDA.LOCK"),
        ("Panda.lock", "Panda.locK"),
    ] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let before = fs::read(app.join(original)).unwrap();
        for cmd in ["build", "doc"] {
            panda(&app, &[cmd, "-o", alias], 1);
            assert_eq!(fs::read(app.join(original)).unwrap(), before);
        }
        // Some case-insensitive filesystems treat a case-only rename as
        // a no-op. Use a distinct intermediate name to set up the alias.
        fs::rename(app.join(original), app.join("saved")).unwrap();
        fs::rename(app.join("saved"), app.join(alias)).unwrap();
        for args in [
            &["verify"][..],
            &["build", "-o", alias],
            &["doc", "-o", alias],
            &["pkg", "lock"],
        ] {
            let result = panda(&app, args, 1);
            assert!(String::from_utf8_lossy(&result.stderr).contains(original));
            assert_eq!(fs::read(app.join(alias)).unwrap(), before);
        }
        fs::write(
            app.join("standalone.panda"),
            "fn main()\n  uses Console\n\n  do print(7)\n",
        )
        .unwrap();
        let out = panda(&app, &["build", "standalone.panda", "-o", alias], 1);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&format!("distinct from {original}"))
        );
        assert_eq!(fs::read(app.join(alias)).unwrap(), before);
        let empty = temp.0.join("empty");
        fs::create_dir(&empty).unwrap();
        fs::write(empty.join(alias), "keep").unwrap();
        panda(&empty, &["init"], 1);
        assert_eq!(fs::read_dir(&empty).unwrap().count(), 1);
    }
}

#[test]
fn rejects_unknown_manifest_fields_and_overwriting_sources() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let p = Project::open(&app, Lock::Read).unwrap();
    for path in [
        "src/main.panda",
        "src/../src/new.panda",
        "outside.panda",
        "Panda.lock",
        "Panda.toml",
    ] {
        assert!(p.validate_output(&app.join(path)).is_err());
        let report = json_output(&app, &["doc", "--json", "-o", path], 1);
        assert_eq!(report["diagnostics"][0]["code"], "E0001");
    }
    assert!(create(&app, false).is_err());
    fs::write(
        app.join("Panda.toml"),
        "[package]\nname='x'\nversion='0.1.0'\nscript='cmd'\n",
    )
    .unwrap();
    assert!(
        Project::open(&app, Lock::Read)
            .unwrap_err()
            .rendered
            .contains("unknown field")
    );
}

#[cfg(unix)]
#[test]
fn symlinked_inputs_are_not_followed() {
    use std::os::unix::fs::symlink;
    let temp = Temp::new();
    let app = temp.package("app", false);
    let other = temp.package("other", true);
    let link = app.join("src/shared.panda");
    symlink(other.join("src/math/square.panda"), &link).unwrap();
    assert!(
        Project::open(&app, Lock::Read)
            .unwrap_err()
            .rendered
            .contains("regular file")
    );
    fs::remove_file(link).unwrap();
    let lock = app.join("Panda.lock");
    fs::remove_file(&lock).unwrap();
    symlink(other.join("Panda.lock"), lock).unwrap();
    assert!(edit_dependency(&app, "other", Some(("../other", "*"))).is_err());
    assert!(
        !fs::read_to_string(app.join("Panda.toml"))
            .unwrap()
            .contains("other")
    );
    Project::open(&other, Lock::Locked).unwrap();
}

fn module_path(root: &Path, name: &str) -> PathBuf {
    let dir = root.join("src").join(name);
    fs::create_dir_all(&dir).unwrap();
    let stem = match name {
        "myTools" => "tools",
        _ => name,
    };
    dir.join(format!("{stem}.panda"))
}

fn copy_sources(src: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        let target = dest.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_sources(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn program(files: &[(&str, &str)]) -> (Temp, Project) {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for &(name, text) in files {
        let path = if name == "main" {
            app.join("src/main.panda")
        } else {
            module_path(&app, name)
        };
        fs::write(path, text).unwrap();
    }
    let project = Project::open(&app, Lock::Locked).unwrap();
    (temp, project)
}

#[test]
fn two_clean_projects_build_byte_for_byte_and_run() {
    let mut wasm = vec![];
    for _ in 0..2 {
        let (_temp, p) = program(&[]);
        let bytes = p.compile(false, true).unwrap();
        let mut out = vec![];
        panda_lang::execute(&bytes, &mut out).unwrap();
        assert_eq!(out, b"144\n");
        wasm.push(bytes);
    }
    assert_eq!(wasm[0], wasm[1]);
}

#[test]
fn imported_types_methods_variants_and_aliases_share_the_checked_program() {
    let (_temp, p) = program(&[
        (
            "data",
            "pub type Item\n  pub init\n  pub n: Int\n\nextend Item\n  pub fn number() -> Int\n    @n\n\npub type Problem\n  Negative\n  TooLarge\n\npub effects Report = Console\n\nfn local() -> Int\n  11\n\npub fn read(_ n: Int) -> Item\n  fails Problem\n  if n < 0\n    fail Negative\n  Item(n: local())",
        ),
        (
            "second",
            "fn local() -> Int\n  22\n\npub fn other() -> Int\n  local()",
        ),
        (
            "main",
            "use data.Item\nuse data.Problem\nuse data.Report\nuse data.read\nuse second.other\n\nfn show(_ n: Int)\n  uses Report\n  match read(n)\n    Ok(value) -> do print(value.number())\n    Err(problem) ->\n      match problem\n        Negative -> do print(-1)\n        TooLarge -> do print(-2)\n\nfn main()\n  uses Console\n\n  do show(7)\n  do show(-1)\n  do print(other())\n  do print(Item(n: 33).number())",
        ),
    ]);
    let bytes = p.compile(false, true).unwrap();
    let mut out = vec![];
    panda_lang::execute(&bytes, &mut out).unwrap();
    assert_eq!(out, b"11\n-1\n22\n33\n");
}

#[test]
fn visibility_checks_names_signatures_receivers_and_effects() {
    let data = "pub type Item\n  pub init\n  pub n: Int\n\nextend Item\n  fn secret() -> Int\n    @n\n\nfn local() -> Int\n  0\n\neffects Hidden = Network";
    for (file, main, reason) in [
        (data, "use data.local\nfn main()\n  local()", "private"),
        (data, "fn main()\n  local()", "unknown function"),
        (
            data,
            "use data.Item\nfn main()\n  uses Console\n\n  do print(Item(n: 1).secret())",
            "private",
        ),
        (
            data,
            "use data.Item\nextend Item\n  fn extra() -> Int\n    @n",
            "declared in this module",
        ),
        (
            data,
            "fn bypass()\n  uses demo.data.Hidden\n  ()",
            "import an effect",
        ),
        (data, "use data.Item\nuse data.Item", "duplicate"),
        (
            "type Item\n  n: Int\npub fn expose() -> Item\n  Item(n: 1)",
            "",
            "exposes private",
        ),
        (
            "type Item\n  n: Int\npub type Pair\n  pub child: Item",
            "",
            "exposes private",
        ),
        (
            "fn main()\n  uses Console\n\n  do print(3)",
            "",
            "only the root",
        ),
        (
            "pub effects Report = Console",
            "use data.Hidden",
            "unknown import",
        ),
        (
            "pub type Mood\n  Happy",
            "use data.Mood\nfn main()\n  let Happy = 1",
            "variant",
        ),
        (
            "pub type Mood\n  Happy",
            "use data.Mood\nfn f(_ Happy: Int)\n  ()",
            "variant",
        ),
    ] {
        let (_temp, p) = program(&[("data", file), ("main", main)]);
        let e = p.check(true).unwrap_err();
        assert!(e.rendered.contains(reason), "{file} {main}\n{e}");
    }
}

#[test]
fn project_diagnostics_map_each_primary_related_and_review_edit_to_its_own_file() {
    let action = "pub fn 显示()\n  uses Console\n  do print(2)";
    let main = "# 🐼\nuse data.显示\nfn invoke()\n  do 显示()";
    let (_temp, p) = program(&[("data", action), ("main", main)]);
    let e = p.check(true).unwrap_err();
    assert!(e.rendered.contains("main.panda:4:6: error:"), "{e}");
    assert!(e.rendered.contains("data.panda:1:8: note:"), "{e}");
    assert_eq!(
        e.diagnostic["primary"]["startByte"],
        main.rfind('显').unwrap()
    );
    assert_eq!(
        e.diagnostic["related"][0]["location"]["startByte"],
        action.find('显').unwrap()
    );
    let main = "# 🐼\nuse data.显示\nfn main()\n  uses Console\n\n  显示()";
    let (_temp, p) = program(&[("data", action), ("main", main)]);
    let e = p.check(true).unwrap_err();
    let edit = &e.diagnostic["suggestions"][0]["edits"][0];
    assert_eq!(edit["startByte"], main.rfind('显').unwrap());
    assert!(edit["file"].as_str().unwrap().ends_with("main.panda"));
    let (_temp, p) = program(&[("main", "use bad\n")]);
    assert_eq!(
        p.check(true).unwrap_err().diagnostic["primary"]["startByte"],
        4
    );
    let (_temp, p) = program(&[("zzz", "fn 🐼")]);
    let e = p.check(true).unwrap_err();
    assert!(e.rendered.contains("zzz.panda:1:4: error:"));
    assert_eq!(e.diagnostic["primary"]["endByte"], 7);
}

#[test]
fn packages_need_direct_edges_and_imported_names_have_nominal_identity() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let lib = temp.package("lib", true);
    let transit = temp.package("transit", true);
    edit_dependency(&lib, "transit", Some(("../transit", "*"))).unwrap();
    fs::write(
        module_path(&transit, "data"),
        "pub type Item\n  pub init\n  pub n: Int\npub fn make() -> Item\n  Item(n: 3)",
    )
    .unwrap();
    fs::write(
        module_path(&lib, "api"),
        "use transit.data.make\npub fn call() -> Int\n  make().n",
    )
    .unwrap();
    edit_dependency(&app, "lib", Some(("../lib", "*"))).unwrap();
    let main = app.join("src/main.panda");
    fs::write(
        &main,
        "use lib.api.call\nfn main()\n  uses Console\n\n  do print(call())",
    )
    .unwrap();
    let p = || Project::open(&app, Lock::Locked).unwrap();
    let mut output = vec![];
    panda_lang::execute(&p().compile(false, true).unwrap(), &mut output).unwrap();
    assert_eq!(output, b"3\n");
    fs::write(&main, "use transit.data.make").unwrap();
    assert!(
        p().check(true)
            .unwrap_err()
            .rendered
            .contains("direct dependency")
    );
    edit_dependency(&app, "transit", Some(("../transit", "*"))).unwrap();
    fs::write(
        main,
        "use transit.data.make\ntype Item\n  n: Int\nfn consume(_ x: Item)\n  ()\nfn main()\n  consume(make())",
    )
    .unwrap();
    let e = p().check(true).unwrap_err();
    assert_eq!(e.diagnostic["expected"], "app.Item");
    assert_eq!(e.diagnostic["actual"], "transit.data.Item");
}

use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Output},
};

fn panda(dir: &Path, args: &[&str], code: i32) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_panda"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
    out
}

#[path = "projects/schemas.rs"]
mod schemas;

fn json_output(dir: &Path, args: &[&str], code: i32) -> Value {
    let out = panda(dir, args, code);
    assert!(out.stderr.is_empty(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let schema = if args.starts_with(&["pkg", "generate"]) {
        "generate"
    } else {
        args[0]
    };
    schemas::validate(schema, &report);
    assert_eq!(report["ok"], code == 0, "{args:?}: {report}");
    report
}

#[test]
fn cli_builds_relocated_projects_for_three_hosts_and_protects_inputs() {
    let mut artifacts = vec![];
    for _ in 0..2 {
        let temp = Temp::new();
        panda(&temp.0, &["init", "demo"], 0);
        let demo = temp.0.join("demo");
        panda(&temp.0, &["init", "demo"], 1);
        assert_eq!(
            json_output(&demo, &["check", "--json", "--locked"], 0),
            json!({"version":1,"ok":true,"diagnostics":[]})
        );
        assert!(panda(&demo, &["build", "--locked"], 0).stdout.is_empty());
        let artifact = demo.join("target/wasm/demo.wasm");
        artifacts.push((
            fs::read(&artifact).unwrap(),
            fs::read(demo.join("Panda.lock")).unwrap(),
        ));
        let run = panda(
            &temp.0,
            &["run", "demo", "--profile", "memory", "--no-last-use"],
            0,
        );
        assert_eq!(run.stdout, b"144\n");
        assert_eq!(
            serde_json::from_slice::<Value>(&run.stderr).unwrap()["lastUse"],
            false
        );
        let node = Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
            .arg(artifact)
            .output()
            .unwrap();
        assert!(node.status.success(), "{node:?}");
        assert_eq!(node.stdout, run.stdout);
        panda(&demo, &["build", "--target", "native", "--locked"], 0);
        let native = Command::new(
            demo.join("target/native/demo")
                .with_extension(std::env::consts::EXE_EXTENSION),
        )
        .output()
        .unwrap();
        assert!(native.status.success(), "{native:?}");
        assert_eq!(native.stdout, run.stdout);
        for target in [
            "Panda.toml",
            "Panda.lock",
            "src/main.panda",
            "src/math/square.panda",
            "src/math/square_test.panda",
        ] {
            let original = fs::read(demo.join(target)).unwrap();
            panda(&demo, &["build", "-o", target], 1);
            assert_eq!(fs::read(demo.join(target)).unwrap(), original);
        }
        fs::write(
            demo.join("src/main.panda"),
            "fn main()\n  uses Console\n\n  do print(5)\n  print(7)",
        )
        .unwrap();
        assert!(panda(&demo, &["run"], 1).stdout.is_empty());
        panda(&demo, &["build"], 1);
        assert_eq!(
            fs::read(demo.join("target/wasm/demo.wasm")).unwrap(),
            artifacts.last().unwrap().0
        );
    }
    assert_eq!(artifacts[0], artifacts[1]);
}

#[test]
fn cli_checks_locked_content_without_rewriting_and_updates_on_request() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    panda(&temp.0, &["init", "numbers", "--lib"], 0);
    panda(
        &app,
        &[
            "pkg",
            "add",
            "numbers",
            "--path",
            "../numbers",
            "--version",
            "^0.1",
        ],
        0,
    );
    fs::write(
        app.join("src/main.panda"),
        "use numbers.math.square\nfn main()\n  uses Console\n\n  match square(7)\n    Ok(n) -> do print(n)\n    Err(_) -> ()",
    )
    .unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"49\n");
    let dep = temp.0.join("numbers/src/math/square.panda");
    let lock = app.join("Panda.lock");
    let original = fs::read(&lock).unwrap();
    fs::write(
        &dep,
        fs::read_to_string(&dep).unwrap().replace("n * n", "n + n"),
    )
    .unwrap();
    for action in ["build", "test", "run", "check"] {
        panda(&app, &[action, "--locked"], 1);
        assert_eq!(fs::read(&lock).unwrap(), original);
    }
    let fail = json_output(&app, &["check", "--json", "--locked"], 1);
    assert_eq!(fail["diagnostics"][0]["code"], "E0001");
    panda(&app, &["pkg", "lock"], 0);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"14\n");
    assert_ne!(fs::read(&lock).unwrap(), original);
    panda(&app, &["pkg", "remove", "numbers"], 0);
    let err = json_output(&app, &["check", "--json", "--locked"], 1);
    assert_eq!(err["diagnostics"][0]["code"], "E0204");
}

#[test]
fn tests_skip_scripts_and_dependency_suites_and_report_failures() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let dep = temp.package("lib", true);
    fs::write(
        dep.join("src/test.panda"),
        "fn test_unrelated()\n  assert(false)",
    )
    .unwrap();
    edit_dependency(&app, "lib", Some(("../lib", "*"))).unwrap();
    let report = json_output(&app, &["test", "--json"], 0);
    assert_eq!(report["tests"].as_array().unwrap().len(), 2);
    assert!(
        report["tests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["passed"] == true)
    );
    let main = app.join("src/main.panda");
    fs::write(
        &main,
        "fn main()\n  uses Console\n\n  do print(777)\nfn test_wrong()\n  assert(false)",
    )
    .unwrap();
    let fail = json_output(&app, &["test", "--json"], 1);
    assert_eq!(fail["ok"], false);
    let failed = &fail["tests"][0];
    assert_eq!(failed["name"], "app.test_wrong");
    assert_eq!(failed["passed"], false);
    assert_eq!(failed["status"], "assertionFailed");
    assert_eq!(failed["assertions"], 1);
    assert_eq!(
        failed["failureLocation"]["startByte"],
        fs::read_to_string(&main).unwrap().find("assert").unwrap()
    );
    let text = String::from_utf8(panda(&app, &["test"], 1).stdout).unwrap();
    assert_eq!(
        text,
        format!(
            "FAILED app.test_wrong\n  assertion failed at {}:6:3\nok app.math.test_square\nok app.math.test_overflow\n2 passed, 1 failed\n",
            Path::new(".").join("src").join("main.panda").display()
        )
    );
    for invalid in [
        "fn test_f(_ x: String)\n  assert(true)",
        "fn test_f(mut _ x: Int)\n  assert(true)",
        "fn test_f() -> Bool\n  true",
        "fn test_f()\n  uses Console\n  do print(7)\n  assert(true)",
        "fn test_f()\n  fails Overflow\n  assert(true)",
        "fn test_f() -> Int\n  7",
    ] {
        fs::write(&main, invalid).unwrap();
        let issue = json_output(&app, &["test", "--json"], 1);
        assert_eq!(issue["diagnostics"][0]["code"], "E1001");
        assert_eq!(issue["diagnostics"][0]["kind"], "invalid_test_signature");
        assert!(issue.get("tests").is_none());
        assert!(String::from_utf8_lossy(&panda(&app, &["test"], 1).stderr).contains("E1001"));
    }
    for args in [
        vec!["test", "--target", "native"],
        vec!["check", "--locked", "src/main.panda"],
        vec!["new"],
        vec!["add", "lib"],
        vec!["build", "--locked", "--locked"],
    ] {
        panda(&app, &args, 2);
    }
}

#[test]
fn formatting_is_idempotent_and_preserves_the_wasm_of_all_single_file_examples() {
    use panda_lang::{
        compile,
        project::{EditMode, edit},
    };
    let temp = Temp::new();
    let file = temp.0.join("program.panda");
    for dir in ["0.1", "0.2", "0.3", "design"] {
        for entry in fs::read_dir(Path::new("examples").join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|s| s != "panda") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let unformatted = text.replace('\n', "  \r\n");
            fs::write(&file, &unformatted).unwrap();
            let before = compile(&unformatted).unwrap();
            edit(&file, EditMode::Format, false).unwrap();
            let formatted = fs::read_to_string(&file).unwrap();
            assert_eq!(formatted, text, "run panda fmt {}", path.display());
            assert_eq!(before, compile(&formatted).unwrap(), "{path:?}");
            assert!(
                edit(&file, EditMode::Format, true).unwrap().is_empty(),
                "{path:?}"
            );
        }
    }
}

#[test]
fn formatter_checks_every_file_before_committing_and_skips_dependencies() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("dep", true);
    fs::remove_file(dep.join("src/math/square_test.panda")).unwrap();
    let other = dep.join("src/math/square.panda");
    let messy = "pub fn   value(  )->Int\n     7\n";
    fs::write(&other, messy).unwrap();
    edit_dependency(&app, "dep", Some(("../dep", "*"))).unwrap();
    assert!(panda(&app, &["fmt", "--dry-run"], 0).stdout.is_empty());
    let main = app.join("src/main.panda");
    let src = "use dep . math . value\r\n# keep 🐼\r\nfn main()\n  uses Console\n\n  do   print(   value(  ) ) # hi";
    fs::write(&main, src).unwrap();
    let bad = app.join("src/z.panda");
    fs::write(&bad, "fn unfinished()").unwrap();
    panda(&app, &["fmt"], 1);
    assert_eq!(fs::read_to_string(&main).unwrap(), src);
    fs::remove_file(bad).unwrap();
    let preview = json_output(&app, &["fmt", "--json", "--dry-run"], 0);
    assert_eq!(preview["edits"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&main).unwrap(), src);
    let output = json_output(&app, &["fmt", "--json"], 0);
    assert_eq!(preview["edits"], output["edits"]);
    assert_eq!(
        fs::read_to_string(&main).unwrap(),
        "use dep.math.value\n# keep 🐼\nfn main()\n  uses Console\n\n  do print(value())  # hi\n"
    );
    assert_eq!(fs::read_to_string(&other).unwrap(), messy);
    assert!(panda(&app, &["fmt", "--dry-run"], 0).stdout.is_empty());
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"7\n");
}

#[test]
fn safe_repairs_are_revision_bound_reviewable_and_idempotent() {
    use sha2::{Digest, Sha256};
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let util = module_path(&app, "tools");
    let one = "# 🐼\nuse tools.answer\nfn main()\n  uses Console\n\n  do print(do answer())\n  let result = do answer()\n";
    let two = "fn n() -> Int\n  42\npub fn answer() -> Int\n  do   n()\n";
    fs::write(&main, one).unwrap();
    fs::write(&util, two).unwrap();
    let preview = json_output(&app, &["fix", "--dry-run", "--json"], 0);
    let list = preview["edits"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        list[0]["sha256"],
        format!("{:x}", Sha256::digest(one.as_bytes()))
    );
    let spans = list[0]["replacements"].as_array().unwrap();
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0]["startByte"], one.find("do answer").unwrap());
    assert_eq!(spans[1]["endByte"], one.rfind("do answer").unwrap() + 3);
    assert_eq!(fs::read_to_string(&main).unwrap(), one);
    assert_eq!(fs::read_to_string(&util).unwrap(), two);
    let applied = json_output(&app, &["fix", "--json"], 0);
    assert_eq!(applied["edits"], preview["edits"]);
    assert_eq!(
        fs::read_to_string(&main).unwrap(),
        one.replace("do answer", "answer")
    );
    assert_eq!(
        fs::read_to_string(util).unwrap(),
        two.replace("do   n", "n")
    );
    assert_eq!(panda(&app, &["run"], 0).stdout, b"42\n");
    assert!(panda(&app, &["fix", "--dry-run"], 0).stdout.is_empty());
    let file = temp.0.join("script.panda");
    fs::write(
        &file,
        "fn f() -> Int\n  7\nfn main()\n  uses Console\n\n  do print(do f())",
    )
    .unwrap();
    panda(&temp.0, &["fix", "script.panda"], 0);
    assert_eq!(panda(&temp.0, &["run", "script.panda"], 0).stdout, b"7\n");
}

#[test]
fn repairs_never_widen_permissions_choose_recovery_or_edit_dependency_files() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let util = module_path(&app, "tools");
    let redundant = "fn n() -> Int\n  7\nfn m() -> Int\n  do n()";
    fs::write(&util, redundant).unwrap();
    for (text, code) in [
        ("fn main()\n  uses Console\n\n  print(7)", "E0502"),
        ("fn emit()\n  do print(7)", "E0501"),
        (
            "fn set(mut _ n: Int)\n  n = 1\nfn main()\n  mut x = 0\n  set(x)",
            "E0401",
        ),
        ("fn main()\n  let x = 0\n  x = 1", "E0401"),
        (
            "type Point\n  x: Int\n  y: Int\nfn main()\n  let x = 1\n  let y = 2\n  discard Point(x, y)",
            "E0307",
        ),
        (
            "type Point\n  x: Int\n  y: Int\nfn main()\n  discard Point(y: 2, x: 1)",
            "E0307",
        ),
        ("fn f() -> Int\n  try (1 + 1)", "E0602"),
        ("fn main()\n  1 + 1", "E0601"),
        (
            "fn consume(take _ data: Buffer[Int])\n  ()\nfn main()\n  let b = Buffer(1,0)\n  consume(b)",
            "E0805",
        ),
        (
            "effects Log = Console\nfn emit()\n  uses Log\n  print(3)",
            "E0502",
        ),
    ] {
        fs::write(&main, text).unwrap();
        let issue = json_output(&app, &["fix", "--json"], 1);
        assert_eq!(issue["diagnostics"][0]["code"], code, "{text}\n{issue}");
        assert_eq!(fs::read_to_string(&main).unwrap(), text);
        assert_eq!(fs::read_to_string(&util).unwrap(), redundant);
    }
    fs::write(main, "fn main()\n  uses Console\n\n  do print(42)").unwrap();
    let dep = temp.package("dep", true);
    let file = dep.join("src/error.panda");
    fs::write(&file, redundant).unwrap();
    edit_dependency(&app, "dep", Some(("../dep", "*"))).unwrap();
    panda(&app, &["fix", "--safe"], 2);
    panda(&app, &["fix"], 1);
    assert_eq!(fs::read_to_string(file).unwrap(), redundant);
    assert_eq!(fs::read_to_string(util).unwrap(), redundant);
}

#[path = "projects/modules.rs"]
mod modules;

#[path = "projects/queries.rs"]
mod queries;

#[path = "projects/call_diagnostics.rs"]
mod call_diagnostics;
#[path = "projects/review.rs"]
mod review;

#[path = "projects/verification.rs"]
mod verification;

#[path = "projects/workspace.rs"]
mod workspace;

#[test]
fn project_guide_commands_and_source_snippets_stay_executable() {
    let guide = include_str!("../docs/compiler/projects.md");
    let blocks = |tag: &'static str| {
        guide.split("```").skip(1).step_by(2).filter_map(move |s| {
            let (lang, body) = s.split_once('\n')?;
            (lang == tag).then_some(body)
        })
    };
    let temp = Temp::new();
    let mut output = vec![];
    for block in blocks("sh") {
        let mut dir = temp.0.clone();
        for line in block.lines() {
            let substitution = r#""$(git -C ../numbers rev-parse HEAD)""#;
            let expanded;
            let line = if line.contains(substitution) {
                let rev = git::commit(&temp.0.join("numbers"));
                expanded = line.replace(substitution, &rev);
                &expanded
            } else {
                line
            };
            let args: Vec<_> = line
                .split_ascii_whitespace()
                .map(|s| s.trim_matches('\''))
                .collect();
            match args.as_slice() {
                ["cd", name] if matches!(*name, "demo" | "app") => dir.push(name),
                ["panda", rest @ ..] => output.push(panda(&dir, rest, 0).stdout),
                _ => panic!("unrecognized quick start line {line}"),
            }
        }
    }
    assert!(output.contains(&b"144\n".to_vec()));
    assert_eq!(
        blocks("panda").next().unwrap(),
        fs::read_to_string(temp.0.join("demo/src/main.panda")).unwrap()
    );
    assert!(
        fs::read_to_string(temp.0.join("demo/API.md"))
            .unwrap()
            .contains("demo.math.square")
    );
    let mut manifests = blocks("toml");
    panda(&temp.0, &["init", "DemoApp"], 0);
    assert_eq!(
        manifests.next().unwrap(),
        fs::read_to_string(temp.0.join("DemoApp/Panda.toml")).unwrap()
    );
    assert_eq!(
        manifests.next().unwrap(),
        include_str!("../examples/0.4/report/Panda.toml")
    );
    let attributes = fs::read_to_string(temp.0.join("demo/.gitattributes")).unwrap();
    assert_eq!(
        attributes,
        "*.panda text eol=lf\nPanda.lock text eol=lf\nPanda.toml text eol=lf\n"
    );
    // The compiler repository also pins line endings for its own test fixtures.
    for rule in attributes.lines() {
        assert!(
            include_str!("../.gitattributes")
                .lines()
                .any(|line| line == rule)
        );
    }
}

fn assert_sample_tests(root: &Path, package: &str) {
    let report = json_output(root, &["test", "--locked", "--json"], 0);
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    for (test, name) in tests.iter().zip(["test_square", "test_overflow"]) {
        assert_eq!(test["name"], format!("{package}.math.{name}"));
        assert_eq!(test["status"], "passed");
        let path = Path::new(test["location"]["file"].as_str().unwrap());
        assert_eq!(root.join(path), root.join("src/math/square_test.panda"));
    }
}

#[test]
fn init_scaffolds_an_existing_directory_once_and_preserves_git_settings() {
    let temp = Temp::new();
    let app = temp.0.join("my-app");
    fs::create_dir(&app).unwrap();
    fs::write(app.join(".gitignore"), "cache/\n").unwrap();
    fs::write(app.join(".gitattributes"), "* text=auto\n").unwrap();
    fs::write(app.join("README.md"), "existing").unwrap();
    panda(&app, &["init"], 0);
    assert_eq!(Project::open(&app, Lock::Locked).unwrap().name(), "my_app");
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"144\n");
    assert_sample_tests(&app, "my_app");
    assert!(panda(&app, &["fmt", "--dry-run"], 0).stdout.is_empty());
    panda(&app, &["lint", "--locked"], 0);
    let manifest = app.join("Panda.toml");
    fs::write(&manifest, "# keep\n").unwrap();
    panda(&app, &["init"], 1);
    assert_eq!(fs::read_to_string(manifest).unwrap(), "# keep\n");
    assert_eq!(
        fs::read_to_string(app.join(".gitignore")).unwrap(),
        "cache/\n"
    );
    assert_eq!(
        fs::read_to_string(app.join(".gitattributes")).unwrap(),
        "* text=auto\n"
    );
    assert_eq!(
        fs::read_to_string(app.join("README.md")).unwrap(),
        "existing"
    );

    let lib = temp.0.join("tools");
    fs::create_dir(&lib).unwrap();
    fs::create_dir(lib.join("src")).unwrap();
    panda(&temp.0, &["init", "--lib", "tools"], 0);
    assert!(!lib.join("src/main.panda").exists());
    assert!(lib.join("src/math/square.panda").is_file());
    assert_sample_tests(&lib, "tools");
}

#[test]
fn init_preserves_a_project_with_only_a_test_file() {
    let temp = Temp::new();
    let root = temp.0.join("existing");
    fs::create_dir_all(root.join("src/math")).unwrap();
    let tests = root.join("src/math/square_test.panda");
    let original = "fn test_custom()\n  assert(true)\n";
    fs::write(&tests, original).unwrap();
    panda(&root, &["init", "--lib"], 0);
    assert_eq!(fs::read_to_string(tests).unwrap(), original);
    assert!(!root.join("src/math/square.panda").exists());
    let report = json_output(&root, &["test", "--locked", "--json"], 0);
    assert_eq!(report["tests"][0]["name"], "existing.math.test_custom");
}

#[test]
fn init_adopts_existing_modules_and_rejects_conflicts_without_writing() {
    let temp = Temp::new();
    let src = temp.0.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(
        src.join("main.panda"),
        "fn main()\n  uses Console\n\n  do print(7)",
    )
    .unwrap();
    let lock = temp.0.join("Panda.lock");
    fs::write(&lock, "keep").unwrap();
    panda(&temp.0, &["init"], 1);
    assert_eq!(fs::read_to_string(&lock).unwrap(), "keep");
    assert!(!temp.0.join("Panda.toml").exists());
    assert!(!temp.0.join(".gitignore").exists());
    fs::remove_file(lock).unwrap();
    panda(&temp.0, &["init", "."], 0);
    assert!(!src.join("math").exists());
    assert_eq!(
        fs::read_to_string(src.join("main.panda")).unwrap(),
        "fn main()\n  uses Console\n\n  do print(7)"
    );
    assert_eq!(panda(&temp.0, &["run", "--locked"], 0).stdout, b"7\n");
    panda(&temp.0, &["init", "missing"], 0);
    assert!(temp.0.join("missing/Panda.lock").is_file());
}

#[cfg(unix)]
#[test]
fn init_rejects_linked_source_directories_before_writing() {
    let temp = Temp::new();
    let other = Temp::new();
    std::os::unix::fs::symlink(&other.0, temp.0.join("src")).unwrap();
    panda(&temp.0, &["init"], 1);
    assert!(!temp.0.join("Panda.toml").exists());
    assert_eq!(fs::read_dir(&other.0).unwrap().count(), 0);
}

#[test]
fn app_name_selects_artifacts_and_package_name_selects_contracts() {
    let temp = Temp::new();
    panda(&temp.0, &["init", "DemoApp"], 0);
    let app = temp.0.join("DemoApp");
    let project = Project::open(&app, Lock::Locked).unwrap();
    assert_eq!(project.name(), "demo_app");
    assert_eq!(project.app_name(), "DemoApp");
    panda(&app, &["verify"], 0);
    panda(&app, &["build", "--locked"], 0);
    let original = fs::read(app.join("target/wasm/DemoApp.wasm")).unwrap();
    let lock = fs::read(app.join("Panda.lock")).unwrap();
    let manifest = app.join("Panda.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, text.replace("DemoApp", "Demo.App 2")).unwrap();
    panda(&app, &["build", "--locked"], 0);
    assert_eq!(
        fs::read(app.join("target/wasm/Demo.App 2.wasm")).unwrap(),
        original
    );
    assert_eq!(fs::read(app.join("Panda.lock")).unwrap(), lock);
    let info = json_output(&app, &["inspect", "square", "--json"], 0);
    assert_eq!(info["symbol"]["name"], "demo_app.math.square");
    panda(&app, &["build", "--target", "native", "--locked"], 0);
    assert!(
        app.join(format!(
            "target/native/Demo.App 2{}",
            std::env::consts::EXE_SUFFIX
        ))
        .is_file()
    );
    for invalid in ["", " ", "..", "../outside", "/abs", "bad:name", "a\\\\b"] {
        fs::write(&manifest, text.replace("DemoApp", invalid)).unwrap();
        panda(&app, &["build"], 1);
    }
    assert!(!app.join("outside.wasm").exists());
}

#[test]
fn artifact_names_are_portable_before_any_project_files_are_written() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let manifest = app.join("Panda.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    for name in [
        "CON",
        "nUl.App",
        "prn",
        "Aux",
        "Com1",
        "lpt9",
        "COM¹",
        "LPT².txt",
        "com³",
        "foo.",
        "foo ",
        "a<b",
        "a>b",
        "a|b",
        "a?b",
        "a*b",
        "a\"b",
        "bad:name",
        "a\\b",
        "Demo.panda",
        "Demo.PANDA",
        ".panda",
        ".PANDA",
        "\u{200d}",
        "\u{3164}",
        " \u{301}",
        "demo\u{202e}txt",
        "Panda.locK",
        "Panda.lock",
        "PANDA.toml",
    ] {
        let mut doc = text.parse::<toml_edit::DocumentMut>().unwrap();
        doc["app"]["name"] = toml_edit::value(name);
        fs::write(&manifest, doc.to_string()).unwrap();
        let problem = Project::open(&app, Lock::Read).unwrap_err();
        assert!(problem.rendered.contains("app.name"), "{name}: {problem}");
        #[cfg(unix)]
        {
            panda(&temp.0, &["init", name], 1);
            assert!(!temp.0.join(name).exists(), "{name}");
        }
    }
    for (name, valid) in [
        ("气".repeat(83), true),
        ("气".repeat(84), false),
        ("com10".into(), true),
        ("Nulled.App".into(), true),
        ("气象站👩‍💻".into(), true),
    ] {
        fs::write(
            &manifest,
            text.replacen(
                "[app]\nname = \"demo\"",
                &format!("[app]\nname = \"{name}\""),
                1,
            ),
        )
        .unwrap();
        assert_eq!(Project::open(&app, Lock::Read).is_ok(), valid);
    }
    let existing = temp.0.join("demo.panda");
    fs::create_dir(&existing).unwrap();
    panda(&existing, &["init"], 1);
    assert_eq!(fs::read_dir(&existing).unwrap().count(), 0);
    panda(&existing, &["init", "--lib"], 0);
    panda(&existing, &["verify"], 0);
}

#[cfg(unix)]
#[test]
fn reserved_device_names_cannot_be_modules_sources_or_outputs() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("src/CoN.panda");
    fs::write(&file, "fn main()\n  uses Console\n\n  do print(7)\n").unwrap();
    panda(&app, &["verify"], 1);
    panda(&app, &["run", "src/CoN.panda"], 1);
    fs::write(
        app.join("standalone.panda"),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    let out = panda(&app, &["build", "standalone.panda", "-o", "nul.txt"], 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("portable output"));
    assert!(!app.join("nul.txt").exists());
}

#[test]
fn init_derives_ascii_words_and_preserves_the_application_name() {
    let temp = Temp::new();
    for (directory, package) in [
        ("HTTP2Server", "http2_server"),
        ("v2API", "v2_api"),
        ("utf8JSON", "utf8_json"),
        ("foo2FA", "foo2_fa"),
        ("UTF8parser", "utf8parser"),
        ("HTTP2client", "http2client"),
        ("MD5sum", "md5sum"),
        ("My❤️App", "my_app"),
        ("Fooℹ️Bar", "foo_bar"),
        ("Foo\u{200d}Bar", "foo_bar"),
        ("Demo\u{200c}App", "demo_app"),
        ("Http\u{3164}Client", "http_client"),
        ("HTT\u{200b}PClient", "http_client"),
        ("\u{2060}_data", "_data"),
        ("raw\u{200c}data", "rawdata"),
        ("Aℹ\u{fe0e}B", "a_b"),
        ("X字\u{e0100}Y", "x_y"),
        ("Demo👩‍💻App", "demo_app"),
        ("👩‍💻Demo", "demo"),
        ("Foo☕️Bar", "foo_bar"),
        ("Foo-👨‍👩‍👧--Bar", "foo_bar"),
        ("My--Demo_App", "my_demo_app"),
    ] {
        panda(&temp.0, &["init", directory], 0);
        let app = temp.0.join(directory);
        let project = Project::open(&app, Lock::Locked).unwrap();
        assert_eq!(project.name(), package);
        assert_eq!(project.app_name(), directory);
        panda(&app, &["verify"], 0);
    }
}

#[test]
fn generated_package_names_are_importable_without_invisible_characters() {
    let temp = Temp::new();
    for (directory, package) in [
        ("My❤️App", "my_app"),
        ("Fooℹ️Bar", "foo_bar"),
        ("Data\u{200d}Set", "data_set"),
    ] {
        panda(&temp.0, &["init", directory, "--lib"], 0);
        let app = temp.package(&format!("consumer_{package}"), false);
        panda(
            &app,
            &["pkg", "add", package, "--path", &format!("../{directory}")],
            0,
        );
        fs::write(
            app.join("src/main.panda"),
            format!("use {package}.math.square\n\nfn main()\n  uses Console\n\n  match square(3)\n    Ok(n) -> do print(n)\n    Err(_) -> ()\n"),
        )
        .unwrap();
        panda(&app, &["verify"], 0);
        assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"9\n");
    }
    panda(&temp.0, &["init", "👩‍💻"], 1);
    assert!(!temp.0.join("👩‍💻").exists());
    panda(&temp.0, &["init", "ℹ️"], 1);
    assert!(!temp.0.join("ℹ️").exists());
    panda(&temp.0, &["init", "\u{3164}"], 1);
    assert!(!temp.0.join("\u{3164}").exists());
}

#[test]
fn libraries_use_only_package_identity_and_acronyms_stay_together() {
    let temp = Temp::new();
    panda(&temp.0, &["init", "HTTPClient", "--lib"], 0);
    let lib = temp.0.join("HTTPClient");
    let project = Project::open(&lib, Lock::Locked).unwrap();
    assert_eq!(project.name(), "http_client");
    assert_eq!(project.app_name(), "http_client");
    assert!(
        !fs::read_to_string(lib.join("Panda.toml"))
            .unwrap()
            .contains("[app]")
    );
    let app = temp.package("DemoApp", false);
    panda(
        &app,
        &["pkg", "add", "http_client", "--path", "../HTTPClient"],
        0,
    );
    fs::write(app.join("src/main.panda"), MAIN_FROM_LIB).unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"144\n");
    panda(&app, &["verify"], 0);
    assert_eq!(
        Project::open(&app, Lock::Locked).unwrap().app_name(),
        "DemoApp"
    );
    const MAIN_FROM_LIB: &str = "use http_client.math.square\n\nfn main()\n  uses Console\n\n  match square(12)\n    Ok(value) -> do print(value)\n    Err(_) -> do print(-1)\n";
}

#[path = "projects/names.rs"]
mod names;
#[path = "projects/paths.rs"]
mod paths;
#[path = "projects/publication.rs"]
mod publication;

#[path = "projects/archives.rs"]
mod archives;

#[path = "projects/ffi.rs"]
mod ffi;

#[path = "projects/generation.rs"]
mod generation;

#[path = "projects/editor.rs"]
mod editor;

#[path = "projects/git.rs"]
mod git;

#[path = "projects/sdk.rs"]
mod sdk;

#[path = "projects/fuzz.rs"]
mod fuzz;

#[path = "projects/gui.rs"]
mod gui;
