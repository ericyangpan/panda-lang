//! Pinned Git sources. Resolution validates a local snapshot without invoking Git.
mod objects;

use super::{Dependency, Inputs, Lock, Manifest, Problem, Project, Result, Revision, names, tree};
use crate::project::{install::CreatedDirectories, layout, paths};
use semver::VersionReq;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

const STORE: &str = "vendor";
const RECEIPT: &str = ".panda-source";

#[derive(Clone, Copy)]
pub(super) struct Pin<'a> {
    pub git: &'a str,
    pub rev: &'a str,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Origin {
    git: String,
    rev: String,
    tree_sha256: String,
}

impl Dependency {
    pub(super) fn pin(&self, path: &Path) -> Result<Option<Pin<'_>>> {
        match (&self.path, &self.git, &self.rev) {
            (Some(_), None, None) => Ok(None),
            (None, Some(git), Some(rev)) => {
                let pin = Pin { git, rev };
                pin.validate(path)?;
                Ok(Some(pin))
            }
            _ => Err(Problem::input(
                path,
                "expected either path or both git and rev for each dependency",
            )),
        }
    }
}

pub(super) fn nested(path: &Path) -> Problem {
    Problem::input(
        path,
        "a Git package must contain its dependencies, use 'panda pkg pack --source'",
    )
}

// Check every prefix before resolving any path on disk. A downloaded manifest
// cannot select a sibling checkout, or even inspect a directory outside its own.
fn local_path(from: &Path, relative: &str) -> Result<PathBuf> {
    let invalid = || {
        Problem::input(
            from,
            "dependency path leaves the Git package or uses a reserved name",
        )
    };
    if relative.is_empty() || relative.contains([':', '\\']) {
        return Err(invalid());
    }
    let mut path = from.to_owned();
    for part in Path::new(relative).components() {
        match part {
            Component::CurDir => (),
            Component::ParentDir if path.pop() => (),
            Component::Normal(name)
                if name
                    .to_str()
                    .is_some_and(|s| !s.starts_with('.') && names::portable_filename(s)) =>
            {
                path.push(name)
            }
            _ => return Err(invalid()),
        }
    }
    Ok(path)
}

