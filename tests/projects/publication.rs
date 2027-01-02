//! Run these failure paths on every host and each mounted test volume.
use super::{
    paths::{output_project, snapshot},
    *,
};
use panda_lang::project::Artifact;

#[test]
fn planning_and_producer_failures_leave_no_build_files_or_lock_changes() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    let source = app.join("standalone.panda");
    let lock = app.join("Panda.lock");
    fs::write(&lock, "old lock").unwrap();
    let project = Project::open(&app, Lock::Read).unwrap();
    for prefix in [
        "",
        "target",
        "target/standalone",
        "target/standalone/native",
    ] {
        fs::create_dir_all(app.join(prefix)).unwrap();
        for artifact in [Artifact::Package(&project), Artifact::Standalone(&source)] {
            for native in [false, true] {
                let before = snapshot(&app);
                let output = artifact.plan(None, native, Lock::Update).unwrap();
                assert_eq!(snapshot(&app), before);
                let result = output.write_with(|stage| {
                    fs::write(stage, "incomplete")?;
                    Err(std::io::Error::other("producer failed"))
                });
                assert!(result.unwrap_err().rendered.contains("producer failed"));
                assert_eq!(snapshot(&app), before);
            }
        }
    }
}

#[test]
fn native_and_wasm_omit_build_paths_but_keep_program_literals() {
    let temp = Temp::new();
    let mut modules = Vec::new();
    for marker in ["panda-build-private-aa", "panda-build-private-bb"] {
        let root = temp.0.join(format!("{marker} 项目"));
        fs::create_dir(&root).unwrap();
        let literal = "/home/panda-example/data";
        let body = format!("fn main()\n  uses Console\n\n  do print(\"{literal}\")\n");
        fs::write(root.join("hello.panda"), body).unwrap();
        for target in ["wasm", "native"] {
            let output = if target == "wasm" {
                "hello.wasm"
            } else {
                "hello.exe"
            };
            panda(
                &root,
                &["build", "hello.panda", "--target", target, "-o", output],
                0,
            );
            let path = root.join(output);
            let bytes = fs::read(&path).unwrap();
            for key in [
                marker.as_bytes().to_vec(),
                marker.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            ] {
                assert!(
                    !bytes.windows(key.len()).any(|window| window == key),
                    "{target}"
                );
            }
            if target == "wasm" {
                modules.push(bytes);
            } else {
                let result = Command::new(path).output().unwrap();
                assert!(result.status.success());
                assert_eq!(result.stdout, format!("{literal}\n").as_bytes());
            }
        }
    }
    assert_eq!(modules[0], modules[1]);
}

#[test]
fn missing_native_scratch_space_preserves_stale_and_missing_locks() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lock = app.join("Panda.lock");
    for present in [true, false] {
        if present {
            fs::write(&lock, "stale").unwrap();
        } else {
            fs::remove_file(&lock).unwrap();
        }
        let before = snapshot(&app);
        let out = Command::new(env!("CARGO_BIN_EXE_panda"))
            .current_dir(&app)
            // Windows needs the temporary directory for its directory lease.
            // Other hosts reach SDK staging. Neither failure may publish a lock.
            .env("TMPDIR", app.join("Panda.toml"))
            .env("TMP", app.join("Panda.toml"))
            .env("TEMP", app.join("Panda.toml"))
            .args(["build", "--target", "native"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let error = String::from_utf8_lossy(&out.stderr);
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::ERROR_PATH_NOT_FOUND;
            let cause = std::io::Error::from_raw_os_error(ERROR_PATH_NOT_FOUND as i32);
            let directory = app.canonicalize().unwrap();
            assert_eq!(
                error.trim_end(),
                format!("{}: {cause}", directory.display())
            );
        }
        #[cfg(not(windows))]
        assert!(
            error.contains("native build needs temporary storage"),
            "{out:?}"
        );
        assert_eq!(snapshot(&app), before);
    }
}

