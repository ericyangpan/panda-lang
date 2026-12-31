//! Apply the same fixtures on case-sensitive and case-insensitive hosts.
use super::*;
use std::collections::BTreeMap;

// Include empty directories and exact entry spelling, not just the file
// requested by the command. A failed write must leave no extra aliases.
pub(super) fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut tree = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            tree.extend(snapshot(&path));
            tree.insert(path, None);
        } else {
            tree.insert(path.clone(), Some(fs::read(path).unwrap()));
        }
    }
    tree
}

fn rejected(root: &Path, args: &[&str]) -> String {
    let before = snapshot(root);
    let result = panda(root, args, 1);
    assert_eq!(snapshot(root), before, "{args:?}");
    String::from_utf8(result.stderr).unwrap()
}

#[test]
fn source_extension_aliases_fail_discovery_before_any_writes() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let adopt = temp.0.join("adopt");
    fs::create_dir_all(adopt.join("src")).unwrap();
    for name in [
        "MAIN.PANDA",
        "math.Panda",
        "extra.paNda",
        "extra.pandA",
        ".PANDA",
        ".panda",
    ] {
        let file = adopt.join("src").join(name);
        fs::write(&file, "fn main()\n  uses Console\n\n  do print(1)\n").unwrap();
        rejected(&adopt, &["init"]);
        rejected(&adopt, &["init", "--lib"]);
        fs::remove_file(file).unwrap();
        let other = app.join("src").join(name);
        if other.exists() {
            continue;
        } // The lowercase file already occupies this slot.
        fs::write(&other, "fn main()\n  uses Console\n\n  do print(2)\n").unwrap();
        for cmd in [
            "check", "lint", "fmt", "fix", "build", "run", "verify", "doc",
        ] {
            rejected(&app, &[cmd]);
        }
        fs::remove_file(other).unwrap();
    }
    for name in ["alternate.pd", "alternate.pnd", "notes.md"] {
        fs::write(adopt.join("src").join(name), "untouched").unwrap();
    }
    panda(&adopt, &["init"], 0);
    panda(&adopt, &["verify"], 0);
}

#[test]
fn parent_spelling_is_checked_before_adoption_reading_or_editing() {
    let temp = Temp::new();
    fs::create_dir(temp.0.join("Empty")).unwrap();
    rejected(&temp.0, &["init", "empty"]);
    rejected(&temp.0, &["init", "empty/sub"]);
    let app = temp.package("Demo", false);
    fs::write(
        app.join("src/main.panda"),
        "fn main()\n  uses Console\n\n  do   print(4)",
    )
    .unwrap();
    for cmd in ["check", "fmt", "fix", "build", "lint", "run"] {
        rejected(&temp.0, &[cmd, "demo"]);
        rejected(&temp.0, &[cmd, "Demo/SRC/main.panda"]);
    }
}

#[test]
fn reserved_entries_must_have_the_expected_type() {
    for name in ["target", "src", "Panda.toml", "Panda.lock"] {
        let temp = Temp::new();
        let app = temp.package("demo", false);
        let entry = app.join(name);
        if name.starts_with("Panda.") {
            fs::remove_file(&entry).unwrap();
            fs::create_dir(&entry).unwrap();
        } else {
            if entry.exists() {
                fs::remove_dir_all(&entry).unwrap();
            }
            fs::write(&entry, "keep").unwrap();
        }
        for cmd in ["check", "verify", "build", "doc", "fmt", "fix"] {
            rejected(&app, &[cmd]);
        }
    }
}

#[test]
fn nonportable_dependency_components_fail_in_cli_and_authored_manifests() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let file = app.join("Panda.toml");
    let original = fs::read_to_string(&file).unwrap();
    for name in [
        "aux",
        "nul.txt",
        "COM¹",
        "LPT9",
        "a?b",
        "a*b",
        "a|b",
        "a<b",
        "x.",
        "x ",
        "\u{200d}",
        "x\u{202e}y",
        "tag\u{037e}1",
        "a\u{0340}",
        &"气".repeat(86),
    ] {
        let relative = format!("../{name}/sensors");
        rejected(&app, &["pkg", "add", "sensors", "--path", &relative]);
        fs::write(
            &file,
            format!("{original}\nsensors = {{ path = '{relative}', version = '*' }}\n"),
        )
        .unwrap();
        let error = Project::open(&app, Lock::Read).unwrap_err();
        assert!(
            error.rendered.contains("portable dependency"),
            "{name}: {error}"
        );
        rejected(&app, &["pkg", "lock"]);
        fs::write(&file, &original).unwrap();
    }
    fs::create_dir(temp.0.join("气象站")).unwrap();
    temp.package("气象站/sensors", true);
    panda(
        &app,
        &["pkg", "add", "sensors", "--path", "../气象站/./sensors"],
        0,
    );
    panda(&app, &["verify"], 0);
}

