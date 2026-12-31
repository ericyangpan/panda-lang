//! Real repositories, with no published remotes or ambient Git identity.
use super::*;

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Panda",
            "-c",
            "user.email=panda@example.invalid",
            "-c",
            "core.autocrlf=false",
            "-c",
            "commit.gpgsign=false",
        ])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("no-config"))
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

pub(super) fn commit(root: &Path) -> String {
    if !root.join(".git").exists() {
        git(root, &["init", "--template=", "--quiet"]);
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "test: publish library fixture"]);
    git(root, &["rev-parse", "HEAD"])
}

fn snapshot(root: &Path) -> [Vec<u8>; 2] {
    ["Panda.toml", "Panda.lock"].map(|file| fs::read(root.join(file)).unwrap())
}

fn cache(root: &Path) -> PathBuf {
    let mut entries = fs::read_dir(root.join("vendor")).unwrap();
    let result = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none());
    result
}

const MAIN: &str =
    "use values.id\nuse values.value\n\nfn main()\n  uses Console\n\n  do print(id(value()))\n";

fn source(number: i32) -> String {
    format!("pub fn id[T](_ x: T) -> T => x\n\npub fn value() -> Int => {number}\n")
}

#[test]
fn git_pins_are_explicit_offline_and_reproducible_after_relocation() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    let file = lib.join("src/value.panda");
    fs::write(&file, source(11)).unwrap();
    fs::write(lib.join("private.txt"), "local only").unwrap();
    let first = commit(&lib);
    fs::write(&file, source(17)).unwrap();
    let second = commit(&lib);
    fs::write(&file, source(99)).unwrap();
    fs::write(app.join("src/main.panda"), MAIN).unwrap();
    panda(
        &app,
        &[
            "pkg",
            "add",
            "values",
            "--git",
            "../values",
            "--rev",
            &first,
            "--version",
            "^0.1",
        ],
        0,
    );
    let old = snapshot(&app);
    for file in &old {
        let text = String::from_utf8_lossy(file);
        assert!(text.contains(&first) && text.contains("../values"));
        assert!(!text.contains(app.to_str().unwrap()));
    }
    let stored = cache(&app);
    assert!(!stored.join("private.txt").exists() && !stored.join(".git").exists());
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"11\n");
    fs::remove_dir_all(stored).unwrap();
    for command in ["build", "check", "verify", "run"] {
        let error = panda(&app, &[command], 1);
        assert!(
            String::from_utf8_lossy(&error.stderr).contains("pkg fetch"),
            "{error:?}"
        );
    }
    assert_eq!(snapshot(&app), old);
    panda(&temp.0, &["pkg", "fetch", "demo", "--locked"], 0);
    assert_eq!(snapshot(&app), old);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"11\n");
    panda(&app, &["pkg", "update", "values", "--rev", &second], 0);
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"17\n");
    let current = snapshot(&app);
    assert!(String::from_utf8_lossy(&current[0]).contains("^0.1"));
    assert_ne!(current[1], old[1]);
    fs::remove_dir_all(lib).unwrap();
    panda(&app, &["pkg", "fetch", "--locked"], 0);
    panda(&app, &["build", "--locked", "-o", "a.wasm"], 0);
    panda(&app, &["pkg", "pack", "--source", "-o", "../export"], 0);
    let export = temp.0.join("export");
    for file in snapshot(&export) {
        assert!(!String::from_utf8_lossy(&file).contains("../values"));
        assert!(!String::from_utf8_lossy(&file).contains(&second));
    }
    let expected = fs::read(app.join("a.wasm")).unwrap();
    panda(&app, &["pkg", "remove", "values"], 0);
    fs::remove_dir_all(app).unwrap();
    panda(&export, &["verify"], 0);
    panda(&export, &["build", "--locked", "-o", "b.wasm"], 0);
    assert_eq!(fs::read(export.join("b.wasm")).unwrap(), expected);
}

#[test]
fn git_packages_reject_corrupt_caches_and_mismatched_locks_without_overwriting_them() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    let first = commit(&lib);
    panda(
        &app,
        &[
            "pkg",
            "add",
            "values",
            "--git",
            "../values",
            "--rev",
            &first,
        ],
        0,
    );
    let original = snapshot(&app);
    let cache = cache(&app);
    let source = cache.join("src/math/square.panda");
    fs::write(&source, "pub fn square(_ n: Int) -> Int => 0").unwrap();
    for args in [
        &["pkg", "fetch"][..],
        &["pkg", "lock"],
        &["build"],
        &["check", "--locked"],
    ] {
        let output = panda(&app, args, 1);
        assert!(String::from_utf8_lossy(&output.stderr).contains("pinned Git package changed"));
    }
    assert!(fs::read_to_string(&source).unwrap().ends_with("=> 0"));
    assert_eq!(original, snapshot(&app));
    fs::remove_dir_all(&cache).unwrap();
    let lockfile = app.join("Panda.lock");
    let correct = String::from_utf8_lossy(&original[1]);
    for stale in [
        correct.replace(&first, &"a".repeat(40)),
        correct.replace("tree_sha256 = \"", "tree_sha256 = \"x"),
    ] {
        fs::write(&lockfile, &stale).unwrap();
        panda(&app, &["pkg", "fetch", "--locked"], 1);
        assert!(!cache.exists());
        assert_eq!(fs::read_to_string(&lockfile).unwrap(), stale);
    }
    fs::write(&lockfile, correct.as_bytes()).unwrap();
    panda(&app, &["pkg", "fetch"], 0);
    assert_eq!(snapshot(&app), original);
    fs::write(
        cache.join("Panda.toml"),
        "[package]\nname='values'\nversion='0.1.0'\n",
    )
    .unwrap();
    panda(&app, &["check"], 1);
}

