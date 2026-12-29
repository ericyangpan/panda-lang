//! Stage same-directory replacements. Keep the original file mode and check
//! snapshots again just before installation. Never write through a symlink.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process,
};

use super::{Problem, Result};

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

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Change<'_> {
    fn verify(&self) -> Result<()> {
        super::paths::entry(self.path)?;
        if read(self.path)?.as_deref() != self.original {
            return Err(Problem::input(self.path, "file changed since it was read"));
        }
        Ok(())
    }

    fn stage(&self, id: usize) -> io::Result<Stage> {
        let path = self
            .path
            .with_file_name(format!(".panda-edit-{}-{id}.tmp", process::id()));
        let mut file = fs::File::create_new(&path)?;
        let stage = Stage(path);
        file.write_all(self.text.as_bytes())?;
        if self.original.is_some() {
            file.set_permissions(self.path.metadata()?.permissions())?;
        }
        Ok(stage)
    }

    fn install(&self, stage: &Stage) -> Result<()> {
        self.verify()?;
        let result = if self.original.is_none() {
            fs::hard_link(&stage.0, self.path)
        } else {
            fs::rename(&stage.0, self.path)
        };
        result.map_err(|e| Problem::input(self.path, e))
    }
}

pub(super) fn apply(changes: &[Change<'_>]) -> Result<()> {
    let mut staged = vec![];
    for (i, change) in changes.iter().enumerate() {
        change.verify()?;
        if change.original != Some(change.text) {
            let stage = change
                .stage(i)
                .map_err(|e| Problem::input(change.path, e))?;
            staged.push((change, stage));
        }
    }
    for (i, (change, stage)) in staged.iter().enumerate() {
        if let Err(e) = change.install(stage) {
            // Best-effort rollback, leaving any concurrent edits untouched.
            for (done, _) in staged[..i].iter().rev() {
                if let Some(text) = done.original {
                    let undo = Change {
                        path: done.path,
                        original: Some(done.text),
                        text,
                    };
                    if let Ok(tmp) = undo.stage(changes.len()) {
                        let _ = undo.install(&tmp);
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
