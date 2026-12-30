//! Installation shared by project edits and generated artifacts. Every
//! replacement and rollback checks the originally observed revision.
mod entry;
mod guard;
#[cfg(test)]
pub(super) mod timing;

use super::{Problem, Result, paths};
use entry::Entry;
use same_file::Handle;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};
use tempfile::TempDir;

pub(super) fn identity(path: &Path) -> Result<Handle> {
    Handle::from_path(path).map_err(|e| Problem::input(path, e))
}

// Keep the identities of newly created directories until their files are in
// place. Never recursively delete entries or remove a replacement directory.
#[derive(Default)]
pub(super) struct CreatedDirectories(Vec<Created>);

struct Created {
    path: PathBuf,
    parent: Handle,
    directory: Handle,
}

impl CreatedDirectories {
    pub fn create(&mut self, path: &Path) -> io::Result<&Handle> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let dir = paths::directory(path.parent().unwrap());
        let resolved = dir.canonicalize()?;
        let parent = Handle::from_path(&resolved)?;
        let bound = resolved.join(name);
        let entry = Entry::new(&parent, &bound)?;
        entry.create_dir()?;
        let directory = entry.directory()?;
        self.0.push(Created {
            path: bound,
            parent,
            directory,
        });
        let created = &self.0.last().unwrap().directory;
        if Handle::from_path(path)? != *created {
            return Err(io::Error::other("directory changed during creation"));
        }
        Ok(created)
    }

    pub fn verify(&self) -> Result<()> {
        for created in &self.0 {
            if identity(&created.path)? != created.directory {
                return Err(Problem::input(&created.path, "output directory changed"));
            }
        }
        Ok(())
    }

    pub fn keep(mut self) {
        self.0.clear();
    }
}

impl Drop for CreatedDirectories {
    fn drop(&mut self) {
        while let Some(created) = self.0.pop() {
            if let Ok(entry) = Entry::new(&created.parent, &created.path)
                && entry
                    .directory()
                    .is_ok_and(|current| current == created.directory)
            {
                let _ = entry.remove_dir();
            }
        }
    }
}

// FAT file numbers can be recycled together with both timestamps on unlink.
// Keep the cluster allocated for the lifetime of the snapshot on those volumes.
// Ordinary source trees need no descriptor per file and Windows replacements
// must be able to close the old file.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn recycles_ids(file: &fs::File) -> io::Result<bool> {
    let volume = rustix::fs::fstatfs(file)?;
    #[cfg(target_os = "macos")]
    {
        let name = volume.f_fstypename.map(|c| c as u8);
        Ok(matches!(
            name.split(|&c| c == 0).next(),
            Some(b"msdos" | b"exfat")
        ))
    }
    #[cfg(target_os = "linux")]
    {
        // MSDOS_SUPER_MAGIC and EXFAT_SUPER_MAGIC from linux/magic.h.
        Ok(matches!(volume.f_type, 0x4d44 | 0x2011_bab0))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    retained: Option<Handle>,
    #[cfg(any(unix, windows))]
    id: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    created: Option<u64>,
    #[cfg(not(any(unix, windows)))]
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
        #[cfg(windows)]
        let info = winapi_util::file::information(file.as_file())?;
        Ok(Self {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            retained: recycles_ids(file.as_file())?.then_some(file),
            #[cfg(unix)]
            id: (meta.dev(), meta.ino()),
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
            #[cfg(windows)]
            id: (info.volume_serial_number(), info.file_index()),
            #[cfg(windows)]
            created: info.creation_time(),
            #[cfg(not(any(unix, windows)))]
            file,
            length: meta.len(),
            modified: meta.modified().ok(),
            permissions: meta.permissions(),
            digest,
        })
    }

    // File identity alone groups hard links, independently of contents.
    pub fn file_id(&self) -> impl Eq + std::hash::Hash + '_ {
        #[cfg(any(unix, windows))]
        {
            self.id
        }
        #[cfg(not(any(unix, windows)))]
        {
            &self.file
        }
    }

    pub fn same_file(&self, path: &Path) -> Result<bool> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.metadata().map_err(|e| Problem::input(path, e))?;
            Ok(self.id == (meta.dev(), meta.ino()))
        }
        #[cfg(windows)]
        {
            let info = winapi_util::file::information(identity(path)?.as_file())
                .map_err(|e| Problem::input(path, e))?;
            Ok(self.id == (info.volume_serial_number(), info.file_index()))
        }
        #[cfg(not(any(unix, windows)))]
        Ok(identity(path)? == self.file)
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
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
        let file = Handle::from_path(path).map_err(fail)?;
        Self::hash(file).map_err(fail)
    }

    fn hash(mut file: Handle) -> io::Result<Self> {
        let mut hash = Sha256::new();
        io::copy(file.as_file_mut(), &mut hash)?;
        Self::capture(file, hash.finalize().into())
    }

    fn verify_entry(&self, entry: &Entry<'_>) -> io::Result<()> {
        let current = Self::hash(entry.regular()?)?;
        #[cfg(test)]
        timing::after_hash();
        // The leaf can be exchanged while hashing the open file. Recheck
        // its identity and metadata through the same directory handle.
        if current != *self || Self::capture(entry.regular()?, self.digest)? != *self {
            return Err(io::Error::other("file changed since it was read"));
        }
        Ok(())
    }

    pub fn verify(&self, path: &Path) -> Result<()> {
        if Self::read(path)? != *self {
            return Err(Problem::input(path, "file changed since it was read"));
        }
        Ok(())
    }
}

