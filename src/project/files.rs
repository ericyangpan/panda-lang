//! Stage same-directory replacements. Keep the original file mode and check
//! snapshots again just before installation. Never write through a symlink.
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use super::{
    Problem, Result,
    install::{Guards, Snapshot, Staging},
    manifest::Inputs,
    paths,
};

fn open(path: &Path) -> Result<Option<fs::File>> {
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => Err(Problem::input(path, "expected a regular file")),
        Ok(_) => fs::File::open(path)
            .map(Some)
            .map_err(|e| Problem::input(path, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Problem::input(path, e)),
    }
}

fn contents(path: &Path, file: &mut fs::File) -> Result<String> {
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|e| Problem::input(path, e))?;
    Ok(text)
}

pub(super) fn read(path: &Path) -> Result<Option<String>> {
    open(path)?
        .map(|mut file| contents(path, &mut file))
        .transpose()
}

// The text and identity come from the same open file, even if its name is reused.
pub(super) struct Revision {
    pub text: String,
    pub snapshot: Snapshot,
}

impl Revision {
    fn capture(path: &Path, file: fs::File, text: String) -> Result<Self> {
        let handle = same_file::Handle::from_file(file).map_err(|e| Problem::input(path, e))?;
        let snapshot = Snapshot::for_text(path, handle, &text)?;
        Ok(Self { text, snapshot })
    }

    pub fn source(path: &Path, resolved: &Path) -> Result<Self> {
        let mut file = open(resolved)?.ok_or_else(|| Problem::input(path, "file not found"))?;
        let text = super::read_source_text(path, &mut file)?;
        Self::capture(path, file, text)
    }

    pub fn read(path: &Path) -> Result<Option<Self>> {
        let Some(mut file) = open(path)? else {
            return Ok(None);
        };
        let text = contents(path, &mut file)?;
        Self::capture(path, file, text).map(Some)
    }

    pub fn bounded(path: &Path, limit: usize) -> Result<Self> {
        if !paths::required(path)?.is_file() {
            return Err(Problem::input(path, "expected a regular file"));
        }
        let mut file = open(path)?.ok_or_else(|| Problem::input(path, "file not found"))?;
        let mut text = String::new();
        (&mut file)
            .take(limit as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| Problem::input(path, e))?;
        if text.len() > limit {
            return Err(Problem::input(path, format!("file exceeds {limit} bytes")));
        }
        let revision = Self::capture(path, file, text)?;
        if !paths::required(path)?.is_file() || !revision.snapshot.same_file(path)? {
            return Err(Problem::input(path, "input changed while reading"));
        }
        Ok(revision)
    }

    pub fn required(path: &Path) -> Result<Self> {
        Self::read(path)?.ok_or_else(|| Problem::input(path, "file not found"))
    }

    pub fn original(&self) -> (&str, &Snapshot) {
        (&self.text, &self.snapshot)
    }
}

pub(super) struct Change<'a> {
    pub path: &'a Path,
    pub original: Option<(&'a str, &'a Snapshot)>,
    pub text: &'a str,
}

fn stage(
    staging: &Staging,
    id: usize,
    text: &str,
    original: Option<&Snapshot>,
) -> io::Result<PathBuf> {
    let path = staging.path().join(id.to_string());
    let mut file = staging.create_file(&path)?;
    file.write_all(text.as_bytes())?;
    if let Some(original) = original {
        file.set_permissions(original.permissions.clone())?;
    }
    Ok(path)
}

impl Change<'_> {
    fn expected(&self) -> Option<&Snapshot> {
        self.original.map(|(_, snapshot)| snapshot)
    }

    fn unchanged(&self) -> bool {
        self.original.is_some_and(|(text, _)| text == self.text)
    }

    fn verify(&self) -> Result<()> {
        if let Some(original) = self.expected() {
            return original.verify(self.path);
        }
        match self.path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Problem::input(self.path, error)),
            Ok(_) => Err(Problem::input(
                self.path,
                "file appeared during publication",
            )),
        }
    }

    fn rollback(
        &self,
        staging: &Staging,
        guards: &Guards,
        id: usize,
        installed: &Snapshot,
    ) -> Result<()> {
        if let Some((text, original)) = self.original {
            let tmp = stage(staging, id, text, Some(original))
                .map_err(|e| Problem::input(self.path, e))?;
            staging
                .guard(guards)?
                .publish(&tmp, self.path, Some(installed))
                .map(drop)
        } else {
            staging.guard(guards)?.remove_created(self.path, installed)
        }
    }
}

