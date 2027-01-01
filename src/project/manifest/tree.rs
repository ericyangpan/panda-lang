//! Stage and check an entire package before a no-clobber directory move.
use super::{Inputs, Problem, Result, Revision, names};
use crate::project::{
    files::Installed,
    install::{Guards, Staging},
    layout, output, paths,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

fn vacant(path: &Path) -> Result<()> {
    if paths::entry(path)?.is_some() {
        return Err(Problem::input(path, "expected a new package directory"));
    }
    Ok(())
}

pub(super) type Tree = BTreeMap<PathBuf, String>;

// macOS can create AppleDouble siblings even for newly created directories
// on FAT volumes. Only count them as metadata for an expected package entry.
fn paired_metadata(root: &Path, path: &Path, entries: &BTreeMap<String, PathBuf>) -> Result<bool> {
    let Some(name) = path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("._"))
    else {
        return Ok(false);
    };
    if name.is_empty() || !layout::apple_double(path).map_err(|e| Problem::input(path, e))? {
        return Ok(false);
    }
    let relative = path.strip_prefix(root).unwrap().with_file_name(name);
    let Some(actual) = relative.to_str() else {
        return Ok(false);
    };
    Ok(entries
        .get(&names::collision_key(actual))
        .and_then(|p| p.to_str())
        .is_some_and(|expected| {
            expected == actual
                || paths::decomposes(root) && names::decomposed_spelling(expected, actual)
        }))
}

fn verify_contents(
    root: &Path,
    files: &Tree,
    entries: &BTreeMap<String, PathBuf>,
    batch: Option<&Installed<'_>>,
) -> Result<()> {
    let mut dirs = vec![root.to_owned()];
    let mut found = 0;
    while let Some(dir) = dirs.pop() {
        let fail = |e| Problem::input(&dir, e);
        for file in fs::read_dir(&dir).map_err(fail)? {
            let file = file.map_err(fail)?;
            if batch.is_some_and(|b| b.is_staging(&file.path()))
                || paired_metadata(root, &file.path(), entries)?
            {
                continue;
            }
            found += 1;
            if found > entries.len() {
                return Err(Problem::input(
                    &file.path(),
                    "unexpected staged package entry",
                ));
            }
            let ty = file.file_type().map_err(fail)?;
            if !ty.is_file() {
                layout::plain_directory(&file.path(), ty)?;
                dirs.push(file.path());
            }
        }
    }
    for (relative, text) in files {
        let path = root.join(relative);
        if Revision::bounded(&path, text.len())?.text != *text {
            return Err(Problem::input(&path, "staged content changed"));
        }
    }
    Ok(())
}

fn entries(files: &Tree) -> Result<BTreeMap<String, PathBuf>> {
    let mut unique = BTreeMap::new();
    for path in files.keys() {
        let mut relative = PathBuf::new();
        for part in path.components() {
            let Component::Normal(name) = part else {
                return Err(Problem::input(path, "invalid package path"));
            };
            let Some(name) = name.to_str().filter(|s| names::portable_filename(s)) else {
                return Err(Problem::input(path, "non-portable package entry"));
            };
            relative.push(name);
            let key = names::collision_key(&relative.to_string_lossy());
            if let Some(previous) = unique.insert(key, relative.clone())
                && previous != relative
            {
                return Err(Problem::input(path, "package entries differ only in case"));
            }
        }
        if relative.as_os_str().is_empty() || relative != *path {
            return Err(Problem::input(path, "invalid package path"));
        }
    }
    Ok(unique)
}

pub(super) fn verify_batch(root: &Path, files: &Tree, batch: &Installed<'_>) -> Result<()> {
    verify_contents(root, files, &entries(files)?, Some(batch))
}

pub(super) fn install(
    destination: &Path,
    files: &Tree,
    inputs: Option<&Inputs>,
    validate: impl Fn() -> Result<()>,
    check: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    paths::check_parents(destination)?;
    vacant(destination)?;
    layout::check_destination(destination)?;
    output::check_filename(destination)?;
    let parent = paths::directory(destination.parent().unwrap());
    if layout::source_directory(
        &parent
            .canonicalize()
            .map_err(|e| Problem::input(parent, e))?,
    ) {
        return Err(Problem::input(
            destination,
            "cannot install packages inside a source tree",
        ));
    }
    let unique = entries(files)?;
    let stage = Staging::new(parent)?;
    let (root, directory) = stage.tree(files)?;
    check(&root)?;
    let guards = Guards::acquire(
        [stage.parent()],
        inputs.into_iter().flat_map(Inputs::directories),
    )?;
    validate()?;
    verify_contents(&root, files, &unique, None)?;
    paths::check_parents(destination)?;
    layout::check_destination(destination)?;
    vacant(destination)?;
    stage
        .guard(&guards)?
        .publish_tree(&root, &directory, destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_well_formed_metadata_for_a_planned_entry_is_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let files = Tree::from([("first.panda".into(), "test".into())]);
        let entries = BTreeMap::from([("first.panda".into(), "first.panda".into())]);
        fs::write(root.join("first.panda"), "test").unwrap();
        let mut sidecar = vec![0, 5, 0x16, 7, 0, 2, 0, 0];
        sidecar.resize(24, 0);
        sidecar.extend_from_slice(&1u16.to_be_bytes());
        for field in [9u32, 38, 32] {
            sidecar.extend_from_slice(&field.to_be_bytes());
        }
        sidecar.resize(70, 0);
        let path = root.join("._first.panda");
        fs::write(&path, &sidecar).unwrap();
        verify_contents(root, &files, &entries, None).unwrap();
        let wrong_case = BTreeMap::from([("first.panda".into(), "FIRST.panda".into())]);
        assert!(!paired_metadata(root, &path, &wrong_case).unwrap());
        fs::write(&path, &sidecar[..69]).unwrap();
        assert!(verify_contents(root, &files, &entries, None).is_err());
        fs::write(&path, &sidecar).unwrap();
        fs::write(root.join("._other.panda"), &sidecar).unwrap();
        assert!(verify_contents(root, &files, &entries, None).is_err());
    }

    #[test]
    fn only_a_verified_complete_tree_can_occupy_the_new_slot() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("copy");
        let files = Tree::from([("src/main.panda".into(), "fn main()\n  ()\n".into())]);
        for change in ["replace", "remove", "extra", "conflict"] {
            let result = install(
                &destination,
                &files,
                None,
                || Ok(()),
                |staged| {
                    assert!(!destination.exists());
                    let file = staged.join("src/main.panda");
                    match change {
                        "replace" => fs::write(file, "different").unwrap(),
                        "remove" => fs::remove_file(file).unwrap(),
                        "extra" => fs::write(staged.join("unrelated"), "extra").unwrap(),
                        _ => fs::create_dir(&destination).unwrap(),
                    }
                    Ok(())
                },
            );
            assert!(result.is_err(), "{change}");
            if change == "conflict" {
                fs::remove_dir(&destination).unwrap();
            }
            assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
        }
        install(&destination, &files, None, || Ok(()), |_| Ok(())).unwrap();
        assert!(destination.join("src/main.panda").is_file());
    }
}
