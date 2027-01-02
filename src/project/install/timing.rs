//! Test-only handoffs. The competing operation finishes before the caller
//! resumes. Each hook belongs only to the test thread that requested it.
use super::*;
use crate::project::{EditMode, Lock, Project, create, edit};
use std::cell::Cell;

type Hook = Cell<Option<Box<dyn FnOnce()>>>;
thread_local! {
    static AFTER_HASH: Hook = const { Cell::new(None) };
    static BEFORE_GUARDS: Hook = const { Cell::new(None) };
}

pub(super) fn after_hash() {
    if let Some(other) = AFTER_HASH.take() {
        other();
    }
}

pub(super) fn before_guards() {
    if let Some(other) = BEFORE_GUARDS.take() {
        other();
    }
}

fn interleave(
    hook: &'static std::thread::LocalKey<Hook>,
    other: impl FnOnce() + Send + 'static,
    publish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    hook.set(Some(Box::new(move || {
        std::thread::spawn(other).join().unwrap()
    })));
    let result = publish();
    assert!(
        hook.take().is_none(),
        "did not reach validation: {result:?}"
    );
    result
}

fn during_hash(other: impl FnOnce() + Send + 'static, publish: impl FnOnce() -> Result<()>) {
    assert!(
        interleave(&AFTER_HASH, other, publish).is_err(),
        "published a stale plan"
    );
}

fn link(dir: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, dir).unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(dir)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success()
    );
}

fn retarget(dir: &Path, other: &Path) {
    #[cfg(unix)]
    fs::remove_file(dir).unwrap();
    #[cfg(windows)]
    fs::remove_dir(dir).unwrap();
    link(dir, other);
}

#[test]
fn a_parent_switch_during_validation_cancels_artifacts_edits_and_removals() {
    for operation in ["report", "fmt", "fix", "rollback"] {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("a");
        let second = tmp.path().join("b");
        let via = tmp.path().join("via");
        create(&first, false).unwrap();
        fs::create_dir(&second).unwrap();
        link(&via, &first);
        let original = "fn main()\n  uses Console\n\n  do   print(1)";
        fs::write(first.join("code.panda"), original).unwrap();
        fs::write(first.join("report"), "old").unwrap();
        for name in ["code.panda", "report"] {
            fs::write(second.join(name), "preserve").unwrap();
        }
        let path = via.join("report");
        let source = via.join("code.panda");
        let alternate = second.clone();
        during_hash(
            move || retarget(&via, &alternate),
            || match operation {
                "report" => Project::open(&first, Lock::Read)?
                    .output(&path)?
                    .write(b"new"),
                "fmt" => edit(&source, EditMode::Format, false).map(drop),
                "fix" => edit(&source, EditMode::Safe, false).map(drop),
                _ => {
                    let initial = Snapshot::read(&path)?;
                    let stage = Staging::new(&first)?;
                    let guards = Guards::acquire([stage.parent()], None)?;
                    stage.guard(&guards)?.remove_created(&path, &initial)
                }
            },
        );
        assert_eq!(
            fs::read_to_string(first.join("code.panda")).unwrap(),
            original
        );
        assert_eq!(fs::read(first.join("report")).unwrap(), b"old");
        for name in ["code.panda", "report"] {
            assert_eq!(fs::read(second.join(name)).unwrap(), b"preserve");
        }
    }
}