#[cfg(unix)]
#[test]
fn host_only_directories_are_allowed_outside_persisted_paths() {
    let temp = Temp::new();
    let app = temp.package("consumer", false);
    for name in ["aux", "trailing.", "question?mark", "trailing "] {
        panda(&temp.0, &["init", name, "--lib", "--name", "sensors"], 0);
        panda(&temp.0, &["verify", name], 0);
        rejected(
            &app,
            &["pkg", "add", "sensors", "--path", &format!("../{name}")],
        );
    }
}

pub(super) fn output_project(temp: &Temp, name: &str) -> PathBuf {
    let app = temp.package(name, false);
    // The generated math module uses pub and cannot be compiled standalone.
    fs::write(
        app.join("standalone.panda"),
        "fn main()\n  uses Console\n\n  do print(42)\n",
    )
    .unwrap();
    panda(&app, &["check", "standalone.panda"], 0);
    panda(&app, &["check"], 0);
    app
}

// Exercise each policy through every producer. Invalid native destinations
// must fail before invoking rustc, just like Wasm and documentation.
fn reject_outputs(app: &Path, output: &str) {
    for args in [
        &["doc", "-o", output][..],
        &["build", "-o", output],
        &["build", "--target", "native", "-o", output],
        &["build", "standalone.panda", "-o", output],
        &[
            "build",
            "standalone.panda",
            "--target",
            "native",
            "-o",
            output,
        ],
    ] {
        let msg = rejected(app, args);
        assert!(
            ["reserved", "conflicts", "portable output", "distinct"]
                .iter()
                .any(|reason| msg.contains(reason)),
            "{args:?}: {msg}"
        );
    }
}

#[test]
fn outputs_cannot_occupy_reserved_slots_or_traverse_misspelled_directories() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    for name in ["target", "TARGET", "src/../Target", "SRC", "./src"] {
        reject_outputs(&app, name);
    }
    panda(&app, &["build"], 0);
    fs::create_dir_all(app.join("target/Docs/Api")).unwrap();
    fs::write(app.join("target/Docs/Api/report"), "keep").unwrap();
    for output in [
        "TARGET/wasm/demo.wasm",
        "./TARGET/no_file",
        "target/docs/Api/report",
        "target/Docs/API/new",
        "target/Docs/Api/REPORT",
        "target/docs/../wasm/demo.wasm",
        "target/Docs/Api/report/",
        "target/Docs/Api/report/.",
    ] {
        reject_outputs(&app, output);
    }
    reject_outputs(&app, app.join("TARGET/wasm/demo.wasm").to_str().unwrap());
    panda(&app, &["doc", "-o", "target/Docs/Api/report"], 0);
    assert!(
        fs::read_to_string(app.join("target/Docs/Api/report"))
            .unwrap()
            .contains("demo.math.square")
    );
    // A reserved root name remains an ordinary leaf outside a package.
    panda(&app, &["doc", "-o", "target/Docs/target"], 0);
}

#[test]
fn hard_links_to_a_stale_lock_cannot_be_outputs() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    let lock = app.join("Panda.lock");
    fs::write(&lock, "# stale\n").unwrap();
    fs::hard_link(&lock, app.join("alias")).unwrap();
    reject_outputs(&app, "alias");
}

