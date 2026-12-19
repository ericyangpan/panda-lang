//! Local packages, reproducible resolution and multi-file source locations.
mod files;
mod manifest;

use crate::Diagnostic;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub use manifest::{Lock, create, edit_dependency};

/// Both presentations of an error refer to the same source snapshot.
#[derive(Debug)]
pub struct Problem {
    pub rendered: String,
    pub diagnostic: Value,
}

impl Problem {
    pub fn input(path: &Path, message: impl std::fmt::Display) -> Self {
        let error = Diagnostic::input(0, message.to_string());
        Self {
            rendered: format!("{}: {message}", path.display()),
            diagnostic: error.json(&path.to_string_lossy()),
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.rendered)
    }
}

impl std::error::Error for Problem {}
pub type Result<T> = std::result::Result<T, Problem>;

pub fn report(problem: Option<&Problem>) -> Value {
    let diagnostics: Vec<_> = problem.map(|p| &p.diagnostic).into_iter().collect();
    json!({"version":1, "ok":problem.is_none(), "diagnostics":diagnostics})
}

#[derive(Debug)]
struct Source {
    path: PathBuf,
    package: String,
    module: String,
    text: String,
    base: usize,
}

#[derive(Debug)]
pub struct Project {
    root: PathBuf,
    name: String,
    packages: BTreeMap<String, manifest::Package>,
    sources: Vec<Source>,
}

impl Project {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn directory(&self) -> &Path {
        &self.root
    }

    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.sources.iter().map(|s| s.path.as_path())
    }

    /// Project builds must preserve every source, manifest and lockfile,
    /// including aliases reached through another parent directory.
    pub fn validate_output(&self, output: &Path) -> Result<()> {
        let Some(filename) = output.file_name() else {
            return Err(Problem::input(output, "invalid output path"));
        };
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let dest = parent
            .canonicalize()
            .map_err(|e| Problem::input(parent, e))?
            .join(filename);
        let resolved = output.canonicalize().unwrap_or(dest);
        for p in self.packages.values() {
            if [p.dir.join("Panda.toml"), p.dir.join("Panda.lock")].contains(&resolved)
                || resolved.parent() == Some(p.dir.join("src").as_path())
                    && resolved.extension().is_some_and(|s| s == "panda")
            {
                return Err(Problem::input(
                    output,
                    "output must be distinct from project inputs",
                ));
            }
        }
        Ok(())
    }
}
