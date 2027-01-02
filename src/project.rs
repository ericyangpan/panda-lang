//! Local packages, reproducible resolution and multi-file source locations.
mod authority;
mod capabilities;
pub(crate) use capabilities::{call_diagnostic, import_candidate};
pub use capabilities::{capabilities, find_capabilities};
mod docs;
mod edit;
pub use edit::{Edit, EditMode, edit, edit_json};
mod editor;
pub use editor::language_server;
mod files;
mod generate;
pub use generate::generate;
mod index;
mod install;
mod layout;
mod link;
pub(crate) use link::standalone;
mod lint;
pub use lint::lint;
mod query;
pub use query::{Answer, Query};
mod manifest;
mod names;
mod pack;
pub use pack::bind;
mod paths;
use names::has_source_extension;
mod review;
mod test;
pub use review::review;
mod verify;
pub use crate::host::WorkerHost;
pub use test::{Test, TestMode};
pub use verify::{verify, verify_for};

use crate::{Diagnostic, Span, ir};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub use manifest::{
    Lock, add_git, add_sdk, create, edit_dependency, fetch_dependencies, init, init_with_name,
    update_git,
};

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
    bundle: Option<std::sync::Arc<pack::Bundle>>,
    path: PathBuf,
    package: String,
    module: String,
    text: String,
    base: usize,
}

impl Source {
    fn module_id(&self) -> String {
        if self.module.is_empty() {
            self.package.clone()
        } else {
            format!("{}.{}", self.package, self.module)
        }
    }
}

#[derive(Debug)]
pub struct Project {
    root: PathBuf,
    inputs: Option<std::sync::Arc<manifest::Inputs>>,
    locked: Option<std::sync::Arc<install::Snapshot>>,
    name: String,
    packages: BTreeMap<String, manifest::Package>,
    sources: Vec<Source>,
}

/// A malformed or aliased manifest still identifies a project. Let opening
/// the project explain the invalid entry instead of reporting missing CLI input.
pub fn has_manifest(root: &Path) -> bool {
    !matches!(paths::entry(&root.join(names::MANIFEST)), Ok(None))
}

mod artifact;
mod output;
pub use artifact::Artifact;
pub use output::Output;

fn resolve_source_path(path: &Path) -> Result<PathBuf> {
    let invalid = || Problem::input(path, "expected a source file with the .panda extension");
    if !has_source_extension(path) {
        return Err(invalid());
    }
    // A case-insensitive filesystem can resolve a lowercase argument to a
    // file that project discovery would skip. Keep the original path for
    // diagnostics and for the editor's symlink checks.
    paths::check_parents(path)?;
    let resolved = match path.canonicalize() {
        Ok(resolved) => resolved,
        // A final-path query can exceed the host buffer for a legal long
        // stem. Only reconstruct a regular leaf with verified spelling.
        #[cfg(windows)]
        Err(e)
            if e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_MORE_DATA as i32)
                && paths::required(path)?.is_file() =>
        {
            paths::directory(path.parent().unwrap())
                .canonicalize()
                .map_err(|e| Problem::input(path, e))?
                .join(path.file_name().unwrap())
        }
        Err(e) => return Err(Problem::input(path, e)),
    };
    if !has_source_extension(&resolved) {
        return Err(invalid());
    }
    let kind = paths::required(path)?;
    if !(kind.is_file() || kind.is_symlink() && paths::required(&resolved)?.is_file()) {
        return Err(Problem::input(path, "expected a regular file"));
    }
    for file in [path, resolved.as_path()] {
        let stem = names::source_stem(file)
            .filter(|stem| stem.is_ascii())
            .ok_or_else(|| {
                Problem::input(
                    path,
                    "expected a portable ASCII source filename of at most 255 bytes",
                )
            })?;
        names::check_artifact_stem(path, stem, "source filename stem")?;
    }
    Ok(resolved)
}

/// Read a standalone source for analysis. Project sources and edits use the
/// stricter regular-file checks in files::Revision::required.
pub fn read_source(input: &Path) -> Result<String> {
    resolve_source_path(input)?;
    read_utf8(input)
}

fn read_utf8(input: &Path) -> Result<String> {
    let file = std::fs::File::open(input).map_err(|e| Problem::input(input, e))?;
    read_source_text(input, file)
}

fn read_source_text(input: &Path, mut file: impl std::io::Read) -> Result<String> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| Problem::input(input, e))?;
    String::from_utf8(bytes).map_err(|e| {
        let error = Diagnostic::input(e.utf8_error().valid_up_to(), "expected UTF-8 source");
        Problem {
            rendered: format!("{}: {}", input.display(), error.message),
            diagnostic: error.json(&input.to_string_lossy()),
        }
    })
}

pub fn diagnostics(path: &Path, policy: Lock) -> Result<Vec<Problem>> {
    Ok(input(path, policy, read_utf8)?.diagnostics())
}

fn input(path: &Path, policy: Lock, read_file: fn(&Path) -> Result<String>) -> Result<Project> {
    if path.is_dir() {
        return Project::open(path, policy);
    }
    single_file(path, read_file)
}

fn single_file(path: &Path, read_file: impl FnOnce(&Path) -> Result<String>) -> Result<Project> {
    resolve_source_path(path)?;
    Ok(script_snapshot(path, read_file(path)?))
}

fn script_snapshot(path: &Path, text: String) -> Project {
    Project {
        root: path.to_owned(),
        inputs: None,
        locked: None,
        name: String::new(),
        packages: BTreeMap::new(),
        sources: vec![Source {
            bundle: None,
            path: path.to_owned(),
            text,
            package: String::new(),
            module: String::new(),
            base: 0,
        }],
    }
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

    fn problem(&self, mut e: Diagnostic) -> Problem {
        if e.code == crate::Code::ENTRY
            && e.span.start == e.span.end
            && let Some(file) = self
                .sources
                .iter()
                .filter(|s| s.package == self.name)
                .min_by_key(|s| (!s.module.is_empty(), !s.path.ends_with("main.panda")))
        {
            e.span = Span {
                start: file.base,
                end: file.base,
            };
        }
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
        let module = self.check(last_use)?;
        module.require_entry().map_err(|e| self.problem(e))?;
        crate::emit_checked(&module, profile).map_err(|e| self.problem(e))
    }

    pub fn native(&self) -> Result<String> {
        Ok(self.native_build()?.0)
    }

    pub fn native_build(&self) -> Result<(String, bool)> {
        let module = self.check(true)?;
        let unit = crate::native::emit(&module).map_err(|e| self.problem(e))?;
        Ok((unit, module.needs_zlib()))
    }

    /// Emit application IR from the same snapshot used to check GUI authority.
    pub fn llvm_build(&self, gui: bool) -> Result<String> {
        if !gui {
            return crate::llvm::emit(&self.check(true)?).map_err(|e| self.problem(e));
        }
        let (index, checked) = self.checked_index(None)?;
        let module = &checked.program;
        module.require_entry().map_err(|e| self.problem(e))?;
        let rejected = |reason: &str| {
            Problem::input(
                &self.root,
                format!(
                    "--host gui requires only Native and the reviewed window_driver bindings ({reason}). Run panda inspect main --locked --json to check hostRequirements."
                ),
            )
        };
        index
            .authority
            .entry()
            .ok_or_else(|| rejected("no entry report"))?
            .check_window_driver(module.needs_zlib())
            .map_err(|e| rejected(&e))?;
        crate::llvm::gui(module).map_err(|e| self.problem(e))
    }
}

#[cfg(test)]
mod tests;
