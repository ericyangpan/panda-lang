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

fn spelling_error(path: &Path, actual: &OsStr) -> Problem {
    Problem::input(
        path,
        format!(
            "filename conflicts with '{}' on disk, use the exact spelling",
            actual.to_string_lossy()
        ),
    )
}

// Some macOS drivers return decomposed names even when the caller created a
// composed spelling. APFS preserves spelling, so it must keep the exact check.
pub(super) fn decomposes(dir: &Path) -> bool {
    #[cfg(target_os = "macos")]
    if let Ok(info) = rustix::fs::statfs(dir) {
        let bytes = info.f_fstypename.map(|c| c as u8);
        return matches!(
            bytes.split(|&c| c == 0).next(),
            Some(b"hfs" | b"exfat" | b"msdos")
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = dir;
    false
}

fn spelling_matches(parent: &Path, requested: &OsStr, actual: &OsStr) -> bool {
    requested == actual
        || (decomposes(parent)
            && requested
                .to_str()
                .zip(actual.to_str())
                .is_some_and(|(name, stored)| names::decomposed_spelling(name, stored)))
}

#[cfg(test)]
thread_local! {
    pub(super) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Index only requested names, then scan each parent once per validation pass.
// Exact and folded matches are deliberately checked on every filesystem.
fn scan<'a>(
    parent: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<impl Iterator<Item = (&'a Path, bool)>> {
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
                return Err(spelling_error(path, &actual));
            }
            *found = true;
        }
    }
    Ok(wanted.into_values().map(|(path, _, found)| (path, found)))
}

// A parallel build can create a directory or lockfile between read_dir
// and symlink_metadata. A layout check can repeat the spelling check once.
// Never use this retry to select a file for replacement.
#[derive(Clone, Copy)]
enum Intent {
    InspectLayout,
    Exact,
}

fn observed(path: &Path, found: bool, intent: Intent) -> Result<Option<fs::FileType>> {
    match path.symlink_metadata() {
        Ok(meta) if found => Ok(Some(meta.file_type())),
        Err(e) if !found && e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Problem::input(path, e)),
        Ok(_) if matches!(intent, Intent::InspectLayout) && exact_entry(path)? => path
            .symlink_metadata()
            .map(|meta| Some(meta.file_type()))
            .map_err(|e| Problem::input(path, e)),
        Ok(_) => Err(Problem::input(path, "expected the exact filename on disk")),
    }
}

// Share one spelling scan for a fixed set of siblings. Metadata and the
// retry rule are checked when the caller inspects each slot.
pub(super) struct Siblings<'a>(BTreeMap<&'a Path, bool>);

impl<'a> Siblings<'a> {
    pub fn inspect(parent: &Path, paths: impl IntoIterator<Item = &'a Path>) -> Result<Self> {
        Ok(Self(scan(parent, paths)?.collect()))
    }

    pub fn layout(&self, path: &Path) -> Result<Option<fs::FileType>> {
        observed(path, self.0[path], Intent::InspectLayout)
    }

    pub fn entry(&self, path: &Path) -> Result<Option<fs::FileType>> {
        observed(path, self.0[path], Intent::Exact)
    }
}

fn exact_entry(path: &Path) -> Result<bool> {
    let parent = path.parent().unwrap_or(Path::new("."));
    Ok(scan(parent, [path])?.any(|(_, exact)| exact))
}

pub(super) fn entry(path: &Path) -> Result<Option<fs::FileType>> {
    observed(path, exact_entry(path)?, Intent::Exact)
}

pub(super) fn layout_entry(path: &Path) -> Result<Option<fs::FileType>> {
    observed(path, exact_entry(path)?, Intent::InspectLayout)
}

pub(super) fn check_batch<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<()> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for path in paths {
        groups.entry(path.parent().unwrap()).or_default().push(path);
    }
    for (parent, paths) in groups {
        for (path, found) in scan(parent, paths)? {
            observed(path, found, Intent::Exact)?;
        }
    }
    Ok(())
}

pub(super) fn required(path: &Path) -> Result<fs::FileType> {
    entry(path)?.ok_or_else(|| Problem::input(path, "missing directory entry"))
}

// Only names persisted in manifests are subject to portable filename rules.
// Do not simplify '..' lexically: first check the directory it traverses.
fn walk(
    root: &Path,
    relative: &Path,
    portable: bool,
    mut lookup: impl FnMut(&Path) -> Result<fs::FileType>,
) -> Result<PathBuf> {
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
            super::layout::check_component(&path, lookup(&path)?)?;
        } else {
            path.push(component);
        }
    }
    Ok(path)
}

pub(super) fn check_directory(path: &Path) -> Result<()> {
    walk(Path::new(""), path, false, required).map(|_| ())
}

pub(super) fn check_parents(path: &Path) -> Result<()> {
    check_directory(path.parent().unwrap_or(Path::new("")))
}