#[test]
fn build_never_replaces_an_output_that_appeared_after_planning() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lock = app.join("Panda.lock");
    fs::write(&lock, "stale").unwrap();
    let project = Project::open(&app, Lock::Read).unwrap();
    let path = app.join("target/wasm/demo.wasm");
    let output = Artifact::Package(&project)
        .plan(None, false, Lock::Update)
        .unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "other build").unwrap();
    let before = snapshot(&app);
    output.write(b"new").unwrap_err();
    assert_eq!(snapshot(&app), before);
    let output = Artifact::Package(&project)
        .plan(None, false, Lock::Update)
        .unwrap();
    let original_lock = same_file::Handle::from_path(&lock).unwrap();
    output
        .write_with(|stage| {
            fs::write(stage, "new")?;
            fs::write(&path, "concurrent")
        })
        .unwrap_err();
    assert_eq!(fs::read(&path).unwrap(), b"concurrent");
    assert_eq!(same_file::Handle::from_path(&lock).unwrap(), original_lock);
    assert_eq!(fs::read(&lock).unwrap(), b"stale");
}

#[test]
fn lock_changes_abort_publication_even_when_the_replacement_has_identical_bytes() {
    for (policy, stale) in [
        (Lock::Locked, false),
        (Lock::Update, false),
        (Lock::Update, true),
    ] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let project = Project::open(&app, Lock::Read).unwrap();
        let lock = app.join("Panda.lock");
        if stale {
            fs::write(&lock, "stale").unwrap();
        }
        let before = snapshot(&app);
        let output = Artifact::Package(&project)
            .plan(None, false, policy)
            .unwrap();
        output
            .write_with(|stage| {
                fs::write(stage, "complete")?;
                let other = app.join("other");
                fs::copy(&lock, &other)?;
                fs::rename(other, &lock)
            })
            .unwrap_err();
        assert_eq!(snapshot(&app), before);
    }
}

#[test]
fn failed_publication_rolls_back_a_new_or_refreshed_lock() {
    for existing in [false, true] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let project = Project::open(&app, Lock::Read).unwrap();
        let lock = app.join("Panda.lock");
        if existing {
            fs::write(&lock, "stale").unwrap();
        } else {
            fs::remove_file(&lock).unwrap();
        }
        let before = snapshot(&app);
        let output = Artifact::Package(&project)
            .plan(None, false, Lock::Update)
            .unwrap();
        // A producer can return success without leaving a publishable file.
        output.write_with(|_| Ok(())).unwrap_err();
        assert_eq!(snapshot(&app), before);
        Artifact::Package(&project)
            .plan(None, false, Lock::Update)
            .unwrap()
            .write(b"generated")
            .unwrap();
        Project::open(&app, Lock::Locked).unwrap();
    }
}

#[test]
fn failure_cleanup_leaves_other_writers_directories_and_files_untouched() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let project = Project::open(&app, Lock::Read).unwrap();
    let output = Artifact::Package(&project)
        .plan(None, false, Lock::Update)
        .unwrap();
    let other = app.join("target/wasm/other");
    let mut expected = None;
    output
        .write_with(|_| {
            let dir = other.parent().unwrap();
            let staged = snapshot(dir);
            fs::write(&other, "unrelated")?;
            // Include metadata created for the other writer on FAT volumes.
            let mut tree = snapshot(dir);
            tree.retain(|path, _| !staged.contains_key(path));
            expected = Some(tree);
            Err(std::io::Error::other("failed build"))
        })
        .unwrap_err();
    assert_eq!(fs::read(&other).unwrap(), b"unrelated");
    assert_eq!(snapshot(other.parent().unwrap()), expected.unwrap());
}

