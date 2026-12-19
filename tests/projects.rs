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
        assert_eq!(project.files().count(), 3);
        let lock = app.join("Panda.lock");
        let first = fs::read_to_string(&lock).unwrap();
        assert!(first.contains("sha256"));
        assert!(!first.contains(".."));
        fs::write(app.join("src/main.panda"), "do print(7)\n").unwrap();
        Project::open(&app, Lock::Locked).unwrap();
        fs::write(lib.join("src/math.panda"), "pub fn seven() -> Int\n  7").unwrap();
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
    assert_eq!(p.files().count(), 5);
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
fn rejects_unknown_manifest_fields_and_overwriting_sources() {
    let temp = Temp::new();
    let app = temp.package("app", false);
    let p = Project::open(&app, Lock::Read).unwrap();
    for path in [
        "src/main.panda",
        "src/../src/new.panda",
        "Panda.lock",
        "Panda.toml",
    ] {
        assert!(p.validate_output(&app.join(path)).is_err());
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
    symlink(other.join("src/math.panda"), &link).unwrap();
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
