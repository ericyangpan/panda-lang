use super::*;
use crate::{Code, format, parser};

#[test]
fn source_stems_leave_room_for_the_complete_filename() {
    let stem = "a".repeat(249);
    let file = format!("{stem}.panda");
    assert_eq!(names::source_stem(Path::new(&file)), Some(stem.as_str()));
    let longer = format!("{stem}b");
    assert!(names::source_stem(Path::new(&format!("{longer}.panda"))).is_none());
    assert!(names::identifier(&longer));
    assert!(names::check_artifact_stem(Path::new("."), &longer, "app.name").is_ok());
}

fn valid_location(project: &Project, location: &Value) {
    let path = location["file"].as_str().unwrap();
    let file = project
        .sources
        .iter()
        .find(|s| s.path == Path::new(path))
        .unwrap();
    let start = location["startByte"].as_u64().unwrap() as usize;
    let end = location["endByte"].as_u64().unwrap() as usize;
    assert!(
        file.text.get(start..end).is_some(),
        "{location}\n{}",
        file.text
    );
}

fn valid_problem(project: &Project, e: &Problem) {
    let d = &e.diagnostic;
    assert_ne!(d["code"], Code::BACKEND.0, "{e}");
    valid_location(project, &d["primary"]);
    for note in d["related"].as_array().into_iter().flatten() {
        valid_location(project, &note["location"]);
    }
    for edit in d["suggestions"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["edits"].as_array().unwrap())
    {
        valid_location(project, edit);
    }
}

#[test]
fn project_edits_preserve_source_mapping_and_never_execute() {
    let mut p = Project::open(Path::new("examples/0.4/report"), Lock::Locked).unwrap();
    let original = p.compile(false, true).unwrap();
    for index in 0..p.sources.len() {
        let pristine = p.sources[index].text.clone();
        for (byte, c) in pristine.char_indices() {
            for replacement in ["", "\n", "变量"] {
                let mut text = pristine.clone();
                text.replace_range(byte..byte + c.len_utf8(), replacement);
                if parser::parse_at(&text, 0, true).is_ok() {
                    let pretty = format::format(&text).unwrap();
                    assert_eq!(format::format(&pretty).unwrap(), pretty);
                }
                p.sources[index].text = text;
                p.rebase();
                let result = p.compile(false, true);
                if let Err(error) = &result {
                    valid_problem(&p, error);
                }
                match p.index(true, false) {
                    Ok(index) => {
                        if matches!(&result, Err(e) if e.diagnostic["code"] == Code::ENTRY.0)
                            && index.problem.is_none()
                        {
                            // A library can be indexed but cannot be executed.
                            assert!(p.check(true).unwrap().entry.is_none());
                        } else {
                            assert_eq!(index.problem.is_none(), result.is_ok());
                        }
                        if let Some(error) = &index.problem {
                            valid_problem(&p, error);
                        }
                        for sym in index.symbols.values() {
                            valid_location(&p, &p.location(sym.span));
                        }
                        for edge in index.incoming.values().flatten() {
                            valid_location(&p, &p.location(edge.span));
                        }
                    }
                    Err(error) => {
                        assert!(result.is_err());
                        valid_problem(&p, &error);
                    }
                }
            }
        }
        p.sources[index].text = pristine;
        p.rebase();
    }
    assert_eq!(p.compile(false, true).unwrap(), original);
}

#[test]
fn project_nesting_stays_within_the_same_parser_limits_as_a_file() {
    let mut p = Project::open(Path::new("examples/0.4/report"), Lock::Locked).unwrap();
    let i = p
        .sources
        .iter()
        .position(|s| s.module.is_empty() && s.package == p.name)
        .unwrap();
    for tail in [
        "()".to_owned(),
        ["1"; 128].join("+"),
        format!("{}1{}", "f(".repeat(63), ")".repeat(63)),
    ] {
        let nested = (0..64)
            .map(|i| format!("{}if true\n", " ".repeat(i + 1)))
            .collect::<String>();
        p.sources[i].text = format!(
            "fn f(_ n: Int) -> Int\n  n\nfn main()\n{nested}{}{tail}",
            " ".repeat(65)
        );
        p.rebase();
        let _ = p.index(true, true);
        if let Err(e) = p.compile(false, true) {
            valid_problem(&p, &e);
        }
    }
}

