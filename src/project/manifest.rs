//! Resolve a name to one local directory and one checked SemVer version.
//! Only relative paths from the declaring manifest are accepted.
use super::{
    Problem, Project, Result, Source,
    files::{self, Batch, Change, Revision},
    install::{CreatedDirectories, Guards, Snapshot, identity},
    names::{self, artifact_stem, identifier, initial_package},
};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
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
    version: Version,
    dependencies: BTreeMap<String, Dependency>,
    checksum: Option<String>,
    // Longest path from here to a leaf, including this package.
    height: usize,
}

impl Package {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    /// Require the exact resolution, without writing any files.
    Locked,
    /// Write a new resolution if necessary.
    Update,
    /// Read current sources without touching the lockfile.
    Read,
}

fn load_sources(
    dir: &Path,
    name: &str,
    read: &mut dyn FnMut(&Path) -> Result<String>,
) -> Result<Vec<Source>> {
    let dir = dir.join("src");
    let meta = dir
        .symlink_metadata()
        .map_err(|e| Problem::input(&dir, e))?;
    if !meta.is_dir() {
        return Err(Problem::input(&dir, "expected a source directory"));
    }
    let paths = fs::read_dir(&dir)
        .and_then(|files| {
            files
                .map(|e| e.map(|f| f.path()))
                .collect::<std::io::Result<Vec<_>>>()
        })
        .map_err(|e| Problem::input(&dir, e))?;
    let mut sources = vec![];
    let mut spellings = BTreeMap::new();
    for path in paths {
        if !super::names::source_suffix(&path)
            || super::layout::apple_double(&path).map_err(|e| Problem::input(&path, e))?
        {
            continue;
        }
        if !super::has_source_extension(&path) {
            return Err(Problem::input(
                &path,
                "expected a source filename with the exact lowercase .pnd extension",
            ));
        }
        let module = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| identifier(s))
            .ok_or_else(|| {
                Problem::input(&path, "module name must be a portable ASCII identifier")
            })?;
        if let Some(other) = spellings.insert(module.to_ascii_lowercase(), module.to_owned()) {
            return Err(Problem::input(
                &path,
                format!("module names '{other}' and '{module}' differ only in case"),
            ));
        }
        sources.push(Source {
            package: name.to_owned(),
            module: module.to_owned(),
            text: read(&path)?,
            path,
            base: 0,
        });
    }
    sources.sort_by(|a, b| a.module.cmp(&b.module));
    Ok(sources)
}