#[test]
fn the_last_operation_only_uses_the_bound_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("original");
    let b = tmp.path().join("other");
    let link_path = tmp.path().join("link");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    link(&link_path, &a);
    let parent = identity(&a).unwrap();
    let source = a.join("staged");
    let output = link_path.join("report");
    let from = Entry::new(&parent, &source).unwrap();
    let dest = Entry::new(&parent, &output).unwrap();
    fs::write(b.join("report"), "preserve").unwrap();
    std::thread::spawn(move || retarget(&link_path, &b))
        .join()
        .unwrap();

    fs::write(&source, "first").unwrap();
    dest.move_new(&from).unwrap_or_else(|e| {
        assert!(matches!(
            e.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
        ));
        copy_new(&mut from.open().unwrap(), &dest, io::copy).unwrap();
    });
    assert_eq!(fs::read(a.join("report")).unwrap(), b"first");
    fs::write(&source, "second").unwrap();
    dest.replace(&from).unwrap();
    assert_eq!(fs::read(a.join("report")).unwrap(), b"second");
    dest.remove_file().unwrap();
    assert!(!a.join("report").exists());
    fs::write(&source, "copy").unwrap();
    copy_new(&mut from.open().unwrap(), &dest, io::copy).unwrap();
    assert_eq!(fs::read(a.join("report")).unwrap(), b"copy");
    assert_eq!(fs::read(output).unwrap(), b"preserve");
}

#[test]
fn a_replacement_after_the_read_is_not_mistaken_for_the_open_file() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    create(&app, false).unwrap();
    let dest = app.join("report");
    fs::write(&dest, "old").unwrap();
    let plan = Project::open(&app, Lock::Read)
        .unwrap()
        .output(&dest)
        .unwrap();
    let other = dest.clone();
    during_hash(
        move || {
            fs::remove_file(&other).unwrap();
            fs::write(other, "someone else").unwrap();
        },
        || plan.write(b"new"),
    );
    assert_eq!(fs::read(&dest).unwrap(), b"someone else");
}

#[test]
fn sdk_add_rejects_unexpected_sources_during_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    create(&app, false).unwrap();
    let manifest = Snapshot::read(&app.join("Panda.toml")).unwrap();
    let lock = Snapshot::read(&app.join("Panda.lock")).unwrap();
    let src = app.join("vendor/hex/src");
    let other = src.join("custom.panda");
    let result = interleave(
        &BEFORE_GUARDS,
        move || fs::write(other, "pub fn custom() -> Int => 1\n").unwrap(),
        || crate::project::add_sdk(&app, "hex", "*"),
    );
    assert!(result.unwrap_err().rendered.contains("bundled SDK package"));
    manifest.verify(&app.join("Panda.toml")).unwrap();
    lock.verify(&app.join("Panda.lock")).unwrap();
    assert_eq!(
        fs::read(src.join("custom.panda")).unwrap(),
        b"pub fn custom() -> Int => 1\n"
    );
    assert!(!src.join("hex.panda").exists());
}

#[test]
fn sdk_add_rolls_back_its_own_files_when_the_project_lock_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    create(&app, false).unwrap();
    let store = app.join("vendor");
    fs::create_dir(&store).unwrap();
    fs::write(store.join("keep"), "local").unwrap();
    // FAT volumes on macOS can already contain AppleDouble metadata for
    // keep. Require the exact original directory, including that metadata.
    let contents = || {
        fs::read_dir(&store)
            .unwrap()
            .map(|item| {
                let file = item.unwrap();
                (file.file_name(), fs::read(file.path()).unwrap())
            })
            .collect::<BTreeMap<_, _>>()
    };
    let before = contents();
    let original = fs::read(app.join("Panda.toml")).unwrap();
    let lock = app.join("Panda.lock");
    during_hash(
        move || fs::write(lock, "intervening edit").unwrap(),
        || crate::project::add_sdk(&app, "hex", "*"),
    );
    assert_eq!(fs::read(app.join("Panda.toml")).unwrap(), original);
    assert_eq!(
        fs::read(app.join("Panda.lock")).unwrap(),
        b"intervening edit"
    );
    assert_eq!(fs::read(store.join("keep")).unwrap(), b"local");
    assert_eq!(contents(), before);
}