pub(super) fn dependency(root: &Path, relative: &str) -> Result<PathBuf> {
    dependency_with(root, relative, required)
}

fn dependency_with(
    root: &Path,
    relative: &str,
    lookup: impl FnMut(&Path) -> Result<fs::FileType>,
) -> Result<PathBuf> {
    if relative.is_empty() || relative.starts_with('/') || relative.contains(['\\', ':']) {
        return Err(Problem::input(
            &root.join(names::MANIFEST),
            "expected a relative path using '/' without a drive prefix",
        ));
    }
    walk(root, Path::new(relative), true, lookup)
}

// Only dependency discovery within a single read pass may share directory
// spellings. Never reuse them for publication or the next revision check.
// Keep actual names for diagnostics. A second folded match is ambiguous.
type Spellings = HashMap<OsString, (OsString, bool)>;

#[derive(Default)]
pub(super) struct DependencyPaths {
    by_parent: HashMap<PathBuf, Spellings>,
    entries: usize,
}

impl DependencyPaths {
    pub fn resolve(&mut self, root: &Path, relative: &str) -> Result<PathBuf> {
        dependency_with(root, relative, |path| self.lookup(path))
    }

    fn lookup(&mut self, path: &Path) -> Result<fs::FileType> {
        // Avoid unbounded indexes for large unrelated parent directories.
        const LIMIT: usize = 16_384;
        let parent = directory(path.parent().unwrap());
        let fail = |e| Problem::input(parent, e);
        let physical = parent.canonicalize().map_err(fail)?;
        let names = match self.by_parent.entry(physical) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                if self.entries >= LIMIT {
                    return required(path);
                }
                let mut names = Spellings::new();
                #[cfg(test)]
                SCANS.set(SCANS.get() + 1);
                for file in fs::read_dir(parent).map_err(fail)? {
                    self.entries += 1;
                    if self.entries > LIMIT {
                        return required(path);
                    }
                    let actual = file.map_err(fail)?.file_name();
                    names
                        .entry(key(&actual))
                        .and_modify(|(_, conflict)| *conflict = true)
                        .or_insert((actual, false));
                }
                e.insert(names)
            }
        };
        let name = path.file_name().unwrap();
        let found = names.get(&key(name));
        if let Some((actual, conflict)) = found
            && (*conflict || !spelling_matches(parent, name, actual))
        {
            return Err(spelling_error(path, actual));
        }
        observed(path, found.is_some(), Intent::Exact)?
            .ok_or_else(|| Problem::input(path, "missing directory entry"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependencies_share_spelling_scans_only_within_one_resolution() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for name in ["left", "right", "library"] {
            fs::create_dir(dir.join(name)).unwrap();
        }
        let mut lookup = DependencyPaths::default();
        SCANS.set(0);
        for from in ["left", "right"] {
            lookup.resolve(&dir.join(from), "../library").unwrap();
        }
        assert_eq!(SCANS.get(), 1);
        assert!(lookup.resolve(dir, "LIBRARY").is_err());
        assert!(lookup.resolve(dir, "missing/../library").is_err());
        fs::remove_dir(dir.join("library")).unwrap();
        assert!(lookup.resolve(dir, "library").is_err());
        fs::create_dir(dir.join("LIBRARY")).unwrap();
        let mut fresh = DependencyPaths::default();
        fresh.resolve(dir, "LIBRARY").unwrap();
        assert!(fresh.resolve(dir, "library").is_err());
        if fs::create_dir(dir.join("library")).is_ok() {
            let mut fresh = DependencyPaths::default();
            assert!(fresh.resolve(dir, "library").is_err());
            assert!(fresh.resolve(dir, "LIBRARY").is_err());
            fresh.resolve(dir, "right").unwrap();
        }
    }

    #[test]
    fn only_layout_checks_accept_exact_entries_created_during_a_scan() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let file = root.path().join(names::LOCKFILE);
        let before: BTreeMap<_, _> = scan(root.path(), [target.as_path(), file.as_path()])
            .unwrap()
            .collect();
        fs::create_dir(&target).unwrap();
        fs::write(&file, "other build").unwrap();
        assert!(
            observed(&target, before[target.as_path()], Intent::InspectLayout)
                .unwrap()
                .unwrap()
                .is_dir()
        );
        assert!(
            observed(&file, before[file.as_path()], Intent::InspectLayout)
                .unwrap()
                .unwrap()
                .is_file()
        );
        assert!(observed(&file, before[file.as_path()], Intent::Exact).is_err());
        let alias = root.path().join("TARGET");
        if alias.exists() {
            assert!(observed(&alias, false, Intent::InspectLayout).is_err());
        } else {
            fs::create_dir(alias).unwrap();
            assert!(observed(&target, false, Intent::InspectLayout).is_err());
        }
    }
}
