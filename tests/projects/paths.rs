//! Apply the same fixtures on case-sensitive and case-insensitive hosts.
use super::*;
use std::collections::BTreeMap;

// Include empty directories and exact entry spelling, not just the file
// requested by the command. A failed write must leave no extra aliases.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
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

fn rejected(root: &Path, args: &[&str]) {
    let before = snapshot(root);
    panda(root, args, 1);
    assert_eq!(snapshot(root), before, "{args:?}");
}

#[test]
fn source_extension_aliases_fail_discovery_before_any_writes() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let adopt = temp.0.join("adopt");
    fs::create_dir_all(adopt.join("src")).unwrap();
    for name in [
        "MAIN.PND",
        "math.Pnd",
        "extra.pNd",
        "extra.pnD",
        ".PND",
        ".pnd",
    ] {
        let file = adopt.join("src").join(name);
        fs::write(&file, "do print(1)\n").unwrap();
        rejected(&adopt, &["init"]);
        rejected(&adopt, &["init", "--lib"]);
        fs::remove_file(file).unwrap();
        let other = app.join("src").join(name);
        if other.exists() {
            continue;
        } // The lowercase file already occupies this slot.
        fs::write(&other, "do print(2)\n").unwrap();
        for cmd in [
            "check", "lint", "fmt", "fix", "build", "run", "verify", "doc",
        ] {
            rejected(&app, &[cmd]);
        }
        fs::remove_file(other).unwrap();
    }
    for name in ["alternate.pd", "alternate.panda", "notes.md"] {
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
    fs::write(app.join("src/main.pnd"), "do   print(4)").unwrap();
    for cmd in ["check", "fmt", "fix", "build", "lint", "run"] {
        rejected(&temp.0, &[cmd, "demo"]);
        rejected(&temp.0, &[cmd, "Demo/SRC/main.pnd"]);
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