#[test]
fn dependency_edits_do_not_skip_an_initially_matching_lock() {
    use crate::project::edit_dependency;

    for adding in [true, false] {
        for before_lock in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let app = tmp.path().join("demo");
            create(&app, false).unwrap();
            create(&tmp.path().join("sensor"), true).unwrap();
            let edit =
                |add: bool| edit_dependency(&app, "sensor", add.then_some(("../sensor", "*")));
            if !adding {
                edit(true).unwrap();
            }
            let manifest = app.join("Panda.toml");
            let lock = app.join("Panda.lock");
            let original = fs::read(&manifest).unwrap();
            let valid = fs::read(&lock).unwrap();
            edit(adding).unwrap();
            assert_ne!(fs::read(&lock).unwrap(), valid);
            // The proposed manifest already has its desired lock. A competing
            // writer then restores the valid old pair before installation.
            fs::write(&manifest, &original).unwrap();
            let prior = Snapshot::read(&manifest).unwrap();
            let previous = valid.clone();
            let destination = lock.clone();
            let when = if before_lock {
                &BEFORE_GUARDS
            } else {
                &AFTER_HASH
            };
            let result = interleave(
                when,
                move || fs::write(destination, previous).unwrap(),
                || edit(adding),
            );
            assert!(result.is_err());
            if before_lock {
                prior.verify(&manifest).unwrap();
            }
            assert_eq!(fs::read(&manifest).unwrap(), original);
            assert_eq!(fs::read(&lock).unwrap(), valid);
            Project::open(&app, Lock::Locked).unwrap();
        }
    }
}

#[test]
fn graph_inputs_stay_guarded_through_the_last_write() {
    use crate::project::{Artifact, Output, edit_dependency};
    use guard::{
        Access::{Read, Write},
        try_acquire,
    };

    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    let dep = tmp.path().join("sensor");
    create(&app, false).unwrap();
    create(&dep, true).unwrap();
    let Some(probe) = guard::acquire(&app, Write).unwrap() else {
        return;
    };
    drop(probe);
    edit_dependency(&app, "sensor", Some(("../sensor", "*"))).unwrap();
    let dest = tmp.path().join("output");
    fs::write(&dest, "old").unwrap();
    let source = app.join("src/main.panda");
    let text = "fn main()\n  uses Console\n\n  do   print(42)";
    for mode in ["build", "doc", "standalone", "fmt", "fix"] {
        fs::write(&source, text).unwrap();
        let mut reads = vec![app.join("src")];
        if mode != "standalone" {
            reads.extend([
                app.clone(),
                app.join("src/math"),
                dep.clone(),
                dep.join("src"),
                dep.join("src/math"),
            ]);
        }
        let writing = if matches!(mode, "fmt" | "fix") {
            app.join("src")
        } else {
            tmp.path().to_owned()
        };
        let dirs = reads.clone();
        let output = writing.clone();
        interleave(
            &AFTER_HASH,
            move || {
                for dir in dirs {
                    assert_eq!(
                        try_acquire(&dir, Write).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock,
                        "{mode}: {}",
                        dir.display()
                    );
                    if dir != output {
                        try_acquire(&dir, Read).unwrap();
                    }
                }
                assert_eq!(
                    try_acquire(&output, Read).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
            },
            || match mode {
                "standalone" => Output::standalone(&source, &dest)?.write(b"standalone"),
                "fmt" => edit(&app, EditMode::Format, false).map(drop),
                "fix" => edit(&app, EditMode::Safe, false).map(drop),
                _ => {
                    let project = Project::open(&app, Lock::Read)?;
                    let policy = if mode == "doc" {
                        Lock::Read
                    } else {
                        Lock::Locked
                    };
                    Artifact::Package(&project)
                        .plan(Some(dest.clone()), false, policy)?
                        .write(mode.as_bytes())
                }
            },
        )
        .unwrap();
        for dir in reads.iter().chain([&writing]) {
            try_acquire(dir, Write).unwrap();
        }
    }
}

#[test]
fn a_failed_refresh_is_not_retried_as_a_matching_peer_refresh() {
    use crate::project::Artifact;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    let dest = tmp.path().join("artifact");
    create(&app, false).unwrap();
    let lock = app.join("Panda.lock");
    let expected = fs::read(&lock).unwrap();
    fs::write(&lock, "stale").unwrap();
    let project = Project::open(&app, Lock::Read).unwrap();
    let plan = Artifact::Package(&project)
        .plan(Some(dest.clone()), false, Lock::Update)
        .unwrap();
    during_hash(
        move || fs::write(lock, expected).unwrap(),
        || plan.write(b"new"),
    );
    assert!(!dest.exists());
    Project::open(&app, Lock::Locked).unwrap();
}

#[test]
fn directory_cleanup_stays_with_the_created_directory_after_retargeting() {
    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("first");
    let second = tmp.path().join("second");
    let via = tmp.path().join("via");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    link(&via, &first);
    let mut dirs = CreatedDirectories::default();
    for name in ["empty", "swapped", "populated"] {
        dirs.create(&via.join(name)).unwrap();
        fs::create_dir(second.join(name)).unwrap();
    }
    fs::rename(first.join("swapped"), first.join("moved")).unwrap();
    fs::create_dir(first.join("swapped")).unwrap();
    fs::write(first.join("populated/other"), "keep").unwrap();
    retarget(&via, &second);
    drop(dirs);
    assert!(!first.join("empty").exists());
    assert!(first.join("swapped").is_dir());
    assert!(first.join("moved").is_dir());
    assert_eq!(fs::read(first.join("populated/other")).unwrap(), b"keep");
    for name in ["empty", "swapped", "populated"] {
        assert!(second.join(name).is_dir());
    }
}

#[cfg(windows)]
#[test]
fn a_bound_windows_entry_pins_the_physical_ancestor_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("outer");
    let parent = outer.join("inner");
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join("leaf");
    let moved = tmp.path().join("moved");
    let dir = identity(&parent).unwrap();
    let bound = Entry::new(&dir, &path).unwrap();
    assert!(fs::rename(&parent, &moved).is_err());
    assert!(fs::rename(&outer, &moved).is_err());
    bound.create_new().unwrap();
    drop(bound);
    drop(dir);
    fs::rename(&outer, &moved).unwrap();
    assert!(moved.join("inner/leaf").exists());
}