#[test]
fn an_explicit_external_output_cannot_refresh_a_replaced_project_directory() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_file(app.join("Panda.lock")).unwrap();
    let project = Project::open(&app, Lock::Read).unwrap();
    let target = temp.0.join("artifact");
    let output = Artifact::Package(&project)
        .plan(Some(target.clone()), false, Lock::Update)
        .unwrap();
    fs::rename(&app, temp.0.join("previous")).unwrap();
    fs::create_dir(&app).unwrap();
    output.write(b"generated").unwrap_err();
    assert!(!target.exists());
    assert_eq!(fs::read_dir(&app).unwrap().count(), 0);
}

#[test]
fn parallel_targets_reuse_only_the_requested_lock_refresh() {
    for stale in [false, true] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let lock = app.join("Panda.lock");
        let project = Project::open(&app, Lock::Read).unwrap();
        if stale {
            fs::write(&lock, "stale").unwrap();
        } else {
            fs::remove_file(&lock).unwrap();
        }
        // Give every plan the same initial state without depending on timing.
        let plan = |native| {
            Artifact::Package(&project)
                .plan(None, native, Lock::Update)
                .unwrap()
        };
        let wasm = plan(false);
        let native = plan(true);
        let failed = Artifact::Package(&project)
            .plan(Some(app.join("other")), false, Lock::Update)
            .unwrap();

        wasm.write(b"wasm").unwrap();
        let refreshed = same_file::Handle::from_path(&lock).unwrap();
        native.write(b"native").unwrap();
        failed.write_with(|_| Ok(())).unwrap_err();
        assert_eq!(same_file::Handle::from_path(&lock).unwrap(), refreshed);
        Project::open(&app, Lock::Locked).unwrap();
        assert_eq!(
            fs::read(app.join("target/wasm/demo.wasm")).unwrap(),
            b"wasm"
        );
        let exe = format!("target/native/demo{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(fs::read(app.join(exe)).unwrap(), b"native");
        assert!(!app.join("other").exists());
    }
}

#[test]
fn a_different_resolution_or_spelling_never_satisfies_a_pending_refresh() {
    for stale in [false, true] {
        for alias in [false, true] {
            let temp = Temp::new();
            let app = temp.package("demo", false);
            let lock = app.join("Panda.lock");
            let expected = fs::read(&lock).unwrap();
            let project = Project::open(&app, Lock::Read).unwrap();
            if stale {
                fs::write(&lock, "stale").unwrap();
            } else {
                fs::remove_file(&lock).unwrap();
            }
            let output = Artifact::Package(&project)
                .plan(None, false, Lock::Update)
                .unwrap();
            if alias {
                if stale {
                    fs::rename(&lock, app.join("previous")).unwrap();
                }
                fs::write(app.join("panda.lock"), expected).unwrap();
            } else {
                fs::write(&lock, [expected.as_slice(), b"\n"].concat()).unwrap();
            }
            let before = snapshot(&app);
            output.write(b"new").unwrap_err();
            assert_eq!(snapshot(&app), before);
        }
    }
}

#[test]
fn a_project_opened_before_a_directory_swap_cannot_write_to_its_replacement() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let project = Project::open(&app, Lock::Read).unwrap();
    fs::rename(&app, temp.0.join("previous")).unwrap();
    temp.package("demo", false);
    fs::write(app.join("Panda.lock"), "unrelated lock").unwrap();
    let before = snapshot(&temp.0);
    project.update_lock().unwrap_err();
    assert!(project.output(&temp.0.join("docs")).is_err());
    assert!(
        Artifact::Package(&project)
            .plan(None, false, Lock::Update)
            .is_err()
    );
    assert_eq!(snapshot(&temp.0), before);
}

