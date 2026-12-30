//! Test-only handoffs. The competing operation finishes before the caller
//! resumes. Each hook belongs only to the test thread that requested it.
use super::*;
use crate::project::{EditMode, Lock, Project, create, edit};
use std::cell::Cell;

thread_local! {
    static AFTER_HASH: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

pub(super) fn after_hash() {
    if let Some(other) = AFTER_HASH.take() {
        other();
    }
}

fn during_hash(other: impl FnOnce() + Send + 'static, publish: impl FnOnce() -> Result<()>) {
    AFTER_HASH.set(Some(Box::new(move || {
        std::thread::spawn(other).join().unwrap()
    })));
    let result = publish();
    assert!(
        AFTER_HASH.take().is_none(),
        "did not reach validation: {result:?}"
    );
    assert!(result.is_err(), "published a stale plan");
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
        fs::write(first.join("code.pnd"), original).unwrap();
        fs::write(first.join("report"), "old").unwrap();
        for name in ["code.pnd", "report"] {
            fs::write(second.join(name), "preserve").unwrap();
        }
        let path = via.join("report");
        let source = via.join("code.pnd");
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
            fs::read_to_string(first.join("code.pnd")).unwrap(),
            original
        );
        assert_eq!(fs::read(first.join("report")).unwrap(), b"old");
        for name in ["code.pnd", "report"] {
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