// Acquire once per physical directory in deterministic order. A batch can
// share these handles with artifact installation and retain them for rollback.
#[derive(Clone)]
pub(super) struct Guards(Rc<BTreeMap<PathBuf, DirectoryGuard>>);

struct DirectoryGuard {
    access: guard::Access,
    lease: Option<guard::Lease>,
}

impl Guards {
    pub fn acquire<'a>(
        writes: impl IntoIterator<Item = &'a Path>,
        reads: impl IntoIterator<Item = &'a Path>,
    ) -> Result<Self> {
        use guard::Access;
        let mut requests = BTreeMap::new();
        let mut bindings = Vec::new();
        let reads = reads.into_iter().map(|path| (path, Access::Read));
        let writes = writes.into_iter().map(|path| (path, Access::Write));
        for (path, access) in reads.chain(writes) {
            let path = paths::directory(path);
            let dir = path.canonicalize().map_err(|e| Problem::input(path, e))?;
            bindings.push((path, dir.clone()));
            requests.insert(dir, access);
        }
        #[cfg(test)]
        timing::before_guards();
        let mut held = BTreeMap::new();
        for (path, access) in requests {
            let lease = guard::acquire(&path, access).map_err(|e| Problem::input(&path, e))?;
            held.insert(path, DirectoryGuard { access, lease });
        }
        // A directory can move with all its files while we wait. Check every
        // original spelling, including aliases that shared one request.
        for (path, dir) in bindings {
            let current = identity(path)?;
            let matches = match &held[&dir].lease {
                Some(lease) => lease.directory == current,
                None => identity(&dir)? == current,
            };
            if !matches {
                return Err(Problem::input(
                    path,
                    "directory changed while acquiring guards",
                ));
            }
        }
        Ok(Self(Rc::new(held)))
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
        let parent = identity(&resolved)?;
        let dir = tempfile::Builder::new()
            .prefix(super::names::STAGING_PREFIX)
            .tempdir_in(&resolved)
            .map_err(fail)?;
        Ok(Self {
            parent,
            original: identity(dir.path())?,
            dir,
        })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn parent(&self) -> &Path {
        self.path().parent().unwrap()
    }

    /// Build a private package tree. Keep the root open but close each
    /// intermediate directory as soon as the next handle has been acquired.
    pub fn tree(&self, files: &BTreeMap<PathBuf, String>) -> Result<(PathBuf, Handle)> {
        use std::io::Write;
        let root = self.path().join("package");
        let fail = |e| Problem::input(&root, e);
        let entry = Entry::new(&self.original, &root).map_err(fail)?;
        entry.create_dir().map_err(fail)?;
        let directory = entry.directory().map_err(fail)?;
        let mut created = std::collections::BTreeSet::new();
        for (relative, text) in files {
            let path = root.join(relative);
            let fail = |e| Problem::input(&path, e);
            let mut here = root.clone();
            let mut parent = None;
            for component in relative.parent().unwrap().components() {
                here.push(component);
                let entry =
                    Entry::new(parent.as_ref().unwrap_or(&directory), &here).map_err(fail)?;
                if created.insert(here.clone()) {
                    entry.create_dir().map_err(fail)?;
                }
                parent = Some(entry.directory().map_err(fail)?);
            }
            let file = Entry::new(parent.as_ref().unwrap_or(&directory), &path).map_err(fail)?;
            file.create_new()
                .and_then(|mut output| output.write_all(text.as_bytes()))
                .map_err(fail)?;
        }
        Ok((root, directory))
    }

    pub fn create_file(&self, path: &Path) -> io::Result<fs::File> {
        Entry::new(&self.original, path)?.create_new()
    }

    pub fn guard<'a>(&'a self, guards: &'a Guards) -> Result<Guarded<'a>> {
        let guard = guards
            .0
            .get(self.parent())
            .filter(|guard| {
                guard.access == guard::Access::Write
                    && guard
                        .lease
                        .as_ref()
                        .is_none_or(|lease| lease.directory == self.parent)
            })
            .ok_or_else(|| Problem::input(self.parent(), "destination directory changed"))?;
        Ok(Guarded {
            staging: self,
            _guard: guard,
        })
    }
}