#[test]
fn publication_rechecks_manifests_sources_and_module_membership() {
    for change in [
        "manifest",
        "dependency",
        "root source",
        "dependency source",
        "added",
        "removed",
    ] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let dep = temp.package("other", true);
        edit_dependency(&app, "other", Some(("../other", "*"))).unwrap();
        let lock = app.join("Panda.lock");
        fs::write(&lock, "stale").unwrap();
        let project = Project::open(&app, Lock::Read).unwrap();
        let build = Artifact::Package(&project)
            .plan(None, false, Lock::Update)
            .unwrap();
        let report = temp.0.join("report");
        fs::write(&report, "existing").unwrap();
        let docs = project.output(&report).unwrap();

        build
            .write_with(|stage| {
                fs::write(stage, "new")?;
                match change {
                    "manifest" | "dependency" => {
                        let root = if change == "manifest" { &app } else { &dep };
                        let path = root.join("Panda.toml");
                        let other = root.join("replacement");
                        fs::copy(&path, &other)?;
                        fs::rename(other, path)
                    }
                    "root source" => fs::write(
                        app.join("src/main.panda"),
                        "fn main()\n  uses Console\n\n  do print(2)",
                    ),
                    "dependency source" => {
                        fs::write(dep.join("src/math/square.panda"), "# changed")
                    }
                    "added" => fs::write(dep.join("src/extra.panda"), "# added"),
                    "removed" => fs::remove_file(app.join("src/main.panda")),
                    _ => unreachable!(),
                }
            })
            .unwrap_err();
        docs.write(b"new").unwrap_err();
        project.update_lock().unwrap_err();
        assert_eq!(fs::read(&lock).unwrap(), b"stale", "{change}");
        assert_eq!(fs::read(&report).unwrap(), b"existing", "{change}");
        assert!(!app.join("target").exists(), "{change}");
    }
}

#[test]
fn a_locked_project_pins_the_lock_for_every_output_including_documentation() {
    for action in ["remove", "replace", "edit"] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let lock = app.join("Panda.lock");
        let locked = Project::open(&app, Lock::Locked).unwrap();
        let dest = temp.0.join("report");
        fs::write(&dest, "previous").unwrap();
        let report = locked.output(&dest).unwrap();
        let wasm = Artifact::Package(&locked).output(None, false).unwrap();
        match action {
            "remove" => fs::remove_file(&lock).unwrap(),
            "replace" => {
                let new = app.join("other");
                fs::copy(&lock, &new).unwrap();
                fs::rename(new, &lock).unwrap();
            }
            "edit" => fs::write(&lock, "changed").unwrap(),
            _ => unreachable!(),
        }
        let before = snapshot(&temp.0);
        assert!(locked.output(&dest).is_err());
        report.write(b"new").unwrap_err();
        wasm.write(b"new").unwrap_err();
        assert_eq!(snapshot(&temp.0), before);

        // An ordinary doc command can still read an unlocked package.
        panda(&app, &["doc", "-o", "../report"], 0);
        assert_ne!(fs::read(&dest).unwrap(), b"previous");
        if action != "replace" {
            let saved = snapshot(&temp.0);
            panda(&app, &["doc", "--locked", "-o", "../report"], 1);
            assert_eq!(snapshot(&temp.0), saved);
        }
    }
}

#[test]
fn unrelated_files_do_not_invalidate_a_build() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let project = Project::open(&app, Lock::Read).unwrap();
    let build = Artifact::Package(&project)
        .plan(None, false, Lock::Update)
        .unwrap();
    build
        .write_with(|stage| {
            fs::write(app.join("src/notes.txt"), "notes")?;
            fs::write(stage, "generated")
        })
        .unwrap();
    assert_eq!(
        fs::read(app.join("target/wasm/demo.wasm")).unwrap(),
        b"generated"
    );
}

