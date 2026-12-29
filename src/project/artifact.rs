//! Default destinations separate package and standalone producers, then
//! separate binary formats even on hosts with no executable suffix.
use super::{Output, Problem, Project, Result, names, paths};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) const ROOT: &str = "target";
const SINGLE: &str = "standalone";
const WASM: &str = "wasm";
const NATIVE: &str = "native";

pub enum Artifact<'a> {
    Package(&'a Project),
    Standalone(&'a Path),
}

impl Artifact<'_> {
    pub fn output(self, requested: Option<PathBuf>, native: bool) -> Result<Output> {
        let path = if let Some(path) = requested {
            path
        } else {
            let (root, mut name) = match self {
                Self::Package(project) => (project.directory(), project.app_name().into()),
                Self::Standalone(source) => (
                    source.parent().unwrap_or(Path::new(".")),
                    source
                        .file_stem()
                        .ok_or_else(|| Problem::input(source, "expected a source file"))?
                        .to_owned(),
                ),
            };
            let mut dir = build_directory(root)?;
            if matches!(self, Self::Standalone(_)) {
                dir = child(&dir, SINGLE)?;
            }
            let (kind, suffix) = if native {
                (NATIVE, std::env::consts::EXE_SUFFIX)
            } else {
                (WASM, ".wasm")
            };
            name.push(suffix);
            child(&dir, kind)?.join(name)
        };
        match self {
            Self::Package(project) => project.output(&path),
            Self::Standalone(source) => Output::standalone(source, &path),
        }
    }
}

pub fn build_directory(root: &Path) -> Result<PathBuf> {
    paths::check_directory(root)?;
    child(root, ROOT)
}

fn child(root: &Path, name: &str) -> Result<PathBuf> {
    let dir = root.join(name);
    if !is_directory(&dir)? {
        match fs::create_dir(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(Problem::input(&dir, e)),
        }
    }
    if !is_directory(&dir)? {
        return Err(Problem::input(&dir, "missing build directory"));
    }
    Ok(dir)
}

pub(super) fn is_directory(path: &Path) -> Result<bool> {
    match paths::entry(path)? {
        None => Ok(false),
        Some(kind) if kind.is_dir() => Ok(true),
        Some(_) => Err(Problem::input(path, "expected a real build directory")),
    }
}

// Resolve a slot relative to its physical parent, including explicit paths
// with '..' or a symlink to the package itself. An unrelated user's directory
// with the same name does not acquire Panda's build-directory policy.
pub(super) fn slot(path: &Path, standalone: Option<&Path>) -> Result<Option<&'static str>> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };
    let key = names::collision_key(name);
    let Some(slot) = [ROOT, SINGLE, WASM, NATIVE].into_iter().find(|s| *s == key) else {
        return Ok(None);
    };
    let parent = paths::directory(path.parent().unwrap());
    let parent = parent
        .canonicalize()
        .map_err(|e| Problem::input(parent, e))?;
    let base = match slot {
        ROOT => parent.as_path(),
        _ => {
            let mut dir = parent.as_path();
            if slot != SINGLE && dir.ends_with(SINGLE) {
                dir = dir.parent().unwrap();
            }
            if !dir.ends_with(ROOT) {
                return Ok(None);
            }
            dir.parent().unwrap()
        }
    };
    let local = match standalone {
        Some(root) => same_file::is_same_file(base, root).map_err(|e| Problem::input(root, e))?,
        None => false,
    };
    Ok((local || super::has_manifest(base)).then_some(slot))
}
