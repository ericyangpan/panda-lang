//! Local packages, reproducible resolution and multi-file source locations.
mod edit;
pub use edit::{Edit, EditMode, edit, edit_json};
mod files;
mod index;
mod link;
mod lint;
pub use lint::lint;
mod query;
pub use query::{Answer, Query};
mod manifest;
mod names;
mod paths;
use names::{has_source_extension, reserved_output};
mod test;
mod verify;
pub use test::Test;
pub use verify::verify;

use crate::{Diagnostic, Span, ir};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub use manifest::{Lock, create, edit_dependency, init, init_with_name};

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

/// A malformed or aliased manifest still identifies a project. Let opening
/// the project explain the invalid entry instead of reporting missing CLI input.
pub fn has_manifest(root: &Path) -> bool {
    !matches!(paths::entry(&root.join("Panda.toml")), Ok(None))
}

/// Validate the reserved spelling before creating or reusing the build directory.
pub fn build_directory(root: &Path) -> Result<PathBuf> {
    paths::check_directory(root)?;
    paths::check_build_directory(root)?;
    let dir = root.join("target");
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(Problem::input(&dir, e)),
    }
    if !dir
        .symlink_metadata()
        .map_err(|e| Problem::input(&dir, e))?
        .is_dir()
    {
        return Err(Problem::input(&dir, "expected a build directory"));
    }
    Ok(dir)
}

/// Keep build artifacts and generated documentation out of Panda input paths,
/// even for standalone builds that have no package graph.
pub fn validate_output_path(output: &Path) -> Result<()> {
    if !output
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(names::portable_filename)
    {
        return Err(Problem::input(
            output,
            "expected a portable output filename",
        ));
    }
    // Check existing destinations using their on-disk spelling as well.
    let resolved = match output.canonicalize() {
        Ok(path) => Some(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
                parent
                    .canonicalize()
                    .map_err(|e| Problem::input(parent, e))?;
            }
            None
        }
        Err(e) => return Err(Problem::input(output, e)),
    };
    if reserved_output(output) || resolved.as_deref().is_some_and(reserved_output) {
        return Err(Problem::input(
            output,
            "output must be distinct from .pnd sources, Panda.toml and Panda.lock",
        ));
    }
    if resolved.is_some() {
        paths::required(output)?;
        let parent = output.parent().unwrap();
        protect_inputs(output, names::PROJECT_FILES.map(|name| parent.join(name)))?;
    }
    Ok(())
}

fn protect_inputs(output: &Path, inputs: impl IntoIterator<Item = PathBuf>) -> Result<()> {
    use same_file::Handle;
    if !output.is_file() {
        return Ok(());
    }
    let dest = Handle::from_path(output).map_err(|e| Problem::input(output, e))?;
    for path in inputs {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => (),
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Problem::input(&path, e)),
        }
        if Handle::from_path(&path).map_err(|e| Problem::input(&path, e))? == dest {
            return Err(Problem::input(
                output,
                format!("output must be distinct from '{}'", path.display()),
            ));
        }
    }
    Ok(())
}

fn require_source_path(path: &Path) -> Result<&Path> {
    let invalid = || Problem::input(path, "expected a source file with the .pnd extension");
    if !has_source_extension(path) {
        return Err(invalid());
    }
    // A case-insensitive filesystem can resolve a lowercase argument to a
    // file that project discovery would skip. Keep the original path for
    // diagnostics and for the editor's symlink checks.
    let resolved = path.canonicalize().map_err(|e| Problem::input(path, e))?;
    if !has_source_extension(&resolved) {
        return Err(invalid());
    }
    paths::check_parents(path)?;
    paths::required(path)?;
    for file in [path, resolved.as_path()] {
        if !file
            .file_stem()
            .and_then(|n| n.to_str())
            .is_some_and(|stem| stem.is_ascii() && names::artifact_stem(stem))
        {
            return Err(Problem::input(
                path,
                "expected a portable ASCII source filename with a stem of at most 250 bytes distinct from .pnd sources, Panda.toml and Panda.lock",
            ));
        }
    }
    Ok(path)
}

/// Read a standalone source for analysis. Project sources and edits use the
/// stricter regular-file checks in files::required.
pub fn read_source(input: &Path) -> Result<String> {
    read_utf8(require_source_path(input)?)
}

fn read_utf8(input: &Path) -> Result<String> {
    let bytes = std::fs::read(input).map_err(|e| Problem::input(input, e))?;
    String::from_utf8(bytes).map_err(|e| {
        let error = Diagnostic::input(e.utf8_error().valid_up_to(), "expected UTF-8 source");
        Problem {
            rendered: format!("{}: {}", input.display(), error.message),
            diagnostic: error.json(&input.to_string_lossy()),
        }
    })
}

fn input(path: &Path, policy: Lock, read_file: fn(&Path) -> Result<String>) -> Result<Project> {
    if path.is_dir() {
        return Project::open(path, policy);
    }
    Ok(Project {
        root: path.to_owned(),
        name: String::new(),
        packages: BTreeMap::new(),
        sources: vec![Source {
            path: path.to_owned(),
            text: read_file(require_source_path(path)?)?,
            package: String::new(),
            module: String::new(),
            base: 0,
        }],
    })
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

    /// Protect all inputs in the resolved graph, including hard-linked aliases.
    pub fn validate_output(&self, output: &Path) -> Result<()> {
        validate_output_path(output)?;
        let manifests = self
            .packages
            .values()
            .flat_map(|package| names::PROJECT_FILES.map(|name| package.dir.join(name)));
        protect_inputs(output, self.files().map(Path::to_owned).chain(manifests))
    }
}

impl Project {
    fn locate(&self, span: Span) -> (&Source, Span) {
        let i = self.sources.partition_point(|f| f.base <= span.start) - 1;
        let file = &self.sources[i];
        (
            file,
            Span {
                start: span.start - file.base,
                end: span.end - file.base,
            },
        )
    }

    pub(super) fn describe(&self, span: Span) -> String {
        let (source, span) = self.locate(span);
        let prefix = &source.text[..span.start];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let col = prefix.rsplit('\n').next().unwrap().chars().count() + 1;
        format!("{}:{line}:{col}", source.path.display())
    }

    fn location(&self, span: Span) -> Value {
        let (file, span) = self.locate(span);
        json!({"file":file.path.to_string_lossy(), "startByte":span.start, "endByte":span.end})
    }

    fn problem(&self, e: Diagnostic) -> Problem {
        Problem {
            rendered: e.render_mapped(|span| {
                let (file, span) = self.locate(span);
                (file.path.to_str().unwrap_or("<source>"), &file.text, span)
            }),
            diagnostic: e.json_mapped(|span| self.location(span)),
        }
    }

    pub fn check(&self, last_use: bool) -> Result<ir::Module> {
        let linked = self.link().map_err(|e| self.problem(e))?;
        self.lower(&linked, last_use).map_err(|e| self.problem(e))
    }

    pub fn trace(&self, last_use: bool) -> Result<crate::MemoryTrace> {
        crate::MemoryTrace::new(&self.check(last_use)?, last_use, |span| self.location(span))
            .map_err(|e| self.problem(e))
    }

    pub fn compile(&self, profile: bool, last_use: bool) -> Result<Vec<u8>> {
        crate::emit_checked(&self.check(last_use)?, profile).map_err(|e| self.problem(e))
    }
}

#[cfg(test)]
mod tests;
