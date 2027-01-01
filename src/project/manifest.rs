//! Resolve a name to one local directory and one checked SemVer version.
//! Resolution is always offline. Git acquisition is an explicit package operation.
mod git;
pub use git::fetch_dependencies;
mod publication;
mod scaffold;
mod sdk;
mod sources;
mod tree;

pub use publication::Lock;
pub(super) use publication::Publication;
pub use scaffold::{create, init, init_with_name};

use super::{
    Problem, Project, Result, Source,
    files::{self, Batch, Change, Revision},
    install::{Guards, Snapshot, identity},
    names::{self, identifier},
};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use toml_edit::{DocumentMut, InlineTable, Table, value};

const MAX_PACKAGES_PER_PATH: usize = 64;

#[derive(Default)]
struct Traversal {
    stack: Vec<String>,
    paths: super::paths::DependencyPaths,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    package: Identity,
    app: Option<Application>,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    name: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Application {
    name: String,
}

fn check_app_name(path: &Path, name: &str) -> Result<()> {
    names::check_artifact_stem(path, name, "app.name")
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Dependency {
    path: Option<String>,
    git: Option<String>,
    rev: Option<String>,
    version: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Package {
    pub dir: PathBuf,
    app_name: Option<String>,
    pub(super) version: Version,
    dependencies: BTreeMap<String, Dependency>,
    checksum: Option<String>,
    source: Option<git::Origin>,
    // Longest path from here to a leaf, including this package.
    height: usize,
}

impl Package {
    pub(super) fn compiled(dir: &Path, version: Version, checksum: String) -> Self {
        Self {
            dir: dir.to_owned(),
            version,
            app_name: None,
            dependencies: BTreeMap::new(),
            checksum: Some(checksum),
            source: None,
            height: 1,
        }
    }

    pub(super) fn pin_changes(&self, other: &Self) -> Vec<&'static str> {
        [
            ("checksum", self.checksum != other.checksum),
            ("version", self.version != other.version),
            ("source", self.source != other.source),
            ("dependencies", self.dependencies != other.dependencies),
        ]
        .into_iter()
        .filter_map(|(field, changed)| changed.then_some(field))
        .collect()
    }

    pub(super) fn same_dependency(&self, other: &Self, name: &str) -> bool {
        self.dependencies.get(name) == other.dependencies.get(name)
    }

    pub(super) fn depends_on(&self, name: &str) -> bool {
        self.dependencies.contains_key(name)
    }
}

#[derive(Serialize)]
struct Resolution<'a> {
    format: u32,
    root: &'a str,
    package: Vec<Resolved<'a>>,
}

#[derive(Serialize)]
struct Resolved<'a> {
    name: &'a str,
    version: String,
    dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a git::Origin>,
}

fn load_sources(dir: &Path, name: &str, inputs: &mut Inputs) -> Result<Vec<Source>> {
    let dir = dir.join("src");
    let meta = dir
        .symlink_metadata()
        .map_err(|e| Problem::input(&dir, e))?;
    if !meta.is_dir() {
        return Err(Problem::input(&dir, "expected a source directory"));
    }
    let mut pending = vec![(dir, String::new(), 0usize)];
    let mut sources = vec![];
    while let Some((dir, module, depth)) = pending.pop() {
        inputs.directories.insert(dir.clone());
        let mut entries = fs::read_dir(&dir)
            .and_then(|files| files.collect::<std::io::Result<Vec<_>>>())
            .map_err(|e| Problem::input(&dir, e))?;
        entries.sort_by_key(|e| e.file_name());
        let mut spellings = BTreeMap::new();
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| Problem::input(&path, e))?;
            // A transactional write rechecks its inputs while staging output.
            if kind.is_dir()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(names::STAGING_PREFIX)
            {
                continue;
            }
            if super::layout::apple_double(&path).map_err(|e| Problem::input(&path, e))? {
                continue;
            }
            let source = names::source_suffix(&path);
            if !source && !kind.is_dir() {
                if kind.is_symlink() {
                    return Err(Problem::input(
                        &path,
                        "expected a real module directory or regular file",
                    ));
                }
                continue;
            }
            if source && !super::has_source_extension(&path) {
                return Err(Problem::input(
                    &path,
                    "expected a source filename with the exact lowercase .panda extension",
                ));
            }
            let stem = if source {
                names::source_stem(&path)
            } else {
                path.file_name().and_then(|name| name.to_str())
            }
            .filter(|s| identifier(s))
            .ok_or_else(|| {
                Problem::input(&path, "module name must be a portable ASCII identifier")
            })?;
            let key = (source, stem.to_ascii_lowercase());
            if let Some(other) = spellings.insert(key, stem.to_owned()) {
                return Err(Problem::input(
                    &path,
                    format!("module names '{other}' and '{stem}' differ only in case"),
                ));
            }
            if source {
                sources.push(Source {
                    bundle: None,
                    package: name.to_owned(),
                    module: module.clone(),
                    text: inputs.read(&path)?,
                    path,
                    base: 0,
                });
            } else if stem == super::artifact::ROOT.name {
                // Standalone builds of a source in this directory use target/.
                super::artifact::ROOT.check_tree(&dir)?;
            } else {
                if depth >= 64 {
                    return Err(Problem::input(&path, "module path exceeds 64 directories"));
                }
                if !super::layout::real_directory(&path)? {
                    return Err(Problem::input(
                        &path,
                        "module directory changed during resolution",
                    ));
                }
                let child = if module.is_empty() {
                    stem.to_owned()
                } else {
                    format!("{module}.{stem}")
                };
                pending.push((path, child, depth + 1));
            }
        }
    }
    sources.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(sources)
}

