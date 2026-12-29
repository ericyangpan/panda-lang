//! Resolve spelling before canonicalization. A successful OS lookup alone
//! cannot distinguish exact names from case aliases or Windows short names.
use super::{Problem, Result, names};
use std::{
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

/// Both creation and replacement require a unique portable spelling. Check
/// siblings even when the requested path is absent on a case-sensitive host.
pub(super) fn entry(path: &Path) -> Result<Option<fs::FileType>> {
    let name = path
        .file_name()
        .ok_or_else(|| Problem::input(path, "expected a filename"))?;
    let parent = directory(path.parent().unwrap());
    let key = name.to_str().map(names::collision_key);
    let mut exact = false;
    for item in fs::read_dir(parent).map_err(|e| Problem::input(parent, e))? {
        let actual = item.map_err(|e| Problem::input(parent, e))?.file_name();
        if actual == name {
            exact = true;
        } else if let (Some(key), Some(other)) = (&key, actual.to_str())
            && *key == names::collision_key(other)
        {
            return Err(Problem::input(
                path,
                format!("filename conflicts with '{other}' on disk, use the exact spelling"),
            ));
        }
    }
    match path.symlink_metadata() {
        Ok(meta) if exact => Ok(Some(meta.file_type())),
        Err(e) if !exact && e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Problem::input(path, e)),
        Ok(_) => Err(Problem::input(path, "expected the exact filename on disk")),
    }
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