fn checksum(sources: &[Source]) -> String {
    let mut hash = Sha256::new();
    for file in sources {
        for s in [&file.module, &file.text] {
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
        read: &mut dyn FnMut(&Path) -> Result<String>,
    ) -> Result<usize> {
        let dir = path.canonicalize().map_err(|e| Problem::input(path, e))?;
        super::layout::check_layout(path)?;
        let manifest_path = path.join(names::MANIFEST);
        let fail = |msg: String| Problem::input(&manifest_path, msg);
        let text;
        let manifest: Manifest = toml_edit::de::from_str(match proposed {
            Some(s) => s,
            None => {
                text = read(&manifest_path)?;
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
                read,
            )?;
            height = height.max(1 + child_height);
        }
        stack.pop();
        let sources = load_sources(path, &name, read)?;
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
            name: String::new(),
            packages: BTreeMap::new(),
            sources: vec![],
        };
        project.visit(root, proposed, None, &mut vec![], &mut |path| {
            inputs.read(path)
        })?;
        project.inputs = Some(Arc::new(inputs));
        project
            .sources
            .sort_by(|a, b| (&a.package, &a.module).cmp(&(&b.package, &b.module)));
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

    pub fn open(root: &Path, policy: Lock) -> Result<Self> {
        let project = Self::resolve(root, None)?;
        if policy != Lock::Read {
            let plan = project.publication(policy)?;
            // Validation of a current lock is complete after reading it.
            if plan.changes() {
                plan.refresh()?;
            }
        }
        Ok(project)
    }

    fn project_inputs(&self) -> Result<&Arc<Inputs>> {
        self.inputs
            .as_ref()
            .ok_or_else(|| Problem::input(&self.root, "expected a project"))
    }

    pub(super) fn publication(&self, policy: Lock) -> Result<Publication> {
        let inputs = self.project_inputs()?;
        inputs.check_directory()?;
        Ok(Publication {
            inputs: Arc::clone(inputs),
            lock: self.plan_lock(policy)?,
        })
    }

    fn plan_lock(&self, policy: Lock) -> Result<Option<LockPlan>> {
        if policy == Lock::Read {
            return Ok(None);
        }
        let path = self.root.join(names::LOCKFILE);
        // A refresh belongs to the installing build until it accepts the artifact.
        let _reader = Guards::acquire([], Some(&self.root))?;
        let original = Revision::read(&path)?;
        let text = self.lock_text()?;
        if policy == Lock::Locked
            && original
                .as_ref()
                .is_none_or(|revision| revision.text != text)
        {
            return Err(Problem::input(
                &path,
                "missing or stale lockfile, run 'panda pkg lock' to review a new resolution",
            ));
        }
        Ok(Some(LockPlan {
            path,
            original,
            text,
        }))
    }

    /// Refresh the lock only if this resolution still describes the project.
    pub fn update_lock(&self) -> Result<()> {
        let publication = self.publication(Lock::Update)?;
        if publication.changes() {
            publication.refresh()
        } else {
            publication.verify_current()
        }
    }
}

// Keep the files actually read, including every manifest and dependency.
// Re-resolving also catches new modules and changed directory roles.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Inputs {
    root: PathBuf,
    directory: same_file::Handle,
    pub files: BTreeMap<PathBuf, Snapshot>,
}

impl Inputs {
    fn new(root: &Path) -> Result<Self> {
        super::paths::check_directory(root)?;
        Ok(Self {
            root: root.to_owned(),
            directory: identity(root)?,
            files: BTreeMap::new(),
        })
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

pub(super) struct Publication {
    inputs: Arc<Inputs>,
    lock: Option<LockPlan>,
}

impl Publication {
    fn changes(&self) -> bool {
        self.lock.as_ref().is_some_and(LockPlan::changes)
    }

    // Coordinate even a current lock with pending refreshes. A visible
    // refresh can still be rolled back until its artifact has been installed.
    fn guards(&self, output: Option<&Path>) -> Result<Guards> {
        let root = self.inputs.root.as_path();
        let writes = output.into_iter().chain(self.changes().then_some(root));
        Guards::acquire(writes, self.lock.as_ref().map(|_| root))
    }

    fn refresh(&self) -> Result<()> {
        self.apply_then(&self.guards(None)?, || Ok(()))
    }

    // Validate the resolved graph and its lock together just before publication.
    fn verify_current(&self) -> Result<()> {
        self.inputs.verify(None)?;
        if let Some(lock) = &self.lock {
            lock.verify_current(&self.inputs)?;
        }
        Ok(())
    }

    pub fn publish(
        &self,
        output: &Path,
        check_output: impl FnOnce() -> Result<()>,
        install: impl FnOnce(&Guards) -> Result<()>,
    ) -> Result<()> {
        let guards = self.guards(Some(output))?;
        if self.changes() {
            // Known conflicts must preserve even the original lock identity.
            check_output()?;
        }
        self.apply_then(&guards, || {
            self.verify_current()?;
            install(&guards)
        })
    }

    fn apply_then(&self, guards: &Guards, finish: impl FnOnce() -> Result<()>) -> Result<()> {
        match &self.lock {
            Some(plan) if plan.changes() => plan.apply_then(&self.inputs, guards, finish),
            _ => finish(),
        }
    }
}

struct LockPlan {
    path: PathBuf,
    original: Option<Revision>,
    text: String,
}

impl LockPlan {
    pub fn changes(&self) -> bool {
        self.original.as_ref().is_none_or(|r| r.text != self.text)
    }

    fn verify_current(&self, inputs: &Inputs) -> Result<()> {
        if let Some(original) = &self.original
            && original.text == self.text
        {
            return original.snapshot.verify(&self.path);
        }
        if !self.already_resolved(inputs)? {
            return Err(Problem::input(
                &self.path,
                "lockfile changed during publication",
            ));
        }
        Ok(())
    }

    fn already_resolved(&self, inputs: &Inputs) -> Result<bool> {
        inputs.check_directory()?;
        if !super::paths::entry(&self.path)?.is_some_and(|kind| kind.is_file()) {
            return Ok(false);
        }
        Ok(files::read(&self.path)?.as_deref() == Some(&self.text))
    }

    fn apply_then(
        &self,
        inputs: &Inputs,
        guards: &Guards,
        finish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        inputs.check_directory()?;
        let changes = [Change {
            path: &self.path,
            original: self.original.as_ref().map(Revision::original),
            text: &self.text,
        }];
        let batch = Batch {
            changes: &changes,
            inputs: Some(&inputs.files),
        };
        let installed = match batch.install_under(Some(guards), || inputs.verify(None)) {
            Ok(installed) => installed,
            // Another target may have completed this exact refresh. Never
            // adopt a replacement for an already-current or locked revision.
            Err(_) if self.changes() && self.already_resolved(inputs)? => {
                inputs.verify(None)?;
                return finish();
            }
            Err(error) => return Err(error),
        };
        finish()?;
        installed.keep();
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
        inputs: Some(&inputs.files),
    }
    .install(|| inputs.verify(Some(&text)))
    .map(files::Installed::keep)
}

const MATH: &str = "pub fn square(n: Int) -> Int
  fails Overflow

  try (n * n)

fn test_square() -> Bool
  match square(12)
    Ok(value) -> value == 144
    Err(_) -> false

fn test_overflow() -> Bool
  match square(Int.max)
    Ok(_) -> false
    Err(_) -> true
";

const MAIN: &str = "use math.square

match square(12)
  Ok(value) -> do print(value)
  Err(_) -> do print(-1)
";

fn encode_lock(root: &Path, name: &str, package: Vec<Resolved<'_>>) -> Result<String> {
    toml_edit::ser::to_string_pretty(&Resolution {
        format: 1,
        root: name,
        package,
    })
    .map_err(|e| Problem::input(&root.join(names::LOCKFILE), e))
}

fn directory_name(dir: &Path) -> Result<&str> {
    dir.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Problem::input(dir, "expected a UTF-8 directory name"))
}

pub fn create(root: &Path, library: bool) -> Result<()> {
    create_named(root, library, None)
}

fn create_named(root: &Path, library: bool, name: Option<&str>) -> Result<()> {
    let app = directory_name(root)?;
    if !library {
        check_app_name(root, app)?;
    }
    let package = initial_package(root, app, name)?;
    super::paths::check_parents(root)?;
    super::paths::entry(root)?;
    super::layout::check_destination(root)?;
    let mut created = CreatedDirectories::default();
    created.create(root).map_err(|e| Problem::input(root, e))?;
    scaffold(root, &package, app, library)?;
    created.keep();
    Ok(())
}

/// Create a directory or adopt an existing source tree.
pub fn init(root: &Path, library: bool) -> Result<()> {
    init_with_name(root, library, None)
}

/// An explicit package name never changes the directory or application name.
pub fn init_with_name(root: &Path, library: bool, name: Option<&str>) -> Result<()> {
    if !root.try_exists().map_err(|e| Problem::input(root, e))? {
        return create_named(root, library, name);
    }
    super::paths::check_directory(root)?;
    let dir = root.canonicalize().map_err(|e| Problem::input(root, e))?;
    if !dir.is_dir() {
        return Err(Problem::input(root, "expected an existing directory"));
    }
    let app = directory_name(&dir)?;
    let package = initial_package(root, app, name)?;
    scaffold(root, &package, app, library)
}

// Initialization has no manifest to resolve yet. Bind the template choice
// to the same directory and source revisions used for package resolution.
#[derive(PartialEq, Eq)]
struct InitialTree {
    inputs: Inputs,
    src: Option<same_file::Handle>,
}

impl InitialTree {
    fn read(root: &Path, name: &str) -> Result<Self> {
        let mut inputs = Inputs::new(root)?;
        let resolved = root.canonicalize().map_err(|e| Problem::input(root, e))?;
        super::layout::check_destination(root)?;
        super::layout::check_destination(&resolved)?;
        super::layout::check_layout(root)?;
        for file in names::PROJECT_FILES {
            let path = root.join(file);
            if super::paths::entry(&path)?.is_some() {
                return Err(Problem::input(&path, "already exists"));
            }
        }
        let src = root.join("src");
        let src = if src.try_exists().map_err(|e| Problem::input(&src, e))? {
            let directory = identity(&src)?;
            load_sources(root, name, &mut |path| inputs.read(path))?;
            Some(directory)
        } else {
            None
        };
        Ok(Self { inputs, src })
    }

    fn install(&self, name: &str, changes: &[Change<'_>]) -> Result<()> {
        let root = &self.inputs.root;
        let src = root.join("src");
        let writes = changes.iter().map(|change| change.path.parent().unwrap());
        let guards = Guards::acquire(writes, Some(&src))?;
        Batch {
            changes,
            inputs: Some(&self.inputs.files),
        }
        .install_under(Some(&guards), || {
            if Self::read(root, name)? != *self {
                return Err(Problem::input(
                    root,
                    "project inputs changed during initialization",
                ));
            }
            Ok(())
        })
        .map(files::Installed::keep)
    }
}

fn scaffold(root: &Path, name: &str, app: &str, library: bool) -> Result<()> {
    let mut tree = InitialTree::read(root, name)?;
    const VERSION: &str = "0.1.0";
    let lock = encode_lock(
        root,
        name,
        vec![Resolved {
            name,
            version: VERSION.into(),
            dependencies: vec![],
            sha256: None,
        }],
    )?;
    let mut files = vec![];
    let ignore = super::artifact::gitignore();
    for (file, text) in [
        (".gitignore", ignore.as_str()),
        (
            ".gitattributes",
            "*.pnd text eol=lf\nPanda.lock text eol=lf\nPanda.toml text eol=lf\n",
        ),
    ] {
        let path = root.join(file);
        super::paths::entry(&path)?;
        if files::read(&path)?.is_none() {
            files.push((path, text));
        }
    }

    let src = root.join("src");
    let samples = tree.inputs.files.is_empty();
    let application =
        !library && (samples || tree.inputs.files.contains_key(&src.join("main.pnd")));
    if application {
        check_app_name(root, app)?;
    }
    let mut dirs = CreatedDirectories::default();
    if tree.src.is_none() {
        dirs.create(&src).map_err(|e| Problem::input(&src, e))?;
        tree.src = Some(identity(&src)?);
    }
    let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"{VERSION}\"\n\n");
    if application {
        manifest.push_str(&format!("[app]\nname = {}\n\n", value(app)));
    }
    manifest.push_str("[dependencies]\n");
    files.push((root.join(names::MANIFEST), manifest.as_str()));
    files.push((root.join(names::LOCKFILE), lock.as_str()));
    if samples {
        files.push((src.join("math.pnd"), MATH));
        if !library {
            files.push((src.join("main.pnd"), MAIN));
        }
    }
    let changes: Vec<_> = files
        .iter()
        .map(|(path, text)| Change {
            path,
            original: None,
            text,
        })
        .collect();
    tree.install(name, &changes)?;
    dirs.keep();
    Ok(())
}

#[cfg(test)]
mod publication {
    use super::*;

    #[test]
    fn initialization_rechecks_the_adopted_tree_before_creating_files() {
        for action in [
            "add",
            "remove",
            "replace",
            "edit",
            "nested",
            "reserved",
            "swap_src",
            "swap_root",
            "notes",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("demo");
            let src = root.join("src");
            fs::create_dir_all(&src).unwrap();
            let source = src.join("custom.pnd");
            if matches!(action, "remove" | "replace" | "edit") {
                fs::write(&source, MATH).unwrap();
            }
            let tree = InitialTree::read(&root, "demo").unwrap();
            let other = temp.path().join("other");
            match action {
                "add" => fs::write(&source, MATH).unwrap(),
                "remove" => fs::remove_file(&source).unwrap(),
                "replace" => {
                    fs::copy(&source, &other).unwrap();
                    fs::rename(&other, &source).unwrap();
                }
                "edit" => fs::write(&source, "changed").unwrap(),
                "nested" => fs::write(src.join(names::MANIFEST), "other").unwrap(),
                "reserved" => fs::write(root.join("target"), "other").unwrap(),
                "swap_src" | "swap_root" => {
                    let dir = if action == "swap_src" { &src } else { &root };
                    fs::rename(dir, &other).unwrap();
                    fs::create_dir_all(&src).unwrap();
                }
                "notes" => fs::write(src.join("notes.txt"), "ok").unwrap(),
                _ => unreachable!(),
            }
            let manifest = root.join(names::MANIFEST);
            let paths = [
                root.join(".gitignore"),
                manifest.clone(),
                root.join(names::LOCKFILE),
            ];
            let changes = paths.each_ref().map(|path| Change {
                path,
                original: None,
                text: "planned",
            });
            let result = tree.install("demo", &changes);
            if action == "notes" {
                result.unwrap();
                assert_eq!(fs::read(src.join("notes.txt")).unwrap(), b"ok");
                assert!(manifest.exists());
            } else {
                assert!(result.is_err(), "{action}");
                assert!(paths.iter().all(|path| !path.exists()), "{action}");
                assert!(!other.join(names::MANIFEST).exists());
            }
            for dir in [&root, &src] {
                assert!(fs::read_dir(dir).unwrap().all(|e| {
                    !e.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".panda-stage-")
                }));
            }
        }
    }

    #[test]
    fn a_late_lock_change_cancels_publication_without_rolling_back_another_writer() {
        for (policy, state) in [
            (Lock::Locked, "current"),
            (Lock::Update, "current"),
            (Lock::Update, "stale"),
            (Lock::Update, "missing"),
        ] {
            for action in ["replace", "remove", "edit"] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("demo");
                create(&root, false).unwrap();
                let lock = root.join(names::LOCKFILE);
                let current = fs::read(&lock).unwrap();
                match state {
                    "stale" => fs::write(&lock, "stale").unwrap(),
                    "missing" => fs::remove_file(&lock).unwrap(),
                    _ => (),
                }
                let project = Project::open(&root, Lock::Read).unwrap();
                let plan = project.publication(policy).unwrap();
                let mut observed = None;
                let guards = plan.guards(Some(temp.path())).unwrap();
                let result = plan.apply_then(&guards, || {
                    assert_eq!(fs::read(&lock).unwrap(), current);
                    match action {
                        "replace" => {
                            let other = root.join("other");
                            // Even the same contents cannot replace an initially current lock.
                            let bytes = if state == "current" {
                                current.as_slice()
                            } else {
                                b"other"
                            };
                            fs::write(&other, bytes).unwrap();
                            fs::rename(other, &lock).unwrap();
                        }
                        "remove" => fs::remove_file(&lock).unwrap(),
                        "edit" => fs::write(&lock, "edited").unwrap(),
                        _ => unreachable!(),
                    }
                    observed = Some(Revision::read(&lock).unwrap());
                    plan.verify_current()
                });
                assert!(result.is_err(), "{policy:?}, {state}, {action}");
                if let Some(other) = observed.unwrap() {
                    other.snapshot.verify(&lock).unwrap();
                } else {
                    assert!(!lock.exists());
                }
            }
        }
    }
}