#[test]
fn moving_a_dependency_while_waiting_cannot_leave_its_inputs_unguarded() {
    use crate::project::edit_dependency;
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("demo");
    let dep = tmp.path().join("sensor");
    let alias = tmp.path().join("via");
    let moved = tmp.path().join("moved");
    create(&app, false).unwrap();
    create(&dep, true).unwrap();
    link(&alias, &dep);
    edit_dependency(&app, "sensor", Some(("../via", "*"))).unwrap();
    let dest = tmp.path().join("out");
    let plan = Project::open(&app, Lock::Read)
        .unwrap()
        .output(&dest)
        .unwrap();
    let result = interleave(
        &BEFORE_GUARDS,
        move || {
            // The logical paths and every file revision survive. The old
            // physical paths now lead to an unrelated set of directories.
            fs::rename(&dep, &moved).unwrap();
            fs::create_dir_all(dep.join("src/math")).unwrap();
            retarget(&alias, &moved);
        },
        || plan.write(b"result"),
    );
    assert!(result.is_err(), "published under the old directory guards");
    assert!(!dest.exists());
    Project::open(&app, Lock::Locked).unwrap();
}

#[test]
fn a_shared_guard_request_keeps_every_alias_and_the_strongest_access() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("dir");
    let alias = tmp.path().join("via");
    let other = tmp.path().join("other");
    for path in [&dir, &other] {
        fs::create_dir(path).unwrap();
    }
    link(&alias, &dir);
    let moving_alias = alias.clone();
    let acquire = || Guards::acquire([dir.as_path()], [alias.as_path(), dir.as_path()]);
    let held = acquire().unwrap();
    assert_eq!(held.0.len(), 1);
    Staging::new(&dir).unwrap().guard(&held).unwrap();
    drop(held);
    let result = interleave(
        &BEFORE_GUARDS,
        move || retarget(&moving_alias, &other),
        || acquire().map(drop),
    );
    assert!(result.unwrap_err().rendered.contains("directory changed"));
    assert_eq!(acquire().unwrap().0.len(), 2);
}
