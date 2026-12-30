//! Resolve a name to one local directory and one checked SemVer version.
//! Only relative paths from the declaring manifest are accepted.
mod publication;
mod scaffold;

pub use publication::Lock;
pub(super) use publication::Publication;
pub use scaffold::{create, init, init_with_name};

use super::{
    Problem, Project, Result, Source,
    files::{self, Batch, Change, Revision},
    install::{Snapshot, identity},
    names::{self, artifact_stem, identifier},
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
    if !artifact_stem(name) {
        return Err(Problem::input(
            path,
            "app.name must be a portable output name of at most 250 UTF-8 bytes, excluding .pnd sources, Panda.toml and Panda.lock",
        ));
    }
    Ok(())
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Dependency {
    path: String,
    version: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Package {
    pub dir: PathBuf,
    app_name: Option<String>,
    pub(super) version: Version,
    dependencies: BTreeMap<String, Dependency>,
    checksum: Option<String>,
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
            height: 1,
        }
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
                    "expected a source filename with the exact lowercase .pnd extension",
                ));
            }
            let stem = if source {
                path.file_stem()
            } else {
                path.file_name()
            }
            .and_then(|s| s.to_str())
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
        stack: &mut Vec<String>,
        inputs: &mut Inputs,
    ) -> Result<usize> {
        let dir = path.canonicalize().map_err(|e| Problem::input(path, e))?;
        super::layout::check_layout(path)?;
        inputs.directories.insert(path.to_owned());
        let manifest_path = path.join(names::MANIFEST);
        if let Some((dependency, requirement)) = expected {
            let interface = path.join(super::pack::INTERFACE);
            let object = path.join(super::pack::OBJECT);
            if super::paths::entry(&interface)?.is_some() || super::paths::entry(&object)?.is_some()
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
            let child_height = self.visit(
                &super::paths::dependency(path, &spec.path)?,
                None,
                Some((dep, &spec.version)),
                stack,
                inputs,
            )?;
            height = height.max(1 + child_height);
        }
        stack.pop();
        let sources = load_sources(path, &name, inputs)?;
        if sources.is_empty() {
            return Err(Problem::input(&path.join("src"), "no .pnd source files"));
        }
        self.packages.insert(
            name,
            Package {
                app_name,
                version,
                dir,
                dependencies: manifest.dependencies,
                checksum: expected.map(|_| checksum(&sources)),
                height,
            },
        );
        self.sources.extend(sources);
        Ok(height)
    }

    fn resolve(root: &Path, proposed: Option<&str>) -> Result<Self> {
        let mut inputs = Inputs::new(root)?;
        let mut project = Self {
            root: root.to_owned(),
            inputs: None,
            locked: None,
            name: String::new(),
            packages: BTreeMap::new(),
            sources: vec![],
        };
        project.visit(root, proposed, None, &mut vec![], &mut inputs)?;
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
        let package = self
            .packages
            .iter()
            .map(|(name, p)| Resolved {
                name,
                version: p.version.to_string(),
                sha256: p.checksum.as_deref(),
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
    if let Some((path, version)) = add {
        if deps.contains_key(name) {
            return Err(fail(format!("dependency '{name}' already exists")));
        }
        let mut spec = InlineTable::new();
        #[cfg(windows)]
        let path = path.replace('\\', "/");
        spec.insert("path", path.into());
        spec.insert("version", version.into());
        deps.insert(name, value(spec));
    } else if deps.remove(name).is_none() {
        return Err(fail(format!("unknown dependency '{name}'")));
    }
    let text = doc.to_string();
    let project = Project::resolve(root, Some(&text))?;
    let resolution = project.lock_text()?;
    let inputs = project.project_inputs()?;
    let changes = [
        Change {
            path: &path,
            original: Some(original.original()),
            text: &text,
        },
        Change {
            path: &lock,
            original: previous.as_ref().map(Revision::original),
            text: &resolution,
        },
    ];
    Batch {
        changes: &changes,
        inputs: Some(inputs),
    }
    .install(|| inputs.verify(Some(&text)))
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