#[test]
fn output_collisions_do_not_depend_on_the_host_or_lock_freshness() {
    let temp = Temp::new();
    let app = output_project(&temp, "Demo");
    panda(&app, &["build"], 0);
    let exe = std::env::consts::EXE_SUFFIX;
    fs::create_dir(app.join("target/native")).unwrap();
    fs::write(
        app.join(format!("target/native/Demo{exe}")),
        "existing native",
    )
    .unwrap();
    let manifest = app.join("Panda.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("Demo", "demo"),
    )
    .unwrap();
    let lock = app.join("Panda.lock");
    fs::write(&lock, "# stale\n").unwrap();
    for target in ["wasm", "native"] {
        rejected(&app, &["build", "--target", target]);
    }
    let error = panda(&app, &["build"], 1);
    assert!(String::from_utf8_lossy(&error.stderr).contains("Demo.wasm"));
    for (existing, requested) in [
        ("Résumé", "RÉSUMÉ"),
        ("Straße", "STRASSE"),
        ("K.txt", "K.txt"),
        ("data", "DATA"),
    ] {
        let original = app.join(existing);
        fs::write(&original, "original").unwrap();
        reject_outputs(&app, requested);
        // exFAT can list a decomposed spelling but require the spelling
        // passed to create when unlinking a file.
        fs::remove_file(original).unwrap();
    }
    panda(&app, &["build", "-o", "selected.wasm"], 0);
    panda(&app, &["verify"], 0);
}

#[test]
fn output_limits_measure_bytes_and_include_the_complete_suffix() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    for name in [
        "a".repeat(256),
        "气".repeat(86),
        format!("{}.txt", "a".repeat(252)),
    ] {
        reject_outputs(&app, &name);
    }
    for name in ["a".repeat(255), "气".repeat(85)] {
        panda(&app, &["build", "-o", &name], 0);
        panda(&app, &["doc", "-o", &name], 0);
        assert!(
            fs::read_to_string(app.join(&name))
                .unwrap()
                .contains("demo.math.square")
        );
    }
}

#[test]
fn standalone_defaults_check_both_artifact_names_and_build_directory_slots() {
    let temp = Temp::new();
    let root = &temp.0;
    fs::write(
        root.join("demo.panda"),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    for name in ["target", "TARGET"] {
        rejected(root, &["build", "demo.panda", "-o", name]);
    }
    fs::create_dir(root.join("target")).unwrap();
    for (target, ext) in [("native", std::env::consts::EXE_SUFFIX), ("wasm", ".wasm")] {
        fs::create_dir_all(root.join(format!("target/standalone/{target}"))).unwrap();
        fs::write(
            root.join(format!("target/standalone/{target}/Demo{ext}")),
            "previous",
        )
        .unwrap();
        rejected(root, &["build", "demo.panda", "--target", target]);
    }
}

#[test]
fn installation_revalidates_changed_or_new_destinations() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    let project = Project::open(&app, Lock::Locked).unwrap();
    let output = app.join("report");
    for existing in [false, true] {
        let pending = project.output(&output).unwrap();
        let result = pending.write_with(|stage| {
            fs::write(stage, "new artifact")?;
            if existing {
                fs::rename(&output, app.join("original"))?;
            }
            fs::write(&output, "other writer")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&output).unwrap(), b"other writer");
    }
    let pending = project.output(&output).unwrap();
    assert!(
        pending
            .write_with(|stage| {
                fs::write(stage, "partial")?;
                Err(std::io::Error::other("producer failed"))
            })
            .is_err()
    );
    assert_eq!(fs::read(&output).unwrap(), b"other writer");
    assert!(fs::read_dir(&app).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".panda-stage-")
    }));
}

#[test]
fn in_place_edits_are_detected_even_at_the_same_length_and_timestamp() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    let project = Project::open(&app, Lock::Locked).unwrap();
    let dest = app.join("report");
    fs::write(&dest, b"one").unwrap();
    let stamp = dest.metadata().unwrap().modified().unwrap();
    let result = project.output(&dest).unwrap().write_with(|stage| {
        fs::write(stage, b"generated")?;
        fs::write(&dest, b"two")?;
        fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .set_modified(stamp)
    });
    assert!(result.unwrap_err().rendered.contains("changed"));
    assert_eq!(fs::read(&dest).unwrap(), b"two");
}

#[test]
fn nested_initialization_preserves_the_parent_layout() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::remove_file(app.join("Panda.lock")).unwrap();
    for name in [
        "TARGET",
        "target",
        "src",
        "SRC",
        "Panda.lock",
        "PANDA.LOCK",
        "src/../Target",
    ] {
        rejected(&app, &["init", name, "--lib", "--name", "child"]);
    }
    fs::create_dir(app.join("target")).unwrap();
    for name in ["src", "target"] {
        rejected(&app.join(name), &["init", "--lib"]);
    }
    panda(&app, &["init", "child", "--lib"], 0);
    panda(&app, &["pkg", "lock"], 0);
    panda(&app, &["verify"], 0);
}

