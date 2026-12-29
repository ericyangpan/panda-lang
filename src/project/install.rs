//! Installation shared by project edits and generated artifacts. Every
//! replacement and rollback checks the originally observed revision.
use super::{Problem, Result, paths};
use same_file::Handle;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::{TempDir, TempPath};

pub(super) fn identity(path: &Path) -> Result<Handle> {
    Handle::from_path(path).map_err(|e| Problem::input(path, e))
}

// Keep the identities of newly created directories until their files are in
// place. Never recursively delete entries or remove a replacement directory.
#[derive(Default)]
pub(super) struct CreatedDirectories(Vec<(PathBuf, Handle)>);

impl CreatedDirectories {
    pub fn create(&mut self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)?;
        self.0.push((path.to_owned(), Handle::from_path(path)?));
        Ok(())
    }

    pub fn keep(mut self) {
        self.0.clear();
    }
}

impl Drop for CreatedDirectories {
    fn drop(&mut self) {
        while let Some((path, handle)) = self.0.pop() {
            if path.symlink_metadata().is_ok_and(|m| m.is_dir())
                && identity(&path).is_ok_and(|current| current == handle)
            {
                let _ = fs::remove_dir(path);
            }
        }
    }
}

// Unix batches must work even when the file count exceeds the descriptor limit.
// On Windows keep the native handle for a stable volume and file index.
#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    #[cfg(unix)]
    id: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    file: Handle,
    length: u64,
    modified: Option<SystemTime>,
    pub permissions: fs::Permissions,
    digest: [u8; 32],
}

impl Snapshot {
    fn capture(file: Handle, digest: [u8; 32]) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let meta = file.as_file().metadata()?;
        Ok(Self {
            #[cfg(unix)]
            id: (meta.dev(), meta.ino()),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
            #[cfg(not(unix))]
            file,
            length: meta.len(),
            modified: meta.modified().ok(),
            permissions: meta.permissions(),
            digest,
        })
    }

    pub fn same_file(&self, path: &Path) -> Result<bool> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.metadata().map_err(|e| Problem::input(path, e))?;
            Ok(self.id == (meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        Ok(identity(path)? == self.file)
    }

    pub fn for_text(path: &Path, file: Handle, text: &str) -> Result<Self> {
        Self::capture(file, Sha256::digest(text.as_bytes()).into())
            .map_err(|e| Problem::input(path, e))
    }

    pub fn read(path: &Path) -> Result<Self> {
        let fail = |e| Problem::input(path, e);
        if !path.symlink_metadata().map_err(fail)?.is_file() {
            return Err(Problem::input(path, "expected a regular file"));
        }
        let mut file = Handle::from_file(fs::File::open(path).map_err(fail)?).map_err(fail)?;
        let mut hash = Sha256::new();
        io::copy(file.as_file_mut(), &mut hash).map_err(fail)?;
        Self::capture(file, hash.finalize().into()).map_err(fail)
    }

    pub fn verify(&self, path: &Path) -> Result<()> {
        if Self::read(path)? != *self {
            return Err(Problem::input(path, "file changed since it was read"));
        }
        Ok(())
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

    fn check_parent(&self, dest: &Path) -> Result<()> {
        if self.parent != identity(paths::directory(dest.parent().unwrap()))? {
            return Err(Problem::input(dest, "destination directory changed"));
        }
        Ok(())
    }

    pub fn remove_created(&self, dest: &Path, installed: &Snapshot) -> Result<()> {
        self.check_parent(dest)?;
        installed.verify(dest)?;
        fs::remove_file(dest).map_err(|e| Problem::input(dest, e))
    }

    // Return the actual published handle, including on exclusive-copy volumes.
    // A later lookup by name could identify a different writer's file.
    pub fn publish(
        &self,
        stage: &Path,
        dest: &Path,
        expected: Option<&Snapshot>,
    ) -> Result<Handle> {
        self.check_parent(dest)?;
        let fail = |e| Problem::input(dest, e);
        if self.original != identity(self.path())?
            || stage.parent() != Some(self.path())
            || !stage.symlink_metadata().map_err(fail)?.is_file()
        {
            return Err(Problem::input(dest, "staging file or directory changed"));
        }
        let file = identity(stage)?;
        if let Some(original) = expected {
            original.verify(dest)?;
            fs::rename(stage, dest).map_err(fail)?;
            Ok(file)
        } else {
            create(stage, dest, file).map_err(fail)
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !identity(self.path()).is_ok_and(|actual| actual == self.original) {
            self.dir.disable_cleanup(true);
        }
    }
}

fn create(stage: &Path, dest: &Path, file: Handle) -> io::Result<Handle> {
    // tempfile uses a no-replace move where supported, with a hard-link
    // implementation on some Unix filesystems. Neither is required.
    match TempPath::try_from_path(stage)?.persist_noclobber(dest) {
        Ok(()) => Ok(file),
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
) -> io::Result<Handle> {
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
    result.map(|()| file)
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