fn checksum(sources: &[Source]) -> String {
    let mut hash = Sha256::new();
    for file in sources {
        // The portable key includes both the owning module and the sibling
        // filename. Neither absolute paths nor host separators enter the lock.
        let stem = file.path.file_stem().unwrap().to_str().unwrap();
        let key = if file.module.is_empty() {
            stem.to_owned()
        } else {
            format!("{}.{}", file.module, stem)
        };
        for s in [&key, &file.text] {
            hash.update((s.len() as u64).to_be_bytes());
            hash.update(s.as_bytes());
        }
    }
    format!("{:x}", hash.finalize())
}

impl Project {
    /// The artifact stem is independent of the import and lockfile identity.
    pub fn app_name(&self) -> &str {
        self.packages
            .get(&self.name)
            .and_then(|p| p.app_name.as_deref())
            .unwrap_or(&self.name)
    }

    fn visit(
        &mut self,
        path: &Path,
        proposed: Option<&str>,
        expected: Option<(&str, &str)>,
        checkout: Option<&Path>,
        traversal: &mut Traversal,
        inputs: &mut Inputs,
    ) -> Result<usize> {
        let stack = &mut traversal.stack;
        let interface = path.join(super::pack::INTERFACE);
        let object = path.join(super::pack::OBJECT);
        let binary = expected.map(|_| [interface.as_path(), object.as_path()]);
        let (dir, compiled) = super::layout::package_layout(path, binary)?;
        inputs.directories.insert(path.to_owned());
        let manifest_path = path.join(names::MANIFEST);
        if let Some((dependency, requirement)) = expected
            && compiled
        {
            if super::paths::entry(&manifest_path)?.is_some()
                || super::paths::entry(&path.join("src"))?.is_some()
            {
                return Err(Problem::input(
                    path,
                    "a dependency cannot mix source and precompiled libraries",
                ));
            }
            if super::paths::entry(&object)?.is_none() {
                return Err(Problem::input(&object, "missing library implementation"));
            }
            if super::paths::entry(&interface)?.is_none() {
                return Err(Problem::input(&interface, "missing library interface"));
            }
            let requirement: VersionReq = requirement
                .parse()
                .map_err(|e| Problem::input(&interface, e))?;
            let loaded =
                super::pack::read(&dir, &inputs.read(&interface)?, &inputs.read(&object)?)?;
            if dependency != loaded.name || !requirement.matches(&loaded.package.version) {
                return Err(Problem::input(
                    &interface,
                    format!(
                        "expected {dependency} {requirement}, found {} {}",
                        loaded.name, loaded.package.version
                    ),
                ));
            }
            if stack.contains(&loaded.name) || stack.len() >= MAX_PACKAGES_PER_PATH {
                return Err(Problem::input(
                    &interface,
                    "invalid library dependency depth or cycle",
                ));
            }
            if let Some(first) = self.packages.get(dependency) {
                if first != &loaded.package {
                    return Err(Problem::input(&interface, "conflicting library packages"));
                }
            } else {
                self.packages.insert(loaded.name, loaded.package);
                self.sources.extend(loaded.sources);
            }
            return Ok(1);
        }
        let fail = |msg: String| Problem::input(&manifest_path, msg);
        let text;
        let manifest: Manifest = toml_edit::de::from_str(match proposed {
            Some(s) => s,
            None => {
                text = inputs.read(&manifest_path)?;
                &text
            }
        })
        .map_err(|e| fail(e.to_string()))?;
        let app_name = manifest.app.map(|app| app.name);
        if let Some(app) = &app_name {
            check_app_name(&manifest_path, app)?;
        }
        let Identity { name, version } = manifest.package;
        let version: Version = version
            .parse()
            .map_err(|e| fail(format!("invalid package version: {e}")))?;
        if !identifier(&name) {
            return Err(fail(format!(
                "invalid package name '{name}', expected a portable ASCII identifier"
            )));
        }
        if let Some((dependency, requirement)) = expected {
            if dependency != name {
                return Err(fail(format!(
                    "expected package '{dependency}', found '{name}'"
                )));
            }
            let requirement: VersionReq = requirement
                .parse()
                .map_err(|e| fail(format!("invalid version requirement for '{name}': {e}")))?;
            if !requirement.matches(&version) {
                return Err(fail(format!(
                    "{name} {version} does not satisfy {requirement}"
                )));
            }
        } else {
            self.name.clone_from(&name);
        }
        if stack.contains(&name) {
            return Err(fail(format!(
                "dependency cycle: {} -> {name}",
                stack.join(" -> ")
            )));
        }
        if let Some(first) = self.packages.get(&name) {
            if first.dir != dir {
                return Err(fail(format!(
                    "conflicting sources for '{name}', first found at {}",
                    first.dir.display()
                )));
            }
            // A dependency reached by a shorter path first still contributes
            // its entire subtree to this path's depth.
            if stack.len() + first.height > MAX_PACKAGES_PER_PATH {
                return Err(fail("dependency nesting limit exceeded".into()));
            }
            return Ok(first.height);
        }
        if stack.len() >= MAX_PACKAGES_PER_PATH {
            return Err(fail("dependency nesting limit exceeded".into()));
        }
        stack.push(name.clone());
        let mut height = 1;
        for (dep, spec) in &manifest.dependencies {
            if !identifier(dep) {
                return Err(fail(format!(
                    "expected a portable ASCII package name for '{dep}'"
                )));
            }
            let pin = spec.pin(&manifest_path)?;
            let dependency = if let Some(pin) = pin {
                if checkout.is_some() {
                    return Err(git::nested(&manifest_path));
                }
                pin.cached(path)?
            } else {
                let relative = spec.path.as_deref().unwrap();
                if let Some(root) = checkout {
                    git::inside(root, path, relative)?
                } else {
                    traversal.paths.resolve(path, relative)?
                }
            };
            let boundary = pin.map(|_| dependency.as_path()).or(checkout);
            let child_height = self.visit(
                &dependency,
                None,
                Some((dep, &spec.version)),
                boundary,
                traversal,
                inputs,
            )?;
            if let Some(pin) = pin {
                let origin = pin.verify(&dependency, inputs)?;
                let package = self.packages.get_mut(dep).unwrap();
                if package
                    .source
                    .as_ref()
                    .is_some_and(|previous| previous != &origin)
                {
                    return Err(fail(format!("conflicting Git pins for '{dep}'")));
                }
                package.source = Some(origin);
            }
            height = height.max(1 + child_height);
        }
        traversal.stack.pop();
        let sources = load_sources(path, &name, inputs)?;
        if sources.is_empty() {
            return Err(Problem::input(&path.join("src"), "no .panda source files"));
        }
        self.packages.insert(
            name,
            Package {
                app_name,
                version,
                dir,
                dependencies: manifest.dependencies,
                checksum: expected.map(|_| checksum(&sources)),
                source: None,
                height,
            },
        );
        self.sources.extend(sources);
        Ok(height)
    }