#[test]
fn discovery_skips_only_structurally_valid_apple_double_metadata() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let sidecar = app.join("src/math/._square.panda");
    let mut metadata = vec![0, 5, 0x16, 7, 0, 2, 0, 0];
    metadata.extend_from_slice(b"Mac OS X        ");
    metadata.extend_from_slice(&1u16.to_be_bytes());
    for field in [9u32, 38, 32] {
        metadata.extend_from_slice(&field.to_be_bytes());
    }
    metadata.resize(70, 0);
    fs::write(&sidecar, &metadata).unwrap();
    for cmd in ["check", "fmt", "fix", "verify"] {
        panda(&app, &[cmd], 0);
        assert_eq!(fs::read(&sidecar).unwrap(), metadata);
    }
    rejected(&app, &["check", "src/math/._square.panda"]);
    for invalid in [
        &metadata[..69],
        &metadata[..8],
        b"fn main()\n  uses Console\n\n  do print(1)\n",
    ] {
        fs::write(&sidecar, invalid).unwrap();
        rejected(&app, &["check"]);
    }
    metadata[29] = 1;
    fs::write(&sidecar, metadata).unwrap();
    rejected(&app, &["verify"]);
}

#[test]
fn default_artifacts_are_disjoint_across_scopes_and_targets() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::create_dir(app.join("target")).unwrap();
    fs::write(app.join("target/demo.wasm"), "old output").unwrap();
    fs::write(
        app.join("demo.panda"),
        "fn main()\n  uses Console\n\n  do print(2)\n",
    )
    .unwrap();
    fs::write(
        app.join("demo.wasm.panda"),
        "fn main()\n  uses Console\n\n  do print(3)\n",
    )
    .unwrap();
    panda(&app, &["build"], 0);
    let package = fs::read(app.join("target/wasm/demo.wasm")).unwrap();
    panda(&app, &["build", "demo.panda"], 0);
    let file = fs::read(app.join("target/standalone/wasm/demo.wasm")).unwrap();
    assert_ne!(package, file);
    let exe = std::env::consts::EXE_SUFFIX;
    for (src, path, expected) in [
        (".", "target/native/demo", "144\n"),
        ("demo.panda", "target/standalone/native/demo", "2\n"),
        (
            "demo.wasm.panda",
            "target/standalone/native/demo.wasm",
            "3\n",
        ),
    ] {
        panda(&app, &["build", src, "--target", "native"], 0);
        let binary = app.join(format!("{path}{exe}"));
        let result = Command::new(&binary).output().unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, expected.as_bytes());
    }
    assert_eq!(
        fs::read(app.join("target/demo.wasm")).unwrap(),
        b"old output"
    );
    assert_eq!(
        fs::read(app.join("target/wasm/demo.wasm")).unwrap(),
        package
    );
    assert_eq!(
        fs::read(app.join("target/standalone/wasm/demo.wasm")).unwrap(),
        file
    );
}

#[test]
fn intermediate_build_directories_cannot_become_files_or_packages() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    fs::create_dir(app.join("target")).unwrap();
    for name in ["target/wasm", "target/NATIVE", "target/Standalone"] {
        reject_outputs(&app, name);
        rejected(&app, &["init", name, "--lib"]);
    }
    fs::create_dir(app.join("target/standalone")).unwrap();
    for name in ["target/standalone/wasm", "target/standalone/NATIVE"] {
        reject_outputs(&app, name);
        rejected(&app, &["init", name, "--lib"]);
    }
    fs::write(app.join("target/standalone/wasm"), "keep").unwrap();
    rejected(&app, &["build", "standalone.panda"]);
    fs::create_dir(app.join("target/WASM")).unwrap();
    rejected(&app, &["build"]);
}

