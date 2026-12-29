//! Installation shared by project edits and generated artifacts. The caller
//! decides whether replacement is permitted and verifies its original snapshot.
use super::{Problem, Result, paths};
use same_file::Handle;
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path, time::SystemTime};
use tempfile::{TempDir, TempPath};

pub(super) fn identity(path: &Path) -> Result<Handle> {
    Handle::from_path(path).map_err(|e| Problem::input(path, e))
}

// Keep an open handle to distinguish replacement from in-place editing.
// The digest also detects same-size edits on coarse timestamp filesystems.
#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    pub file: Handle,
    length: u64,
    modified: Option<SystemTime>,
    digest: [u8; 32],
}

impl Snapshot {
    pub fn read(path: &Path) -> Result<Self> {
        let fail = |e| Problem::input(path, e);
        let mut file = fs::File::open(path).map_err(fail)?;
        let meta = file.metadata().map_err(fail)?;
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash).map_err(fail)?;
        Ok(Self {
            file: Handle::from_file(file).map_err(fail)?,
            length: meta.len(),
            modified: meta.modified().ok(),
            digest: hash.finalize().into(),
        })
    }
}

/// One private staging directory per parent, even for a large edit batch.
pub(super) struct Staging {
    dir: TempDir,
    parent: Handle,
    original: Handle,
}

impl Staging {
    pub fn new(parent: &Path) -> Result<Self> {
        let parent = paths::directory(parent);
        let fail = |e| Problem::input(parent, e);
        let resolved = parent.canonicalize().map_err(fail)?;
        let dir = tempfile::Builder::new()
            .prefix(".panda-stage-")
            .tempdir_in(&resolved)
            .map_err(fail)?;
        Ok(Self {
            parent: identity(&resolved)?,
            original: identity(dir.path())?,
            dir,
        })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn publish(&self, stage: &Path, dest: &Path, mode: Mode) -> Result<()> {
        let fail = |e| Problem::input(dest, e);
        if self.original != identity(self.path())?
            || self.parent != identity(paths::directory(dest.parent().unwrap()))?
            || stage.parent() != Some(self.path())
            || !stage.symlink_metadata().map_err(fail)?.is_file()
        {
            return Err(Problem::input(dest, "staging file or directory changed"));
        }
        match mode {
            Mode::Replace => fs::rename(stage, dest),
            Mode::Create => create(stage, dest),
        }
        .map_err(fail)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !identity(self.path()).is_ok_and(|actual| actual == self.original) {
            self.dir.disable_cleanup(true);
        }
    }
}

pub(super) enum Mode {
    Create,
    Replace,
}

fn create(stage: &Path, dest: &Path) -> io::Result<()> {
    // tempfile uses a no-replace move where supported, with a hard-link
    // implementation on some Unix filesystems. Neither is required.
    match TempPath::try_from_path(stage)?.persist_noclobber(dest) {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
            ) =>
        {
            let mut source = fs::File::open(&e.path)?;
            let permissions = source.metadata()?.permissions();
            copy_new(&mut source, dest, permissions)
        }
        Err(e) => Err(e.error),
    }
}

// Exclusive creation preserves no-clobber semantics but permits readers to
// see the file during the copy. Only clean up a file we still own.
fn copy_new(
    source: &mut impl io::Read,
    dest: &Path,
    permissions: fs::Permissions,
) -> io::Result<()> {
    let mut file = Handle::from_file(fs::File::create_new(dest)?)?;
    let result = io::copy(source, file.as_file_mut()).and_then(|_| {
        if file.as_file().metadata()?.permissions() != permissions {
            file.as_file().set_permissions(permissions)?;
        }
        Ok(())
    });
    if result.is_err() && Handle::from_path(dest).is_ok_and(|current| current == file) {
        let _ = fs::remove_file(dest);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn exclusive_copy_preserves_permissions_and_never_clobbers() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("program");
        let source = dir.path().join("source");
        fs::write(&source, "new").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&source, fs::Permissions::from_mode(0o751)).unwrap();
        }
        let permissions = source.metadata().unwrap().permissions();
        copy_new(&mut &b"new"[..], &dest, permissions.clone()).unwrap();
        assert_eq!(fs::metadata(&dest).unwrap().permissions(), permissions);
        let err = copy_new(&mut &b"other"[..], &dest, permissions).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(dest).unwrap(), b"new");
    }

    #[test]
    fn failed_copy_removes_only_its_own_partial_file() {
        struct Fail;
        impl Read for Fail {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("interrupted producer"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partial");
        let mut input = (&b"first"[..]).chain(Fail);
        let permissions = dir.path().metadata().unwrap().permissions();
        assert!(copy_new(&mut input, &path, permissions).is_err());
        assert!(!path.exists());
    }
}