#[test]
fn git_rejects_ambiguous_sources_mutable_revisions_and_unconfined_paths() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    let first = commit(&lib);
    let original = snapshot(&app);
    let add = |url: &str, rev: &str| {
        panda(
            &app,
            &["pkg", "add", "values", "--git", url, "--rev", rev],
            1,
        );
        assert_eq!(snapshot(&app), original);
    };
    for bad in [
        "HEAD",
        "main",
        &first[..8],
        &"G".repeat(40),
        &"0".repeat(40),
    ] {
        add("../values", bad);
    }
    for url in [
        "http://example.invalid/x",
        "https://u:p@example.invalid/x",
        "https://example.invalid/x?token=bad",
        "file:///tmp",
        "git@example.invalid:org/repo",
        "/values",
    ] {
        add(url, &first);
    }
    for args in [
        &["--git", "../values"][..],
        &["--rev", &first],
        &["--path", "../values", "--git", "../values", "--rev", &first],
    ] {
        let mut request = vec!["pkg", "add", "values"];
        request.extend(args);
        panda(&app, &request, 2);
    }
    panda(
        &app,
        &["pkg", "add", "fake", "--git", "../values", "--rev", &first],
        1,
    );
    panda(
        &app,
        &[
            "pkg",
            "add",
            "values",
            "--git",
            "../values",
            "--rev",
            &first,
            "--version",
            "^9",
        ],
        1,
    );
    panda(&app, &["pkg", "update", "values", "--rev", &first], 1);
    assert_eq!(snapshot(&app), original);
    for dep in [
        "path = '../outside'",
        "path = 'a/../../outside'",
        &format!("git = '../demo', rev = '{first}'"),
    ] {
        fs::write(lib.join("Panda.toml"), format!("[package]\nname='values'\nversion='0.1.0'\n[dependencies]\nother = {{ {dep}, version='*' }}\n")).unwrap();
        add("../values", &commit(&lib));
    }
    assert!(!app.join("vendor").exists());
}

#[test]
fn exported_sources_are_self_contained_git_inputs_including_transitive_packages() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    let middle = temp.package("middle", true);
    let lower = temp.package("lower", true);
    edit_dependency(&middle, "lower", Some(("../lower", "*"))).unwrap();
    edit_dependency(&lib, "middle", Some(("../middle", "*"))).unwrap();
    panda(&lib, &["pkg", "pack", "--source", "-o", "../all"], 0);
    let repo = temp.0.join("all");
    let rev = commit(&repo);
    for dir in [lower, middle, lib] {
        fs::remove_dir_all(dir).unwrap();
    }
    panda(
        &app,
        &["pkg", "add", "values", "--git", "../all", "--rev", &rev],
        0,
    );
    fs::remove_dir_all(repo).unwrap();
    panda(&app, &["verify"], 0);
    let lock = fs::read_to_string(app.join("Panda.lock")).unwrap();
    assert!(lock.contains("lower") && lock.contains("middle"));
}

#[cfg(unix)]
#[test]
fn git_refuses_source_links_and_cache_redirects() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    let rev = commit(&lib);
    std::os::unix::fs::symlink("math/square.panda", lib.join("src/alias.panda")).unwrap();
    let linked = commit(&lib);
    panda(
        &app,
        &[
            "pkg",
            "add",
            "values",
            "--git",
            "../values",
            "--rev",
            &linked,
        ],
        1,
    );
    panda(
        &app,
        &["pkg", "add", "values", "--git", "../values", "--rev", &rev],
        0,
    );
    let cache = cache(&app);
    let other = temp.0.join("copy");
    fs::rename(&cache, &other).unwrap();
    std::os::unix::fs::symlink(other, cache).unwrap();
    panda(&app, &["check"], 1);
}

#[test]
fn git_accepts_sha256_and_keeps_the_original_pin_on_a_failed_update() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("values", true);
    git(
        &lib,
        &["init", "--quiet", "--template=", "--object-format=sha256"],
    );
    let rev = commit(&lib);
    assert_eq!(rev.len(), 64);
    panda(
        &app,
        &[
            "pkg",
            "add",
            "values",
            "--git",
            "../values",
            "--rev",
            &rev,
            "--version",
            "^0.1",
        ],
        0,
    );
    let before = snapshot(&app);
    fs::write(
        lib.join("Panda.toml"),
        "[package]\nname='values'\nversion='0.2.0'\n",
    )
    .unwrap();
    let next = commit(&lib);
    panda(&app, &["pkg", "update", "values", "--rev", &next], 1);
    assert_eq!(before, snapshot(&app));
    assert!(cache(&app).is_dir());
    panda(&app, &["verify"], 0);
}