fn apply_changes(changes: &[files::Change<'_>]) -> Result<()> {
    files::Batch {
        changes,
        inputs: None,
    }
    .install(|| Ok(()))
    .map(files::Installed::keep)
}

#[test]
fn revisions_are_checked_before_a_batch_is_installed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let entries = || {
        std::fs::read_dir(root)
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let first = root.join("a");
    let second = root.join("b");
    std::fs::write(&first, "old").unwrap();
    std::fs::write(&second, "old").unwrap();
    let a = files::Revision::required(&first).unwrap();
    let b = files::Revision::required(&second).unwrap();
    std::fs::write(&second, "new").unwrap();
    let before = entries();
    let result = apply_changes(&[
        files::Change {
            path: &first,
            original: Some(a.original()),
            text: "replacement",
        },
        files::Change {
            path: &second,
            original: Some(b.original()),
            text: "old",
        },
    ]);
    assert!(result.unwrap_err().rendered.contains("changed"));
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "old");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "new");
    assert_eq!(entries(), before);
}

#[test]
fn batch_name_checks_scan_each_parent_three_times_regardless_of_file_count() {
    let temp = tempfile::tempdir().unwrap();
    let mut files = vec![];
    for dir in ["a", "b"] {
        let root = temp.path().join(dir);
        std::fs::create_dir(&root).unwrap();
        for n in 0..64 {
            let path = root.join(format!("source_{n}.panda"));
            std::fs::write(&path, "old").unwrap();
            files.push(path);
        }
    }
    let revisions: Vec<_> = files
        .iter()
        .map(|path| files::Revision::required(path).unwrap())
        .collect();
    let changes = files
        .iter()
        .zip(&revisions)
        .map(|(path, revision)| files::Change {
            path,
            original: Some(revision.original()),
            text: "new",
        })
        .collect::<Vec<_>>();
    paths::SCANS.set(0);
    apply_changes(&changes).unwrap();
    assert_eq!(paths::SCANS.get(), 6);
    assert!(
        files
            .iter()
            .all(|path| std::fs::read(path).unwrap() == b"new")
    );
}

#[test]
fn package_layout_shares_the_spelling_scan_and_rechecks_new_entries() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("package");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("Panda.toml"), "").unwrap();
    let interface = dir.join(pack::INTERFACE);
    let object = dir.join(pack::OBJECT);
    let inspect = || layout::package_layout(&dir, Some([&interface, &object]));
    paths::SCANS.set(0);
    assert!(!inspect().unwrap().1);
    assert_eq!(paths::SCANS.get(), 1);
    fs::create_dir(dir.join("src")).unwrap();
    paths::SCANS.set(0);
    assert!(!inspect().unwrap().1);
    // Each sibling set is local to this call. The two remaining checks in
    // src/ are the nested-package exclusion and the standalone build tree.
    assert_eq!(paths::SCANS.get(), 3);
    fs::write(&object, "packed").unwrap();
    assert!(inspect().unwrap().1);
    fs::remove_file(&object).unwrap();
    for name in ["panda.lock", "TARGET", "Panda.PANDAI", "panda.pandao"] {
        fs::write(dir.join(name), "bad").unwrap();
        assert!(inspect().is_err(), "{name}");
        fs::remove_file(dir.join(name)).unwrap();
    }
    assert!(!inspect().unwrap().1);
}

#[test]
fn reserved_directory_names_follow_the_whole_artifact_tree() {
    for key in ["target", "standalone", "wasm", "native"] {
        assert!(artifact::ROOT.reserves(key));
    }
    assert!(!artifact::ROOT.reserves("station"));
}