pub(super) struct Batch<'a> {
    pub changes: &'a [Change<'a>],
    pub inputs: Option<&'a Inputs>,
}

impl<'a> Batch<'a> {
    // Replacing one link changes the revision of the others. Even a successful
    // byte-for-byte rollback cannot recreate the original link relationship.
    pub fn check_aliases(&self) -> Result<()> {
        let writes: HashMap<_, _> = self
            .changes
            .iter()
            .filter_map(|change| {
                let (before, revision) = change.original?;
                (before != change.text).then(|| (revision.file_id(), change.path))
            })
            .collect();
        if writes.is_empty() {
            return Ok(());
        }
        let originals = self
            .changes
            .iter()
            .filter_map(|change| Some((change.path, change.expected()?)));
        let inputs = self
            .inputs
            .into_iter()
            .flat_map(|inputs| &inputs.files)
            .map(|(path, file)| (path.as_path(), file));
        for (path, revision) in originals.chain(inputs) {
            if let Some(&target) = writes.get(&revision.file_id())
                && target != path
            {
                return Err(Problem::input(
                    target,
                    format!(
                        "cannot edit the same file also read as '{}'",
                        path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn install(self, validate: impl FnOnce() -> Result<()>) -> Result<Installed<'a>> {
        self.install_with(None, validate, |_| {})
    }

    pub fn install_under(
        self,
        guards: &Guards,
        validate: impl FnOnce() -> Result<()>,
    ) -> Result<Installed<'a>> {
        self.install_with(Some(guards), validate, |_| {})
    }
}

// A caller can publish one last artifact before accepting the text changes.
// Until then every exit path rolls back only the revisions this batch wrote.
#[must_use]
pub(super) struct Installed<'a> {
    changes: &'a [Change<'a>],
    dirs: BTreeMap<&'a Path, Staging>,
    guards: Guards,
    published: Vec<(usize, Snapshot)>,
}

impl Installed<'_> {
    // The private directories stay open for rollback. A tree check must
    // ignore only these exact entries, never every staging-prefixed name.
    pub fn is_staging(&self, path: &Path) -> bool {
        path.parent()
            .and_then(|parent| self.dirs.get(parent))
            .is_some_and(|dir| dir.path().file_name() == path.file_name())
    }

    pub fn keep(mut self) {
        self.published.clear();
    }
}

impl Drop for Installed<'_> {
    fn drop(&mut self) {
        for (index, snapshot) in self.published.iter().rev() {
            let change = &self.changes[*index];
            let dir = &self.dirs[change.path.parent().unwrap()];
            let _ = change.rollback(dir, &self.guards, self.changes.len() + index, snapshot);
        }
    }
}

