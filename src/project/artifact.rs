//! The same build tree defines default paths, reserved slots and layout checks.
use super::{Output, Problem, Project, Result, install::CreatedDirectories, layout, paths};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub(super) struct Directory {
    name: &'static str,
    children: &'static [Directory],
}

const WASM: Directory = Directory {
    name: "wasm",
    children: &[],
};
const NATIVE: Directory = Directory {
    name: "native",
    children: &[],
};
const SINGLE: Directory = Directory {
    name: "standalone",
    children: &[WASM, NATIVE],
};
pub(super) const ROOT: Directory = Directory {
    name: "target",
    children: &[SINGLE, WASM, NATIVE],
};

pub(super) fn gitignore() -> String {
    format!("/{}/\n**/{}/{}/\n", ROOT.name, ROOT.name, SINGLE.name)
}

impl Directory {
    pub fn check_tree(self, parent: &Path) -> Result<()> {
        let path = parent.join(self.name);
        if layout::real_directory(&path)? {
            for child in self.children {
                child.check_tree(&path)?;
            }
        }
        Ok(())
    }

    // Match against the physical parent so aliases and '..' identify the same slot.
    pub fn slot(self, parent: &Path, key: &str) -> Result<Option<&'static str>> {
        if self.name == key && layout::build_root(parent)? {
            return Ok(Some(self.name));
        }
        let Some(root) = parent.ancestors().find(|dir| dir.ends_with(self.name)) else {
            return Ok(None);
        };
        let mut node = self;
        for part in parent.strip_prefix(root).unwrap().iter() {
            let Some(child) = node.children.iter().find(|child| child.name == part) else {
                return Ok(None);
            };
            node = *child;
        }
        if let Some(child) = node.children.iter().find(|child| child.name == key)
            && let Some(base) = root.parent()
            && layout::build_root(base)?
        {
            return Ok(Some(child.name));
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
pub enum Artifact<'a> {
    Package(&'a Project),
    Standalone(&'a Path),
}

impl Artifact<'_> {
    fn default_path(&self, native: bool) -> Result<(&Path, PathBuf)> {
        let (root, mut name) = match self {
            Self::Package(project) => (project.directory(), project.app_name().into()),
            Self::Standalone(source) => (
                paths::directory(source.parent().unwrap_or(Path::new("."))),
                source
                    .file_stem()
                    .ok_or_else(|| Problem::input(source, "expected a source file"))?
                    .to_owned(),
            ),
        };
        let (kind, suffix) = if native {
            (NATIVE, std::env::consts::EXE_SUFFIX)
        } else {
            (WASM, ".wasm")
        };
        name.push(suffix);
        let mut dir = root.join(ROOT.name);
        if matches!(self, Self::Standalone(_)) {
            dir.push(SINGLE.name);
        }
        dir.push(kind.name);
        Ok((root, dir.join(name)))
    }

    /// Capture the output and lock revisions before starting generation.
    pub fn plan(
        self,
        requested: Option<PathBuf>,
        native: bool,
        policy: super::Lock,
    ) -> Result<Output> {
        let output = self.output(requested, native)?;
        match self {
            Self::Package(project) => Ok(output.with_lock(project.plan_lock(policy)?)),
            Self::Standalone(_) => Ok(output),
        }
    }

    // Planning can run before compilation: it only observes the filesystem.
    pub fn output(self, requested: Option<PathBuf>, native: bool) -> Result<Output> {
        let source = match self {
            Self::Package(_) => None,
            Self::Standalone(source) => Some(super::resolve_source_path(source)?),
        };
        let path = match requested {
            Some(path) => path,
            None => {
                let (root, path) = self.default_path(native)?;
                super::output::check_filename(&path)?;
                let parent = path.parent().unwrap();
                let anchor = existing_prefix(root, parent)?;
                if anchor != parent {
                    return Output::missing(path, anchor);
                }
                path
            }
        };
        match self {
            Self::Package(project) => project.output(&path),
            Self::Standalone(_) => Output::prepare(&path, source),
        }
    }
}

// Return the deepest existing directory. A missing suffix implies an absent
// output, even if another build creates it before publication.
fn existing_prefix(root: &Path, dir: &Path) -> Result<PathBuf> {
    paths::check_directory(root)?;
    ROOT.check_tree(root)?;
    let mut existing = root.to_owned();
    for part in dir.strip_prefix(root).unwrap().iter() {
        let path = existing.join(part);
        if !layout::real_directory(&path)? {
            break;
        }
        existing = path;
    }
    Ok(existing)
}

pub(super) fn create_below(anchor: &Path, dir: &Path) -> Result<CreatedDirectories> {
    let mut created = CreatedDirectories::default();
    let mut path = anchor.to_owned();
    for part in dir.strip_prefix(anchor).unwrap().iter() {
        path.push(part);
        if !layout::real_directory(&path)? {
            // A parallel build may have created a shared prefix.
            match created.create(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(Problem::input(&path, e)),
            }
            if !layout::real_directory(&path)? {
                return Err(Problem::input(&path, "missing build directory"));
            }
        }
    }
    Ok(created)
}

pub fn build_directory(root: &Path) -> Result<PathBuf> {
    let dir = root.join(ROOT.name);
    let anchor = existing_prefix(root, &dir)?;
    create_below(&anchor, &dir)?.keep();
    Ok(dir)
}