/// Only a guarded staging directory can modify a destination.
pub(super) struct Guarded<'a> {
    staging: &'a Staging,
    _guard: &'a DirectoryGuard,
}

impl Guarded<'_> {
    fn check_parent(&self, dest: &Path) -> Result<()> {
        if self.staging.parent != identity(paths::directory(dest.parent().unwrap()))? {
            return Err(Problem::input(dest, "destination directory changed"));
        }
        Ok(())
    }

    pub fn remove_created(&self, dest: &Path, installed: &Snapshot) -> Result<()> {
        let fail = |e| Problem::input(dest, e);
        let entry = Entry::new(&self.staging.parent, dest).map_err(fail)?;
        installed.verify_entry(&entry).map_err(fail)?;
        self.check_parent(entry.path)?;
        entry.remove_file().map_err(fail)
    }

    // A directory move must never fall back to replacing an existing tree.
    pub fn publish_tree(&self, source: &Path, directory: &Handle, dest: &Path) -> Result<()> {
        let fail = |e| Problem::input(dest, e);
        self.check_parent(dest)?;
        if source.parent() != Some(self.staging.path())
            || self.staging.original != identity(self.staging.path())?
        {
            return Err(Problem::input(dest, "staging directory changed"));
        }
        let from = Entry::new(&self.staging.original, source).map_err(fail)?;
        let to = Entry::new(&self.staging.parent, dest).map_err(fail)?;
        if from.directory().map_err(fail)? != *directory {
            return Err(Problem::input(dest, "staged package changed"));
        }
        to.move_directory_new(&from, directory).map_err(fail)
    }

    // Return the actual published handle, including on exclusive-copy volumes.
    pub fn publish(
        &self,
        stage: &Path,
        dest: &Path,
        expected: Option<&Snapshot>,
    ) -> Result<Handle> {
        let fail = |e| Problem::input(dest, e);
        self.check_parent(dest)?;
        if stage.parent() != Some(self.staging.path())
            || self.staging.original != identity(self.staging.path())?
        {
            return Err(Problem::input(dest, "staging directory changed"));
        }
        let from = Entry::new(&self.staging.original, stage).map_err(fail)?;
        let to = Entry::new(&self.staging.parent, dest).map_err(fail)?;
        let file = from.regular().map_err(fail)?;
        let file = if let Some(original) = expected {
            original.verify_entry(&to).map_err(fail)?;
            self.check_parent(dest)?;
            if from.regular().map_err(fail)? != file {
                return Err(Problem::input(dest, "staging file changed"));
            }
            to.replace(&from).map_err(fail)?;
            file
        } else {
            create(&from, &to, file).map_err(fail)?
        };
        // Some Windows hosts lose the volume serial on a moved handle.
        // Compare the cached pre-move identity before taking new metadata.
        #[cfg(windows)]
        let file = {
            let current = to.regular().map_err(fail)?;
            if current != file {
                return Err(Problem::input(dest, "file changed during publication"));
            }
            current
        };
        Ok(file)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !identity(self.path()).is_ok_and(|actual| actual == self.original) {
            self.dir.disable_cleanup(true);
        }
    }
}

fn create(stage: &Entry<'_>, dest: &Entry<'_>, mut file: Handle) -> io::Result<Handle> {
    match dest.move_new(stage) {
        Ok(()) => Ok(file),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
            ) =>
        {
            copy_new(file.as_file_mut(), dest, io::copy)
        }
        Err(e) => Err(e),
    }
}