impl<'a> Batch<'a> {
    fn install_with(
        self,
        held: Option<&Guards>,
        validate: impl FnOnce() -> Result<()>,
        mut published: impl FnMut(usize),
    ) -> Result<Installed<'a>> {
        self.check_aliases()?;
        let changes = self.changes;
        let check_names = || paths::check_batch(changes.iter().map(|change| change.path));
        check_names()?;
        let mut dirs = BTreeMap::new();
        let mut staged = vec![];
        for (i, change) in changes.iter().enumerate() {
            if change.unchanged() {
                continue;
            }
            let parent = change.path.parent().unwrap();
            if let std::collections::btree_map::Entry::Vacant(slot) = dirs.entry(parent) {
                slot.insert(Staging::new(parent)?);
            }
            let tmp = stage(&dirs[parent], i, change.text, change.expected())
                .map_err(|e| Problem::input(change.path, e))?;
            staged.push((i, tmp));
        }
        let guards = match held {
            Some(guards) => guards.clone(),
            None => {
                let inputs = self.inputs.into_iter().flat_map(Inputs::directories);
                let unchanged = changes
                    .iter()
                    .filter(|change| change.unchanged())
                    .filter_map(|change| change.path.parent());
                Guards::acquire(dirs.values().map(Staging::parent), inputs.chain(unchanged))?
            }
        };
        let mut batch = Installed {
            changes,
            dirs,
            guards,
            published: Vec::new(),
        };
        validate()?;
        check_names()?;
        // A no-op is still a precondition. Check the entire batch after
        // acquiring the guards, before replacing even its first file.
        for change in changes {
            change.verify()?;
        }
        if staged.is_empty() {
            return Ok(batch);
        }
        for (i, tmp) in staged {
            let change = &changes[i];
            let dir = batch.dirs[change.path.parent().unwrap()].guard(&batch.guards)?;
            let file = dir.publish(&tmp, change.path, change.expected())?;
            let revision = Snapshot::for_text(change.path, file, change.text)?;
            batch.published.push((i, revision));
            published(i);
        }
        // A sibling can appear after preflight on case-sensitive volumes.
        // One final scan per directory preserves linear batch behaviour.
        check_names()?;
        for change in changes.iter().filter(|change| change.unchanged()) {
            change.verify()?;
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_are_checked_even_when_only_one_input_needs_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, "before").unwrap();
        let original = Revision::required(&path).unwrap();
        let alias = dir.path().join("other");
        for (a, b) in [
            ("after", "before"),
            ("before", "after"),
            ("before", "before"),
        ] {
            let changes = [
                Change {
                    path: &path,
                    original: Some(original.original()),
                    text: a,
                },
                Change {
                    path: &alias,
                    original: Some(original.original()),
                    text: b,
                },
            ];
            assert_eq!(
                Batch {
                    changes: &changes,
                    inputs: None
                }
                .check_aliases()
                .is_ok(),
                a == b
            );
        }
    }

    #[test]
    fn interrupted_batches_only_undo_their_own_revisions() {
        for create in [false, true] {
            for replace_first in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let first = dir.path().join("first");
                if !create {
                    fs::write(&first, "before").unwrap();
                }
                let second = dir.path().join("second");
                fs::write(&second, "old").unwrap();
                let a = Revision::read(&first).unwrap();
                let b = Revision::required(&second).unwrap();
                let changes = [
                    Change {
                        path: &first,
                        original: a.as_ref().map(Revision::original),
                        text: "after",
                    },
                    Change {
                        path: &second,
                        original: Some(b.original()),
                        text: "updated",
                    },
                ];
                let swap = |path: &Path, text: &str| {
                    let tmp = dir.path().join("other");
                    fs::write(&tmp, text).unwrap();
                    fs::rename(tmp, path).unwrap();
                };
                let mut replacement = None;
                let result = Batch {
                    changes: &changes,
                    inputs: None,
                }
                .install_with(
                    None,
                    || Ok(()),
                    |index| {
                        assert_eq!(index, 0);
                        if replace_first {
                            swap(&first, "after");
                            replacement = Some(Revision::required(&first).unwrap());
                        }
                        swap(&second, "old");
                    },
                )
                .map(Installed::keep);
                assert!(result.unwrap_err().rendered.contains("changed"));
                if let Some(other) = replacement {
                    other.snapshot.verify(&first).unwrap();
                } else if create {
                    assert!(!first.exists());
                } else {
                    assert_eq!(fs::read_to_string(&first).unwrap(), "before");
                }
                assert_eq!(fs::read_to_string(&second).unwrap(), "old");
            }
        }
    }

    #[test]
    fn late_sibling_collision_rolls_back_on_case_sensitive_volumes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.panda");
        let alias = dir.path().join("MAIN.PANDA");
        fs::write(&path, "before").unwrap();
        if alias.exists() {
            return;
        }
        let revision = Revision::required(&path).unwrap();
        let change = Change {
            path: &path,
            original: Some(revision.original()),
            text: "after",
        };
        let result = Batch {
            changes: &[change],
            inputs: None,
        }
        .install_with(None, || Ok(()), |_| fs::write(&alias, "other").unwrap())
        .map(Installed::keep);
        assert!(result.unwrap_err().rendered.contains("conflicts"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "before");
        assert_eq!(fs::read_to_string(&alias).unwrap(), "other");
    }
}