#[cfg(unix)]
#[test]
fn explicit_and_default_paths_reject_links_at_every_build_directory() {
    use std::os::unix::fs::symlink;
    for component in [
        "target",
        "target/standalone",
        "target/standalone/wasm",
        "target/standalone/native",
    ] {
        let temp = Temp::new();
        let root = &temp.0;
        fs::write(
            root.join("demo.panda"),
            "fn main()\n  uses Console\n\n  do print(7)\n",
        )
        .unwrap();
        let foreign = root.join("foreign");
        fs::create_dir(&foreign).unwrap();
        let dest = foreign.join("demo.wasm");
        fs::write(&dest, "keep").unwrap();
        let before = snapshot(&foreign);
        let dir = root.join(component);
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        symlink(&foreign, &dir).unwrap();
        let kind = if component.ends_with("native") {
            "native"
        } else {
            "wasm"
        };
        panda(root, &["build", "demo.panda", "--target", kind], 1);
        for suffix in ["demo.wasm", "fresh"] {
            let path = format!("{component}/{suffix}");
            let error = panda(root, &["build", "demo.panda", "-o", &path], 1);
            assert!(String::from_utf8_lossy(&error.stderr).contains("build directory"));
        }
        assert_eq!(snapshot(&foreign), before);
        // Ordinary explicit paths outside Panda's build tree still follow host rules.
        symlink(&foreign, root.join("export")).unwrap();
        panda(root, &["build", "demo.panda", "-o", "export/ok"], 0);
    }
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::create_dir_all(app.join("target/foreign")).unwrap();
    symlink("foreign", app.join("target/wasm")).unwrap();
    for cmd in ["build", "doc"] {
        panda(&app, &[cmd, "-o", "target/wasm/report"], 1);
    }
    assert!(!app.join("target/foreign/report").exists());
}

#[test]
fn directory_roles_do_not_depend_on_the_writer() {
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    fs::create_dir(app.join("scripts")).unwrap();
    fs::write(
        app.join("scripts/run.panda"),
        "fn main()\n  uses Console\n\n  do print(1)\n",
    )
    .unwrap();
    for base in ["src", "scripts"] {
        for suffix in [
            "target",
            "target/standalone",
            "target/standalone/wasm",
            "target/native",
        ] {
            let slot = format!("{base}/{suffix}");
            fs::create_dir_all(app.join(&slot).parent().unwrap()).unwrap();
            reject_outputs(&app, &slot);
            rejected(&app, &["init", &slot, "--lib"]);
        }
    }
    for name in [
        "src/child.panda",
        "src/child.PANDA",
        "src/../src/child.PanDa",
    ] {
        rejected(&app, &["init", name, "--lib", "--name", "child"]);
    }
    panda(&app, &["verify"], 0);
    panda(&app, &["build", "scripts/run.panda"], 0);
}

#[test]
fn existing_build_tree_is_validated_without_creating_missing_directories() {
    for prefix in ["target", "src/target"] {
        for slot in [
            "wasm",
            "NATIVE",
            "Standalone",
            "standalone/native",
            "standalone/WASM",
        ] {
            let temp = Temp::new();
            let app = temp.package("demo", false);
            let dir = app.join(prefix).join(slot);
            fs::create_dir_all(dir.parent().unwrap()).unwrap();
            fs::write(&dir, "keep").unwrap();
            for cmd in ["check", "verify", "build", "doc", "fmt", "fix"] {
                rejected(&app, &[cmd]);
            }
            fs::remove_file(app.join("Panda.toml")).unwrap();
            fs::remove_file(app.join("Panda.lock")).unwrap();
            rejected(&app, &["init"]);
        }
    }
}