// Exclusive creation permits readers to see the file during the copy.
// Use the already-open staged file even if its name has since been reused.
fn copy_new(
    source: &mut fs::File,
    dest: &Entry<'_>,
    transfer: impl FnOnce(&mut fs::File, &mut fs::File) -> io::Result<u64>,
) -> io::Result<Handle> {
    let permissions = source.metadata()?.permissions();
    let mut output = dest.create_new()?;
    let result = transfer(source, &mut output).and_then(|_| {
        if output.metadata()?.permissions() != permissions {
            output.set_permissions(permissions)?;
        }
        Ok(())
    });
    // FAT and exFAT can change a file's identifier on its first write.
    // Capture the identity from the open file only after the last write.
    let file = Handle::from_file(output)?;
    if let Err(error) = result {
        if owns_prefix(source, file, dest).unwrap_or(false) {
            let _ = dest.remove_file();
        }
        return Err(error);
    }
    if dest.regular()? != file {
        return Err(io::Error::other("destination changed during copy"));
    }
    Ok(file)
}

// Reconstruct the exact prefix written through this handle on the error
// path only. A replacement or an in-place edit belongs to the other writer.
fn owns_prefix(source: &mut fs::File, mut file: Handle, dest: &Entry<'_>) -> io::Result<bool> {
    let count = file.as_file_mut().stream_position()?;
    source.rewind()?;
    let mut digest = Sha256::new();
    if io::copy(&mut source.take(count), &mut digest)? != count {
        return Ok(false);
    }
    let revision = Snapshot::capture(file, digest.finalize().into())?;
    Ok(revision.verify_entry(dest).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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
        let mut input = fs::File::open(&source).unwrap();
        let parent = identity(dir.path()).unwrap();
        let entry = Entry::new(&parent, &dest).unwrap();
        let installed = copy_new(&mut input, &entry, io::copy).unwrap();
        assert_eq!(installed, Handle::from_path(&dest).unwrap());
        assert_eq!(fs::metadata(&dest).unwrap().permissions(), permissions);
        let err = copy_new(&mut input, &entry, io::copy).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(dest).unwrap(), b"new");
    }

    // A competing writer can move an open file aside on Windows even when
    // replacing it directly is denied.
    fn replace_open(other: &Path, dest: &Path) -> io::Result<()> {
        #[cfg(windows)]
        fs::rename(dest, dest.with_extension("displaced"))?;
        fs::rename(other, dest)
    }

    #[test]
    fn failed_copy_removes_only_its_own_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::write(&source, "first second").unwrap();
        for action in ["none", "replace", "edit", "append"] {
            let path = dir.path().join(action);
            let mut input = fs::File::open(&source).unwrap();
            let parent = identity(dir.path()).unwrap();
            let entry = Entry::new(&parent, &path).unwrap();
            let result = copy_new(&mut input, &entry, |from, to| {
                io::copy(&mut from.take(5), to)?;
                match action {
                    "replace" => {
                        let other = dir.path().join("other");
                        fs::write(&other, "first")?;
                        replace_open(&other, &path)?;
                    }
                    "edit" => fs::OpenOptions::new()
                        .write(true)
                        .open(&path)?
                        .write_all(b"other")?,
                    "append" => fs::OpenOptions::new()
                        .append(true)
                        .open(&path)?
                        .write_all(b"!")?,
                    _ => (),
                }
                Err(io::Error::other("interrupted producer"))
            });
            assert_eq!(result.unwrap_err().to_string(), "interrupted producer");
            match action {
                "replace" => assert_eq!(fs::read(&path).unwrap(), b"first"),
                "edit" => assert_eq!(fs::read(&path).unwrap(), b"other"),
                "append" => assert_eq!(fs::read(&path).unwrap(), b"first!"),
                _ => assert!(!path.exists()),
            }
        }
    }

    #[test]
    fn completed_copy_detects_a_replaced_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out");
        let source = dir.path().join("source");
        fs::write(&source, "data").unwrap();
        let mut input = fs::File::open(source).unwrap();
        let parent = identity(dir.path()).unwrap();
        let entry = Entry::new(&parent, &path).unwrap();
        let result = copy_new(&mut input, &entry, |from, to| {
            let copied = io::copy(from, to)?;
            let other = dir.path().join("other");
            fs::write(&other, "new")?;
            replace_open(&other, &path)?;
            Ok(copied)
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