    fn resolve(root: &Path, proposed: Option<&str>) -> Result<Self> {
        Self::resolve_within(root, proposed, None)
    }

    fn resolve_within(
        root: &Path,
        proposed: Option<&str>,
        checkout: Option<&Path>,
    ) -> Result<Self> {
        let mut inputs = Inputs::new(root)?;
        let mut project = Self {
            root: root.to_owned(),
            inputs: None,
            locked: None,
            name: String::new(),
            packages: BTreeMap::new(),
            sources: vec![],
        };
        project.visit(
            root,
            proposed,
            None,
            checkout,
            &mut Traversal::default(),
            &mut inputs,
        )?;
        project.inputs = Some(Arc::new(inputs));
        project
            .sources
            .sort_by(|a, b| (&a.package, &a.path).cmp(&(&b.package, &b.path)));
        project.rebase();
        Ok(project)
    }

    pub(super) fn rebase(&mut self) {
        let mut offset = 0;
        for file in &mut self.sources {
            file.base = offset;
            // Leave a distinct offset for the EOF diagnostic of every file.
            offset += file.text.len() + 1;
        }
    }

    fn lock_text(&self) -> Result<String> {
        self.encode_resolution(true)
    }

    fn encode_resolution(&self, include_origins: bool) -> Result<String> {
        let package = self
            .packages
            .iter()
            .map(|(name, p)| Resolved {
                name,
                version: p.version.to_string(),
                sha256: p.checksum.as_deref(),
                source: p.source.as_ref().filter(|_| include_origins),
                dependencies: p
                    .dependencies
                    .iter()
                    .map(|(dep, spec)| format!("{dep} {}", spec.version))
                    .collect(),
            })
            .collect();
        encode_lock(&self.root, &self.name, package)
    }

