//! Stage same-directory replacements. Keep the original file mode and check
//! snapshots again just before installation. Never write through a symlink.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use super::{
    Problem, Result,
    install::{Mode, Staging},
    paths,
};

pub(super) fn read(path: &Path) -> Result<Option<String>> {
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => Err(Problem::input(path, "expected a regular file")),
        Ok(_) => fs::read_to_string(path)
            .map(Some)
            .map_err(|e| Problem::input(path, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Problem::input(path, e)),
    }
}

pub(super) fn required(path: &Path) -> Result<String> {
    read(path)?.ok_or_else(|| Problem::input(path, "file not found"))
}

pub(super) struct Change<'a> {
    pub path: &'a Path,
    pub original: Option<&'a str>,
    pub text: &'a str,
}

impl Change<'_> {
    fn verify(&self) -> Result<()> {
        if read(self.path)?.as_deref() != self.original {
            return Err(Problem::input(self.path, "file changed since it was read"));
        }
        Ok(())
    }

    fn stage(&self, staging: &Staging, id: usize) -> io::Result<PathBuf> {
        let path = staging.path().join(id.to_string());
        let mut file = fs::File::create_new(&path)?;
        file.write_all(self.text.as_bytes())?;
        if self.original.is_some() {
            file.set_permissions(self.path.metadata()?.permissions())?;
        }
        Ok(path)
    }

    fn install(&self, staging: &Staging, stage: &Path) -> Result<()> {
        self.verify()?;
        let mode = if self.original.is_some() {
            Mode::Replace
        } else {
            Mode::Create
        };
        staging.publish(stage, self.path, mode)
    }
}

pub(super) fn apply(changes: &[Change<'_>]) -> Result<()> {
    let check_names = || paths::check_batch(changes.iter().map(|change| change.path));
    check_names()?;
    let mut dirs = BTreeMap::new();
    let mut staged = vec![];
    for (i, change) in changes.iter().enumerate() {
        change.verify()?;
        if change.original != Some(change.text) {
            let parent = change.path.parent().unwrap();
            if let std::collections::btree_map::Entry::Vacant(slot) = dirs.entry(parent) {
                slot.insert(Staging::new(parent)?);
            }
            let stage = change
                .stage(&dirs[parent], i)
                .map_err(|e| Problem::input(change.path, e))?;
            staged.push((change, parent, stage));
        }
    }
    check_names()?;
    for (i, (change, parent, stage)) in staged.iter().enumerate() {
        if let Err(e) = change.install(&dirs[parent], stage) {
            // Best-effort rollback, leaving any concurrent edits untouched.
            for (done, parent, _) in staged[..i].iter().rev() {
                if let Some(text) = done.original {
                    let undo = Change {
                        path: done.path,
                        original: Some(done.text),
                        text,
                    };
                    if let Ok(tmp) = undo.stage(&dirs[parent], changes.len()) {
                        let _ = undo.install(&dirs[parent], &tmp);
                    }
                } else if read(done.path).ok().flatten().as_deref() == Some(done.text) {
                    let _ = fs::remove_file(done.path);
                }
            }
            return Err(e);
        }
    }
    Ok(())
}
