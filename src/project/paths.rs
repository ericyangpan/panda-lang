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

// Some macOS drivers return decomposed names even when the caller created a
// composed spelling. APFS preserves spelling, so it must keep the exact check.
fn spelling_matches(parent: &Path, requested: &OsStr, actual: &OsStr) -> bool {
    if requested == actual {
        return true;
    }
    #[cfg(target_os = "macos")]
    if let (Some(name), Some(stored)) = (requested.to_str(), actual.to_str())
        && names::decomposed_spelling(name, stored)
        && let Ok(info) = rustix::fs::statfs(parent)
    {
        let bytes = info.f_fstypename.map(|c| c as u8);
        return matches!(
            bytes.split(|&c| c == 0).next(),
            Some(b"hfs" | b"exfat" | b"msdos")
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = parent;
    false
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
        if let Some((path, name, found)) = wanted.get_mut(&key(&actual)) {
            if *found || !spelling_matches(parent, name, &actual) {
                return Err(Problem::input(
                    path,
                    format!(
                        "filename conflicts with '{}' on disk, use the exact spelling",
                        actual.to_string_lossy()
                    ),
                ));
            }
            *found = true;
        }
    }
    let mut entries = BTreeMap::new();
    for (_, (path, _, found)) in wanted {
        let kind = match path.symlink_metadata() {
            Ok(meta) if found => Some(meta.file_type()),
            Err(e) if !found && e.kind() == io::ErrorKind::NotFound => None,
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
            super::layout::check_component(&path, required(&path)?)?;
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
            &root.join(names::MANIFEST),
            "expected a relative path using '/' without a drive prefix",
        ));
    }
    walk(root, Path::new(relative), true)
}