    pub(super) fn project_inputs(&self) -> Result<&Arc<Inputs>> {
        self.inputs
            .as_ref()
            .ok_or_else(|| Problem::input(&self.root, "expected a project"))
    }
}

// Keep the files actually read, including every manifest and dependency.
// Re-resolving also catches new modules and changed directory roles.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Inputs {
    root: PathBuf,
    directory: same_file::Handle,
    // Include empty modules: a generator may create their first source.
    directories: BTreeSet<PathBuf>,
    pub files: BTreeMap<PathBuf, Snapshot>,
}

impl Inputs {
    fn new(root: &Path) -> Result<Self> {
        super::paths::check_directory(root)?;
        Ok(Self {
            root: root.to_owned(),
            directory: identity(root)?,
            directories: BTreeSet::from([root.to_owned()]),
            files: BTreeMap::new(),
        })
    }

    pub fn directories(&self) -> impl Iterator<Item = &Path> {
        self.directories.iter().map(PathBuf::as_path)
    }

    fn read(&mut self, path: &Path) -> Result<String> {
        let revision = Revision::required(path)?;
        if let Some(first) = self.files.get(path) {
            if first != &revision.snapshot {
                return Err(Problem::input(path, "file changed during resolution"));
            }
        } else {
            self.files.insert(path.to_owned(), revision.snapshot);
        }
        Ok(revision.text)
    }

    fn check_directory(&self) -> Result<()> {
        super::paths::check_directory(&self.root)?;
        if identity(&self.root)? != self.directory {
            return Err(Problem::input(
                &self.root,
                "project directory changed during resolution",
            ));
        }
        Ok(())
    }

    pub fn verify(&self, proposed: Option<&str>) -> Result<()> {
        let current = Project::resolve(&self.root, proposed)?;
        if current.inputs.as_deref() != Some(self) {
            return Err(Problem::input(
                &self.root,
                "project inputs changed since resolution",
            ));
        }
        Ok(())
    }
}

/// Change a dependency only after resolving the proposed graph. Preserve
/// comments and unrelated keys in the existing manifest.
pub fn edit_dependency(root: &Path, name: &str, add: Option<(&str, &str)>) -> Result<()> {
    edit(
        root,
        name,
        add.map_or(Edit::Remove, |(path, version)| Edit::AddPath(path, version)),
    )
}

pub fn add_git(root: &Path, name: &str, url: &str, rev: &str, version: &str) -> Result<()> {
    edit(
        root,
        name,
        Edit::AddGit(git::Pin { git: url, rev }, version),
    )
}

pub fn add_sdk(root: &Path, name: &str, version: &str) -> Result<()> {
    edit(root, name, Edit::AddSdk(version))
}

pub(super) fn is_sdk_package(name: &str) -> bool {
    sdk::bundled(name).is_some()
}

pub fn update_git(root: &Path, name: &str, rev: &str) -> Result<()> {
    edit(root, name, Edit::Update(rev))
}