#[test]
fn standalone_planning_returns_the_checked_text_and_preserves_utf8_diagnostics() {
    use panda_lang::project::{Output, read_source};

    let temp = Temp::new();
    let source = temp.0.join("sample.panda");
    let dest = temp.0.join("artifact");
    fs::write(&dest, "original").unwrap();
    for native in [false, true] {
        fs::write(&source, "fn main()\n  uses Console\n\n  do print(7)\n").unwrap();
        let (text, output) = Output::plan_standalone(&source, Some(dest.clone()), native).unwrap();
        fs::write(&source, "fn main()\n  uses Console\n\n  do print(9)\n").unwrap();
        assert_eq!(text, "fn main()\n  uses Console\n\n  do print(7)\n");
        output.write(b"stale").unwrap_err();
        assert_eq!(fs::read(&dest).unwrap(), b"original");

        fs::write(
            &source,
            b"fn main()\n  uses Console\n\n  do print(7)\n  \xff",
        )
        .unwrap();
        let expected = read_source(&source).unwrap_err();
        let actual = Output::plan_standalone(&source, None, native)
            .err()
            .unwrap();
        assert_eq!(actual.diagnostic, expected.diagnostic);
        assert!(actual.rendered.contains("expected UTF-8 source"));
        assert!(!temp.0.join("target").exists());
    }
}

#[test]
fn standalone_publication_rechecks_the_source_before_replacing_outputs() {
    for explicit in [false, true] {
        let temp = Temp::new();
        let source = temp.0.join("sample.panda");
        let external = temp.0.join("bundle");
        fs::write(&source, "fn main()\n  uses Console\n\n  do print(7)").unwrap();
        fs::write(&external, "original").unwrap();
        let planned = if explicit {
            panda_lang::project::Output::standalone(&source, &external).unwrap()
        } else {
            Artifact::Standalone(&source).output(None, false).unwrap()
        };
        planned
            .write_with(|stage| {
                fs::write(stage, "staged")?;
                let replacement = temp.0.join("replacement");
                fs::copy(&source, &replacement)?;
                fs::rename(replacement, &source)
            })
            .unwrap_err();
        assert_eq!(fs::read(&external).unwrap(), b"original");
        assert!(!temp.0.join("target").exists());
    }
}

#[test]
fn competing_publications_cannot_both_write_the_same_portable_name() {
    use std::{sync::Barrier, thread};
    for (existing, other_name) in [(true, "report"), (false, "report"), (false, "REPORT")] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let dest = app.join("report");
        if existing {
            fs::write(&dest, "original").unwrap();
        }
        let project = Project::open(&app, Lock::Read).unwrap();
        let first = project.output(&dest).unwrap();
        let other = app.join(other_name);
        let second = project.output(&other).unwrap();
        let start = Barrier::new(2);
        let (a, b) = thread::scope(|scope| {
            let left = scope.spawn(|| {
                start.wait();
                first.write(b"first")
            });
            start.wait();
            let right = second.write(b"second");
            (left.join().unwrap(), right)
        });
        assert_ne!(a.is_ok(), b.is_ok(), "{a:?} {b:?}");
        let (winner, text) = if a.is_ok() {
            (dest, "first")
        } else {
            (other, "second")
        };
        assert_eq!(fs::read_to_string(&winner).unwrap(), text);
        let files = fs::read_dir(&app)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|path| path.file_name().unwrap().eq_ignore_ascii_case("report"))
            .collect::<Vec<_>>();
        assert_eq!(files, [winner]);
    }
}

#[test]
fn unlink_and_recreate_with_identical_bytes_invalidates_a_plan() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dest = app.join("report");
    fs::write(&dest, "original").unwrap();
    for path in [
        dest.clone(),
        app.join("Panda.lock"),
        app.join("src/main.panda"),
    ] {
        let project = Project::open(&app, Lock::Locked).unwrap();
        let plan = project.output(&dest).unwrap();
        let bytes = fs::read(&path).unwrap();
        // Reuse the freed space immediately, without allocating a second file
        // or keeping our own descriptor open across the unlink.
        fs::remove_file(&path).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(plan.write(b"updated").is_err(), "{}", path.display());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&dest).unwrap(), b"original");
    }
}