#[cfg(unix)]
#[test]
fn bad_ancestors_cannot_redirect_writes_or_create_directories() {
    use std::os::unix::fs::symlink;
    let temp = Temp::new();
    let app = output_project(&temp, "demo");
    let foreign = temp.0.join("foreign");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("keep"), "keep").unwrap();
    fs::write(
        foreign.join("loose.panda"),
        "fn main()\n  uses Console\n\n  do print(7)\n",
    )
    .unwrap();
    for slot in ["target", "src/target", "src/target/standalone/wasm"] {
        let path = app.join(slot);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&foreign, &path).unwrap();
        let dest = format!("{slot}/keep");
        let before = snapshot(&foreign);
        for cmd in ["build", "doc"] {
            rejected(&app, &[cmd, "-o", &dest]);
        }
        rejected(&app, &["build", &format!("{slot}/loose.panda")]);
        assert_eq!(snapshot(&foreign), before);
        fs::remove_file(path).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn reserved_links_are_rejected_on_input_and_dependency_paths() {
    use std::os::unix::fs::symlink;
    let temp = Temp::new();
    let foreign = temp.package("foreign", false);
    let consumer = temp.package("consumer", false);
    let app = output_project(&temp, "demo");
    fs::write(
        foreign.join("loose.panda"),
        "fn main()\n  uses Console\n\n  do  print(1)",
    )
    .unwrap();
    fs::write(foreign.join("Panda.lock"), "keep").unwrap();
    let before = snapshot(&foreign);
    fs::create_dir(app.join("scripts")).unwrap();
    fs::write(
        app.join("scripts/run.panda"),
        "fn main()\n  uses Console\n\n  do print(1)\n",
    )
    .unwrap();
    for slot in [
        "target",
        "src/target",
        "scripts/target",
        "scripts/target/standalone/wasm",
        "src",
    ] {
        let link = app.join(slot);
        if slot == "src" {
            fs::rename(&link, app.join("modules")).unwrap();
        }
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&foreign, &link).unwrap();
        let source = format!("{slot}/loose.panda");
        for cmd in ["check", "lint", "run", "build", "fmt", "fix"] {
            panda(&app, &[cmd, &source], 1);
            panda(&app, &[cmd, slot], 1);
        }
        panda(&app, &["pkg", "lock", slot], 1);
        panda(&app, &["build", slot, "-o", "other.wasm"], 1);
        assert!(!app.join("other.wasm").exists());
        rejected(
            &consumer,
            &[
                "pkg",
                "add",
                "foreign",
                "--path",
                &format!("../demo/{slot}"),
            ],
        );
        assert_eq!(snapshot(&foreign), before);
        fs::remove_file(link).unwrap();
    }
    symlink(&foreign, app.join("external")).unwrap();
    panda(&app, &["fmt", "external/loose.panda"], 0);
    assert_eq!(
        fs::read(foreign.join("loose.panda")).unwrap(),
        b"fn main()\n  uses Console\n\n  do print(1)\n"
    );
    panda(
        &consumer,
        &["pkg", "add", "foreign", "--path", "../demo/external"],
        0,
    );
}

#[cfg(unix)]
#[test]
fn unix_socket_cannot_be_a_standalone_source() {
    use std::os::unix::net::UnixListener;
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("input.panda");
    let _socket = UnixListener::bind(&source).unwrap();
    for cmd in ["check", "lint", "fmt", "fix", "run", "build"] {
        let result = panda(temp.path(), &[cmd, "input.panda"], 1);
        assert!(String::from_utf8_lossy(&result.stderr).contains("regular file"));
    }
    assert!(!temp.path().join("target").exists());
}

#[test]
fn standalone_output_apis_validate_inputs_before_creating_directories() {
    use panda_lang::project::{Artifact, Output};
    let temp = Temp::new();
    let root = &temp.0;
    for name in [
        "missing.panda",
        "wrong.pd",
        "气温.panda",
        "double.panda.panda",
    ] {
        let path = root.join(name);
        if name != "missing.panda" {
            fs::write(&path, "fn main()\n  uses Console\n\n  do print(1)\n").unwrap();
        }
        assert!(Artifact::Standalone(&path).output(None, false).is_err());
        assert!(Output::standalone(&path, &root.join("result")).is_err());
        assert!(!root.join("target").exists());
    }
}

#[test]
fn adopting_a_parent_never_reclassifies_an_existing_package() {
    for slot in [
        "src",
        "target",
        "target/wasm",
        "target/native",
        "target/standalone",
        "target/standalone/native",
        "src/target",
        "src/target/standalone/wasm",
    ] {
        let temp = Temp::new();
        let parent = temp.0.join("parent");
        let child = parent.join(slot);
        fs::create_dir_all(&child).unwrap();
        panda(&child, &["init", "--name", "child", "--lib"], 0);
        rejected(&parent, &["init"]);
        assert!(!parent.join("Panda.toml").exists());
        panda(&child, &["verify"], 0);
    }
    let temp = Temp::new();
    let parent = temp.0.join("parent");
    fs::create_dir_all(parent.join("nested")).unwrap();
    panda(&parent, &["init", "nested", "--lib"], 0);
    panda(&parent, &["init"], 0);
    panda(&parent, &["verify"], 0);
    panda(&parent, &["verify", "nested"], 0);
}