enum Edit<'a> {
    Remove,
    AddPath(&'a str, &'a str),
    AddSdk(&'a str),
    AddGit(git::Pin<'a>, &'a str),
    Update(&'a str),
}

fn edit(root: &Path, name: &str, request: Edit<'_>) -> Result<()> {
    let path = root.join(names::MANIFEST);
    let fail = |msg: String| Problem::input(&path, msg);
    if !identifier(name) {
        return Err(fail(format!(
            "invalid package name '{name}', expected a portable ASCII identifier"
        )));
    }
    let original = Revision::required(&path)?;
    let lock = root.join(names::LOCKFILE);
    let previous = Revision::read(&lock)?;
    let mut doc = original
        .text
        .parse::<DocumentMut>()
        .map_err(|e| fail(e.to_string()))?;
    let deps = doc
        .entry("dependencies")
        .or_insert_with(|| Table::new().into())
        .as_table_like_mut()
        .ok_or_else(|| fail("expected a dependencies table".into()))?;
    match request {
        Edit::Remove => {
            if deps.remove(name).is_none() {
                return Err(fail(format!("unknown dependency '{name}'")));
            }
        }
        Edit::Update(rev) => {
            let fields = deps
                .get_mut(name)
                .and_then(|item| item.as_table_like_mut())
                .filter(|entry| entry.contains_key("git") && entry.contains_key("rev"))
                .ok_or_else(|| fail(format!("expected an existing Git dependency '{name}'")))?;
            fields.insert("rev", value(rev));
        }
        Edit::AddPath(_, version) | Edit::AddGit(_, version) | Edit::AddSdk(version) => {
            if deps.contains_key(name) {
                return Err(fail(format!("dependency '{name}' already exists")));
            }
            let mut spec = InlineTable::new();
            match request {
                Edit::AddPath(path, _) => {
                    #[cfg(windows)]
                    let path = path.replace('\\', "/");
                    spec.insert("path", path.into());
                }
                Edit::AddSdk(_) => {
                    spec.insert("path", format!("vendor/{name}").into());
                }
                Edit::AddGit(pin, _) => {
                    #[cfg(windows)]
                    let git = pin.git.replace('\\', "/");
                    #[cfg(not(windows))]
                    let git = pin.git;
                    spec.insert("git", git.into());
                    spec.insert("rev", pin.rev.into());
                }
                _ => unreachable!(),
            }
            spec.insert("version", version.into());
            deps.insert(name, value(spec));
        }
    }
    let text = doc.to_string();
    if matches!(request, Edit::AddGit(..) | Edit::Update(_)) {
        super::paths::check_directory(root)?;
        super::layout::package_directory(root)?;
        let proposed: Manifest = toml_edit::de::from_str(&text).map_err(|e| fail(e.to_string()))?;
        let dep = &proposed.dependencies[name];
        let pin = dep
            .pin(&path)?
            .ok_or_else(|| fail("expected a Git dependency".into()))?;
        pin.acquire(root, name, &dep.version, None, &original)?;
    }
    let commit =
        |guards: Option<&Guards>| commit_edit(root, &text, &original, previous.as_ref(), guards);
    if matches!(request, Edit::AddSdk(_)) {
        sdk::install(root, name, |guards| commit(Some(guards)))
    } else {
        commit(None)
    }
}

fn commit_edit(
    root: &Path,
    text: &str,
    original: &Revision,
    previous: Option<&Revision>,
    guards: Option<&Guards>,
) -> Result<()> {
    let path = root.join(names::MANIFEST);
    let lock = root.join(names::LOCKFILE);
    let project = Project::resolve(root, Some(text))?;
    let resolution = project.lock_text()?;
    let inputs = project.project_inputs()?;
    let changes = [
        Change {
            path: &path,
            original: Some(original.original()),
            text,
        },
        Change {
            path: &lock,
            original: previous.map(Revision::original),
            text: &resolution,
        },
    ];
    let batch = Batch {
        changes: &changes,
        inputs: Some(inputs),
    };
    let validate = || inputs.verify(Some(text));
    match guards {
        None => batch.install(validate),
        Some(guards) => batch.install_under(guards, validate),
    }
    .map(files::Installed::keep)
}

fn encode_lock(root: &Path, name: &str, package: Vec<Resolved<'_>>) -> Result<String> {
    toml_edit::ser::to_string_pretty(&Resolution {
        format: 1,
        root: name,
        package,
    })
    .map_err(|e| Problem::input(&root.join(names::LOCKFILE), e))
}
