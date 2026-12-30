//! Publish a complete text tree, with no checkout, overwrite or recursive deletion.
use super::{Batch, Change, Inputs, Problem, Result, names};
use crate::project::{install::CreatedDirectories, layout, output, paths};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

pub(super) type Tree = BTreeMap<PathBuf, String>;

pub(super) fn install(
    destination: &Path,
    files: &Tree,
    inputs: Option<&Inputs>,
    validate: impl Fn() -> Result<()>,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    paths::check_parents(destination)?;
    paths::entry(destination)?;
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
    let mut directories = BTreeSet::from([destination.to_owned()]);
    let mut paths = Vec::with_capacity(files.len());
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
        let output = destination.join(path);
        directories.extend(
            path.ancestors()
                .skip(1)
                .map(|prefix| destination.join(prefix)),
        );
        paths.push(output);
    }
    let mut dirs = CreatedDirectories::default();
    for directory in directories {
        dirs.create(&directory)
            .map_err(|e| Problem::input(&directory, e))?;
    }
    let changes: Vec<_> = paths
        .iter()
        .zip(files.values())
        .map(|(path, text)| Change {
            path,
            original: None,
            text,
        })
        .collect();
    let verify = || {
        paths::check_directory(destination)?;
        dirs.verify()?;
        validate()
    };
    let pending = Batch {
        changes: &changes,
        inputs,
    }
    .install(verify)?;
    check()?;
    verify()?;
    pending.keep();
    dirs.keep();
    Ok(())
}
