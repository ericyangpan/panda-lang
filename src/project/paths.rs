//! Resolve spelling before canonicalization. A successful OS lookup alone
//! cannot distinguish exact names from case aliases or Windows short names.
use super::{Problem, Result, names};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    fs, io,
    path::{Component, Path, PathBuf},
};

pub(super) fn directory(path: &Path) -> &Path {
    if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    }
}

fn key(name: &OsStr) -> OsString {
    name.to_str()
        .map_or_else(|| name.to_owned(), |s| names::collision_key(s).into())
}

#[cfg(test)]
thread_local! {
    pub(super) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Index only requested names, then scan each parent once per validation pass.
// Exact and folded matches are deliberately checked on every filesystem.
fn inspect<'a>(
    parent: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<BTreeMap<&'a Path, Option<fs::FileType>>> {
    let parent = directory(parent);
    let mut wanted = HashMap::new();
    for path in paths {
        let name = path
            .file_name()
            .ok_or_else(|| Problem::input(path, "expected a filename"))?;
        if wanted.insert(key(name), (path, name, false)).is_some() {
            return Err(Problem::input(
                path,
                "conflicting destinations in file batch",
            ));
        }
    }
    #[cfg(test)]
    SCANS.set(SCANS.get() + 1);
    for item in fs::read_dir(parent).map_err(|e| Problem::input(parent, e))? {
        let actual = item.map_err(|e| Problem::input(parent, e))?.file_name();
        if let Some((path, name, exact)) = wanted.get_mut(&key(&actual)) {
            if actual != *name {
                return Err(Problem::input(
                    path,
                    format!(
                        "filename conflicts with '{}' on disk, use the exact spelling",
                        actual.to_string_lossy()
                    ),
                ));
            }
            *exact = true;
        }
    }
    let mut entries = BTreeMap::new();
    for (_, (path, _, exact)) in wanted {
        let kind = match path.symlink_metadata() {
            Ok(meta) if exact => Some(meta.file_type()),
            Err(e) if !exact && e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(Problem::input(path, e)),
            Ok(_) => return Err(Problem::input(path, "expected the exact filename on disk")),
        };
        entries.insert(path, kind);
    }
    Ok(entries)
}

pub(super) fn entry(path: &Path) -> Result<Option<fs::FileType>> {
    Ok(inspect(path.parent().unwrap_or(Path::new(".")), [path])?[path])
}

pub(super) fn check_batch<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<()> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for path in paths {
        groups.entry(path.parent().unwrap()).or_default().push(path);
    }
    for (parent, paths) in groups {
        inspect(parent, paths)?;
    }
    Ok(())
}

pub(super) fn required(path: &Path) -> Result<fs::FileType> {
    entry(path)?.ok_or_else(|| Problem::input(path, "missing directory entry"))
}

// Only names persisted in manifests are subject to portable filename rules.
// Do not simplify '..' lexically: first check the directory it traverses.
fn walk(root: &Path, relative: &Path, portable: bool) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in relative.components() {
        if let Component::Normal(part) = component {
            if portable && !part.to_str().is_some_and(names::portable_filename) {
                return Err(Problem::input(
                    &path.join(part),
                    "expected a portable dependency directory name of at most 255 UTF-8 bytes",
                ));
            }
            path.push(part);
            let kind = required(&path)?;
            if !(kind.is_dir() || kind.is_symlink() && path.is_dir()) {
                return Err(Problem::input(&path, "expected a directory"));
            }
        } else {
            path.push(component);
        }
    }
    Ok(path)
}

pub(super) fn check_directory(path: &Path) -> Result<()> {
    walk(Path::new(""), path, false).map(|_| ())
}

pub(super) fn check_parents(path: &Path) -> Result<()> {
    check_directory(path.parent().unwrap_or(Path::new("")))
}

pub(super) fn dependency(root: &Path, relative: &str) -> Result<PathBuf> {
    if relative.is_empty() || relative.starts_with('/') || relative.contains(['\\', ':']) {
        return Err(Problem::input(
            &root.join("Panda.toml"),
            "expected a relative path using '/' without a drive prefix",
        ));
    }
    walk(root, Path::new(relative), true)
}

pub(super) fn check_build_directory(root: &Path) -> Result<()> {
    let target = root.join("target");
    if entry(&target)?.is_some_and(|ty| !ty.is_dir()) {
        return Err(Problem::input(&target, "expected a build directory"));
    }
    Ok(())
}

pub(super) fn check_layout(root: &Path) -> Result<()> {
    for file in names::PROJECT_FILES {
        let path = root.join(file);
        if entry(&path)?.is_some_and(|ty| !ty.is_file()) {
            return Err(Problem::input(&path, "expected a regular file"));
        }
    }
    let src = root.join("src");
    if entry(&src)?.is_some_and(|ty| !ty.is_dir()) {
        return Err(Problem::input(&src, "expected a source directory"));
    }
    check_build_directory(root)
}
