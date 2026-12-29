//! Resolve a name to one local directory and one checked SemVer version.
//! Only relative paths from the declaring manifest are accepted.
use super::{
    Problem, Project, Result, Source,
    files::{self, Change},
    names::artifact_stem,
};
use icu_properties::{
    CodePointSetData,
    props::{DefaultIgnorableCodePoint, VariationSelector},
};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, InlineTable, Table, value};
use unicode_segmentation::UnicodeSegmentation;

const MAX_PACKAGES_PER_PATH: usize = 64;

// Check directory entries, since an exact lookup can also find a case alias.
fn check_project_filenames(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root).map_err(|e| Problem::input(root, e))? {
        let entry = entry.map_err(|e| Problem::input(root, e))?;
        let name = entry.file_name();
        if let Some(expected) = super::project_filename(&name)
            && name != expected
        {
            return Err(Problem::input(
                &entry.path(),
                format!("expected the exact filename '{expected}'"),
            ));
        }
    }
    Ok(())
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

fn identifier(s: &str) -> bool {
    let mut chars = s.chars();
    s != "_"
        && artifact_stem(s)
        && chars
            .next()
            .is_some_and(|c| c == '_' || unicode_ident::is_xid_start(c))
        && chars.all(unicode_ident::is_xid_continue)
}