#[test]
fn generated_ignore_rules_include_nested_standalone_builds() {
    let temp = Temp::new();
    for (name, library) in [("app", false), ("library", true)] {
        let app = temp.package(name, library);
        assert_eq!(
            fs::read_to_string(app.join(".gitignore")).unwrap(),
            "/target/\n**/target/standalone/\n"
        );
    }
}

#[test]
fn hard_links_in_an_edit_batch_are_preserved_before_the_first_write() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let first = module_path(&app, "alpha");
    let second = module_path(&app, "beta");
    fs::write(&first, "fn x() -> Int\n    1").unwrap();
    fs::hard_link(&first, &second).unwrap();
    let original = same_file::Handle::from_path(&first).unwrap();
    for cmd in ["fmt", "fix"] {
        let error = rejected(&app, &[cmd]);
        assert!(
            error.contains("same file")
                && error.contains("alpha.panda")
                && error.contains("beta.panda")
        );
        assert_eq!(rejected(&app, &[cmd, "--dry-run"]), error);
        for path in [&first, &second] {
            assert_eq!(same_file::Handle::from_path(path).unwrap(), original);
        }
    }

    // Shared inputs do not prevent an unrelated edit.
    fs::write(&first, "fn x() -> Int\n  1\n").unwrap();
    let main = app.join("src/main.panda");
    for cmd in ["fmt", "fix"] {
        fs::write(&main, "fn main()\n  uses Console\n\n  do   print(1)").unwrap();
        panda(&app, &[cmd], 0);
        assert_eq!(
            fs::read(&main).unwrap(),
            b"fn main()\n  uses Console\n\n  do print(1)\n"
        );
        assert!(same_file::is_same_file(&first, &second).unwrap());
    }
}

#[test]
fn hard_links_between_manifest_and_lock_are_rejected_before_pkg_edits() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    temp.package("maths", true);
    let manifest = app.join("Panda.toml");
    let lock = app.join("Panda.lock");
    fs::remove_file(&lock).unwrap();
    fs::hard_link(&manifest, &lock).unwrap();
    let error = rejected(&app, &["pkg", "add", "maths", "--path", "../maths"]);
    assert!(error.contains("same file"));
    assert!(same_file::is_same_file(&manifest, &lock).unwrap());
}

#[test]
fn hard_links_to_project_inputs_block_lock_refreshes_across_commands() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let dep = temp.package("other", true);
    temp.package("extra", true);
    edit_dependency(&app, "other", Some(("../other", "*"))).unwrap();
    let lock = app.join("Panda.lock");
    for input in [
        app.join("Panda.toml"),
        app.join("src/main.panda"),
        dep.join("Panda.toml"),
        dep.join("src/math/square.panda"),
    ] {
        fs::remove_file(&lock).unwrap();
        fs::hard_link(&input, &lock).unwrap();
        for args in [
            &["pkg", "lock"][..],
            &["pkg", "add", "extra", "--path", "../extra"],
            &["build"],
            &["run"],
            &["test"],
        ] {
            assert!(rejected(&app, args).contains("same file"), "{args:?}");
            assert!(same_file::is_same_file(&lock, &input).unwrap());
        }
        panda(&app, &["check"], 0);
    }
}

#[test]
fn a_reserved_package_root_has_the_same_role_from_inside_and_outside() {
    for slot in [
        "src",
        "src/child.panda",
        "target",
        "target/wasm",
        "target/standalone/native",
    ] {
        let temp = Temp::new();
        let outer = temp.package("outer", false);
        let inner = temp.package("inner", false);
        let root = outer.join(slot);
        if slot == "src" {
            fs::rename(&root, outer.join("original")).unwrap();
        }
        fs::create_dir_all(root.parent().unwrap()).unwrap();
        fs::rename(inner, &root).unwrap();
        let before = snapshot(&root);
        panda(&outer, &["check", slot], 1);
        panda(&root, &["check", "."], 1);
        panda(&root.join("src"), &["check", ".."], 1);
        panda(&root, &["pkg", "lock"], 1);
        panda(&root, &["build"], 1);
        assert_eq!(before, snapshot(&root), "{slot}");
    }
}
