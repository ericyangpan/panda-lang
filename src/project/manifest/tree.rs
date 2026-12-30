//! Stage and check an entire package before a no-clobber directory move.
use super::{Inputs, Problem, Result, Revision, names};
use crate::project::{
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

fn verify_contents(root: &Path, files: &Tree, entries: usize) -> Result<()> {
    let mut dirs = vec![root.to_owned()];
    let mut found = 0;
    while let Some(dir) = dirs.pop() {
        let fail = |e| Problem::input(&dir, e);
        for file in fs::read_dir(&dir).map_err(fail)? {
            let file = file.map_err(fail)?;
            found += 1;
            if found > entries {
                return Err(Problem::input(root, "unexpected staged package entry"));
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
    let stage = Staging::new(parent)?;
    let (root, directory) = stage.tree(files)?;
    check(&root)?;
    let guards = Guards::acquire(
        [stage.parent()],
        inputs.into_iter().flat_map(Inputs::directories),
    )?;
    validate()?;
    verify_contents(&root, files, unique.len())?;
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
    fn only_a_verified_complete_tree_can_occupy_the_new_slot() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("copy");
        let files = Tree::from([("src/main.pnd".into(), "fn main()\n  ()\n".into())]);
        for change in ["replace", "remove", "extra", "conflict"] {
            let result = install(
                &destination,
                &files,
                None,
                || Ok(()),
                |staged| {
                    assert!(!destination.exists());
                    let file = staged.join("src/main.pnd");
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
        assert!(destination.join("src/main.pnd").is_file());
    }
}
