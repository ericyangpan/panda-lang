//! Stage same-directory replacements. Keep the original file mode and check
//! snapshots again just before installation. Never write through a symlink.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use super::{
    Problem, Result,
    install::{Snapshot, Staging},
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

pub(super) fn required(path: &Path) -> Result<String> {
    read(path)?.ok_or_else(|| Problem::input(path, "file not found"))
}

// The text and identity come from the same open file, even if its name is reused.
pub(super) struct Revision {
    pub text: String,
    pub snapshot: Snapshot,
}

impl Revision {
    pub fn read(path: &Path) -> Result<Option<Self>> {
        let Some(mut file) = open(path)? else {
            return Ok(None);
        };
        let text = contents(path, &mut file)?;
        let handle = same_file::Handle::from_file(file).map_err(|e| Problem::input(path, e))?;
        let snapshot = Snapshot::for_text(path, handle, &text)?;
        Ok(Some(Self { text, snapshot }))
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
    let mut file = fs::File::create_new(&path)?;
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

    fn rollback(&self, staging: &Staging, id: usize, installed: &Snapshot) -> Result<()> {
        if let Some((text, original)) = self.original {
            let tmp = stage(staging, id, text, Some(original))
                .map_err(|e| Problem::input(self.path, e))?;
            staging.publish(&tmp, self.path, Some(installed)).map(drop)
        } else {
            staging.remove_created(self.path, installed)
        }
    }
}

pub(super) fn apply(changes: &[Change<'_>]) -> Result<()> {
    apply_then(changes, || Ok(()))
}

// The final operation (for builds, publishing the binary) is part of the
// failure boundary. A failure there also rolls back the text changes.
pub(super) fn apply_then(
    changes: &[Change<'_>],
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    apply_with(changes, |_| {}, finish)
}

fn apply_with(
    changes: &[Change<'_>],
    mut published: impl FnMut(usize),
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let check_names = || paths::check_batch(changes.iter().map(|change| change.path));
    check_names()?;
    let mut dirs = BTreeMap::new();
    let mut staged = vec![];
    for (i, change) in changes.iter().enumerate() {
        if let Some((text, original)) = change.original {
            original.verify(change.path)?;
            if text == change.text {
                continue;
            }
        }
        let parent = change.path.parent().unwrap();
        if let std::collections::btree_map::Entry::Vacant(slot) = dirs.entry(parent) {
            slot.insert(Staging::new(parent)?);
        }
        let tmp = stage(&dirs[parent], i, change.text, change.expected())
            .map_err(|e| Problem::input(change.path, e))?;
        staged.push((change, parent, tmp));
    }
    if staged.is_empty() {
        return finish();
    }
    check_names()?;
    let mut installed = Vec::new();
    let result = (|| {
        for (i, (change, parent, tmp)) in staged.iter().enumerate() {
            let file = dirs[*parent].publish(tmp, change.path, change.expected())?;
            installed.push(Snapshot::for_text(change.path, file, change.text)?);
            published(i);
        }
        // A sibling can appear after preflight on case-sensitive volumes.
        // One final scan per directory preserves linear batch behaviour.
        check_names()?;
        finish()
    })();
    if result.is_err() {
        for (i, snapshot) in installed.iter().enumerate().rev() {
            let (change, parent, _) = &staged[i];
            // Best effort, never restore over another writer's replacement.
            let _ = change.rollback(&dirs[*parent], changes.len() + i, snapshot);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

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
                let result = apply_with(
                    &changes,
                    |index| {
                        assert_eq!(index, 0);
                        if replace_first {
                            swap(&first, "after");
                            replacement = Some(Revision::required(&first).unwrap());
                        }
                        swap(&second, "old");
                    },
                    || Ok(()),
                );
                assert!(result.unwrap_err().rendered.contains("changed"));
                if let Some(other) = replacement {
                    other.snapshot.verify(&first).unwrap();
                } else if create {
                    assert!(!first.exists());
                } else {
                    assert_eq!(required(&first).unwrap(), "before");
                }
                assert_eq!(required(&second).unwrap(), "old");
            }
        }
    }

    #[test]
    fn late_sibling_collision_rolls_back_on_case_sensitive_volumes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.pnd");
        let alias = dir.path().join("MAIN.PND");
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
        let result = apply_with(
            &[change],
            |_| fs::write(&alias, "other").unwrap(),
            || Ok(()),
        );
        assert!(result.unwrap_err().rendered.contains("conflicts"));
        assert_eq!(required(&path).unwrap(), "before");
        assert_eq!(required(&alias).unwrap(), "other");
    }
}