fn load_sources(dir: &Path, name: &str) -> Result<Vec<Source>> {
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
    for path in paths {
        if !super::has_source_extension(&path) {
            continue;
        }
        let module = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| identifier(s))
            .ok_or_else(|| Problem::input(&path, "module name must be an identifier"))?;
        sources.push(Source {
            package: name.to_owned(),
            module: module.to_owned(),
            text: files::required(&path)?,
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
    ) -> Result<usize> {
        let dir = path.canonicalize().map_err(|e| Problem::input(path, e))?;
        check_project_filenames(path)?;
        let manifest_path = path.join("Panda.toml");
        let fail = |msg: String| Problem::input(&manifest_path, msg);
        let text;
        let manifest: Manifest = toml_edit::de::from_str(match proposed {
            Some(s) => s,
            None => {
                text = files::required(&manifest_path)?;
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
            return Err(fail(format!("invalid package name '{name}'")));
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
            if spec.path.is_empty() || !Path::new(&spec.path).is_relative() || !identifier(dep) {
                return Err(fail(format!(
                    "expected a package name and a relative path for '{dep}'"
                )));
            }
            let child_height = self.visit(
                &path.join(&spec.path),
                None,
                Some((dep, &spec.version)),
                stack,
            )?;
            height = height.max(1 + child_height);
        }
        stack.pop();
        let sources = load_sources(path, &name)?;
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
        let mut project = Self {
            root: root.to_owned(),
            name: String::new(),
            packages: BTreeMap::new(),
            sources: vec![],
        };
        project.visit(root, proposed, None, &mut vec![])?;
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
            let path = root.join("Panda.lock");
            let original = files::read(&path)?;
            let text = project.lock_text()?;
            if policy == Lock::Locked {
                if original.as_deref() != Some(text.as_str()) {
                    return Err(Problem::input(
                        &path,
                        "missing or stale lockfile, run 'panda pkg lock' to review a new resolution",
                    ));
                }
            } else {
                files::apply(&[Change {
                    path: &path,
                    original: original.as_deref(),
                    text: &text,
                }])?;
            }
        }
        Ok(project)
    }
}

/// Change a dependency only after resolving the proposed graph. Preserve
/// comments and unrelated keys in the existing manifest.
pub fn edit_dependency(root: &Path, name: &str, add: Option<(&str, &str)>) -> Result<()> {
    let path = root.join("Panda.toml");
    let fail = |msg: String| Problem::input(&path, msg);
    if !identifier(name) {
        return Err(fail(format!("invalid package name '{name}'")));
    }
    let original = files::required(&path)?;
    let mut doc = original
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
        spec.insert("path", path.into());
        spec.insert("version", version.into());
        deps.insert(name, value(spec));
    } else if deps.remove(name).is_none() {
        return Err(fail(format!("unknown dependency '{name}'")));
    }
    let text = doc.to_string();
    let project = Project::resolve(root, Some(&text))?;
    let lock = root.join("Panda.lock");
    let previous = files::read(&lock)?;
    files::apply(&[
        Change {
            path: &path,
            original: Some(&original),
            text: &text,
        },
        Change {
            path: &lock,
            original: previous.as_deref(),
            text: &project.lock_text()?,
        },
    ])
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
    .map_err(|e| Problem::input(&root.join("Panda.lock"), e))
}

fn package_name(app: &str) -> String {
    let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let selectors = CodePointSetData::new::<VariationSelector>();
    // Classify whole emoji sequences before dropping invisible joiners.
    // Other default-ignorables must not hide a case boundary or erase a letter.
    let mut visible = String::new();
    for cluster in app.graphemes(true) {
        if cluster.chars().any(|c| {
            selectors.contains(c) || (!ignorable.contains(c) && !unicode_ident::is_xid_continue(c))
        }) {
            visible.push(' ');
        } else {
            visible.extend(cluster.chars().filter(|&c| !ignorable.contains(c)));
        }
    }
    let mut package = String::new();
    let mut previous: Option<char> = None;
    let mut clusters = visible.graphemes(true).peekable();
    while let Some(cluster) = clusters.next() {
        let first = cluster.chars().next().unwrap();
        if matches!(first, '_' | ' ') {
            previous = None;
            continue;
        }
        // Only adjacent clusters count. Split HTTP|Client and v2|API,
        // but keep UTF8parser together.
        let boundary = match previous {
            None => !package.is_empty(),
            Some(prev) => {
                first.is_uppercase()
                    && (prev.is_lowercase()
                        || prev.is_numeric()
                        || clusters
                            .peek()
                            .is_some_and(|next| next.starts_with(char::is_lowercase)))
            }
        };
        if boundary {
            package.push('_');
        }
        package.push_str(cluster);
        previous = Some(first);
    }
    if visible.starts_with('_') {
        package.insert(0, '_');
    }
    package.to_lowercase()
}

fn names(dir: &Path) -> Result<(&str, String)> {
    let invalid = || {
        Problem::input(
            dir,
            "expected a directory name that yields a package identifier",
        )
    };
    let app = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(invalid)?;
    let package = package_name(app);
    if !identifier(&package) {
        return Err(invalid());
    }
    Ok((app, package))
}

pub fn create(root: &Path, library: bool) -> Result<()> {
    let (app, package) = names(root)?;
    if !library {
        check_app_name(root, app)?;
    }
    fs::create_dir(root).map_err(|e| Problem::input(root, e))?;
    scaffold(root, &package, app, library)
}

/// Create a directory or adopt an existing source tree.
pub fn init(root: &Path, library: bool) -> Result<()> {
    if !root.try_exists().map_err(|e| Problem::input(root, e))? {
        return create(root, library);
    }
    let dir = root.canonicalize().map_err(|e| Problem::input(root, e))?;
    if !dir.is_dir() {
        return Err(Problem::input(root, "expected an existing directory"));
    }
    let (app, package) = names(&dir)?;
    scaffold(root, &package, app, library)
}

fn scaffold(root: &Path, name: &str, app: &str, library: bool) -> Result<()> {
    check_project_filenames(root)?;
    for file in ["Panda.toml", "Panda.lock"] {
        let path = root.join(file);
        if files::read(&path)?.is_some() {
            return Err(Problem::input(&path, "already exists"));
        }
    }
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
    for (file, text) in [
        (".gitignore", "/target/\n"),
        (
            ".gitattributes",
            "*.pnd text eol=lf\nPanda.lock text eol=lf\nPanda.toml text eol=lf\n",
        ),
    ] {
        let path = root.join(file);
        if files::read(&path)?.is_none() {
            files.push((path, text));
        }
    }

    let src = root.join("src");
    let created = !src.try_exists().map_err(|e| Problem::input(&src, e))?;
    let sources = if created {
        vec![]
    } else {
        load_sources(root, name)?
    };
    let application =
        !library && (sources.is_empty() || sources.iter().any(|s| s.module == "main"));
    if application {
        check_app_name(root, app)?;
    }
    if created {
        fs::create_dir(&src).map_err(|e| Problem::input(&src, e))?;
    }
    let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"{VERSION}\"\n\n");
    if application {
        manifest.push_str(&format!("[app]\nname = {}\n\n", value(app)));
    }
    manifest.push_str("[dependencies]\n");
    files.push((root.join("Panda.toml"), manifest.as_str()));
    files.push((root.join("Panda.lock"), lock.as_str()));
    if sources.is_empty() {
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
    let result = files::apply(&changes);
    if created && result.is_err() {
        let _ = fs::remove_dir(src);
    }
    result
}