pub(super) fn inside(root: &Path, from: &Path, relative: &str) -> Result<PathBuf> {
    let child = local_path(
        from.strip_prefix(root)
            .map_err(|e| Problem::input(from, e))?,
        relative,
    )?;
    let mut current = root.to_owned();
    for part in child.components() {
        current.push(part);
        layout::plain_directory(&current, paths::required(&current)?)?;
    }
    Ok(current)
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn present(path: &Path) -> Result<bool> {
    let Some(kind) = paths::entry(path)? else {
        return Ok(false);
    };
    layout::plain_directory(path, kind)?;
    Ok(true)
}

impl Pin<'_> {
    fn validate(self, path: &Path) -> Result<()> {
        if !matches!(self.rev.len(), 40 | 64)
            || !self
                .rev
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Problem::input(
                path,
                "expected a full lowercase Git commit ID (40 or 64 hex digits)",
            ));
        }
        let valid = if self.git.starts_with("https://") {
            crate::transport::valid_url(self.git) && !self.git.contains('?')
        } else {
            !self.git.is_empty()
                && !self.git.starts_with(['/', '-'])
                && !self.git.contains([':', '\\'])
                && !self.git.chars().any(char::is_control)
                && self
                    .git
                    .split('/')
                    .all(|s| matches!(s, "." | "..") || names::portable_filename(s))
        };
        if !valid {
            return Err(Problem::input(
                path,
                "expected a credential-free HTTPS Git URL or a relative repository directory",
            ));
        }
        Ok(())
    }

    fn key(self) -> Sha256 {
        let mut hash = Sha256::new();
        hash_field(&mut hash, self.git.as_bytes());
        hash_field(&mut hash, self.rev.as_bytes());
        hash
    }

    fn directory(self, root: &Path) -> PathBuf {
        root.join(STORE)
            .join(format!("panda-{:x}", self.key().finalize()))
    }

    pub(super) fn cached(self, root: &Path) -> Result<PathBuf> {
        let dir = self.directory(root);
        if !layout::real_directory(&root.join(STORE))? || !present(&dir)? {
            return Err(Problem::input(
                &dir,
                "missing pinned Git package, run 'panda pkg fetch' in the declaring project",
            ));
        }
        Ok(dir)
    }

    fn digest<'a>(self, files: impl Iterator<Item = (&'a Path, [u8; 32])>) -> String {
        let mut hash = self.key();
        let entries: BTreeMap<_, _> = files
            .map(|(path, digest)| (path.to_string_lossy().replace('\\', "/"), digest))
            .collect();
        for (name, digest) in entries {
            hash_field(&mut hash, name.as_bytes());
            hash.update(digest);
        }
        format!("{:x}", hash.finalize())
    }

    pub(super) fn verify(self, dir: &Path, inputs: &mut Inputs) -> Result<Origin> {
        let receipt = dir.join(RECEIPT);
        let tree_sha256 = self.digest(inputs.files.iter().filter_map(|(path, snapshot)| {
            let local = path.strip_prefix(dir).ok()?;
            (local != Path::new(RECEIPT)).then(|| (local, snapshot.digest()))
        }));
        paths::required(&receipt)?;
        if inputs.read(&receipt)? != format!("{tree_sha256}\n") {
            return Err(Problem::input(
                dir,
                "pinned Git package changed, move the modified directory aside and run 'panda pkg fetch'",
            ));
        }
        Ok(Origin {
            git: self.git.into(),
            rev: self.rev.into(),
            tree_sha256,
        })
    }

    pub(super) fn acquire(
        self,
        root: &Path,
        name: &str,
        requirement: &str,
        expected: Option<&Origin>,
        original: &Revision,
    ) -> Result<()> {
        let manifest = root.join(names::MANIFEST);
        self.validate(&manifest)?;
        if !names::identifier(name) {
            return Err(Problem::input(&manifest, "invalid dependency name"));
        }
        let version: VersionReq = requirement
            .parse()
            .map_err(|e| Problem::input(&manifest, e))?;
        let store = root.join(STORE);
        let destination = self.directory(root);
        let verify = || original.snapshot.verify(&manifest);
        let check = |staged: &Path| {
            let project = Project::resolve_within(staged, None, Some(staged))?;
            let found = &project.packages[&project.name].version;
            if project.name != name || !version.matches(found) {
                return Err(Problem::input(
                    &destination,
                    format!("expected {name} {version}, found {} {found}", project.name),
                ));
            }
            project.checked_index(None)?;
            Ok(())
        };
        if layout::real_directory(&store)? && present(&destination)? {
            // Resolution checks the local receipt with the entire graph.
            return Ok(());
        }
        verify()?;
        let mut files = objects::read(root, self)?;
        let digest = self.digest(
            files
                .iter()
                .map(|(path, text)| (path.as_path(), Sha256::digest(text.as_bytes()).into())),
        );
        if expected.is_some_and(|origin| origin.tree_sha256 != digest) {
            return Err(Problem::input(
                &manifest,
                "Git content differs from Panda.lock",
            ));
        }
        files.insert(RECEIPT.into(), format!("{digest}\n"));
        files.insert(".gitattributes".into(), "* -text\n".into());
        let mut dirs = CreatedDirectories::default();
        if !layout::real_directory(&store)? {
            dirs.create(&store).map_err(|e| Problem::input(&store, e))?;
        }
        tree::install(
            &destination,
            &files,
            None,
            || {
                dirs.verify()?;
                verify()
            },
            check,
        )?;
        dirs.keep();
        Ok(())
    }
}

#[derive(Deserialize)]
struct Locked {
    root: String,
    format: u32,
    package: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    source: Option<Origin>,
}

/// Only fetch the explicit pins in this manifest. Validate a locked request
/// before any repository access, then verify the full resolution afterward.
pub fn fetch_dependencies(root: &Path, locked: bool) -> Result<()> {
    layout::package_directory(root)?;
    paths::check_directory(root)?;
    let path = root.join(names::MANIFEST);
    let original = Revision::required(&path)?;
    let manifest: Manifest =
        toml_edit::de::from_str(&original.text).map_err(|e| Problem::input(&path, e))?;
    let lockfile = root.join(names::LOCKFILE);
    let lock = if locked {
        let text = Revision::required(&lockfile)?.text;
        let lock: Locked =
            toml_edit::de::from_str(&text).map_err(|e| Problem::input(&lockfile, e))?;
        if lock.root != manifest.package.name || lock.format != 1 {
            return Err(Problem::input(
                &lockfile,
                "expected a matching format 1 lockfile",
            ));
        }
        Some(lock)
    } else {
        None
    };
    let mut requests = vec![];
    for (name, dep) in &manifest.dependencies {
        let Some(pin) = dep.pin(&path)? else { continue };
        let expected = if let Some(lock) = &lock {
            Some(
                lock.package
                    .iter()
                    .find(|entry| &entry.name == name)
                    .and_then(|entry| entry.source.as_ref())
                    .filter(|origin| origin.git == pin.git && origin.rev == pin.rev)
                    .ok_or_else(|| {
                        Problem::input(&lockfile, format!("missing or stale Git pin for '{name}'"))
                    })?,
            )
        } else {
            None
        };
        requests.push((pin, name, dep, expected));
    }
    for (pin, name, dep, expected) in requests {
        pin.acquire(root, name, &dep.version, expected, &original)?;
    }
    original.snapshot.verify(&path)?;
    Project::open(root, if locked { Lock::Locked } else { Lock::Update })?;
    Ok(())
}
