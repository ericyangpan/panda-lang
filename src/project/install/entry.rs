//! A single leaf in a directory whose identity the caller has already checked.
//! No mutation below traverses the caller's directory aliases a second time.
use same_file::Handle;
use std::{fs::File, io, path::Path};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use rustix::fs::{self, AtFlags, Mode, OFlags, RenameFlags};

pub(super) struct Entry<'a> {
    pub path: &'a Path,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    dir: &'a File,
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    resolved: std::path::PathBuf,
    #[cfg(windows)]
    _pins: Vec<File>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl<'a> Entry<'a> {
    pub fn new(parent: &'a Handle, path: &'a Path) -> io::Result<Self> {
        if path.file_name().is_none() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(Self {
            path,
            dir: parent.as_file(),
        })
    }

    fn name(&self) -> &std::ffi::OsStr {
        self.path.file_name().unwrap()
    }

    pub fn open(&self) -> io::Result<File> {
        let file = fs::openat(
            self.dir,
            self.name(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(file.into())
    }

    pub fn create_new(&self) -> io::Result<File> {
        let file = fs::openat(
            self.dir,
            self.name(),
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        )?;
        Ok(file.into())
    }

    pub fn create_dir(&self) -> io::Result<()> {
        Ok(fs::mkdirat(
            self.dir,
            self.name(),
            Mode::from_raw_mode(0o777),
        )?)
    }

    pub fn directory(&self) -> io::Result<Handle> {
        let file = fs::openat(
            self.dir,
            self.name(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Handle::from_file(file.into())
    }

    pub fn remove_dir(&self) -> io::Result<()> {
        Ok(fs::unlinkat(self.dir, self.name(), AtFlags::REMOVEDIR)?)
    }

    pub fn remove_file(&self) -> io::Result<()> {
        Ok(fs::unlinkat(self.dir, self.name(), AtFlags::empty())?)
    }

    pub fn replace(&self, from: &Self) -> io::Result<()> {
        Ok(fs::renameat(from.dir, from.name(), self.dir, self.name())?)
    }

    // A filesystem can support renameat but lack the no-replace flag.
    fn try_exclusive_rename(&self, from: &Self) -> io::Result<bool> {
        use rustix::io::Errno;
        match fs::renameat_with(
            from.dir,
            from.name(),
            self.dir,
            self.name(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(true),
            Err(Errno::NOSYS | Errno::INVAL | Errno::NOTSUP) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub fn move_new(&self, from: &Self) -> io::Result<()> {
        if !self.try_exclusive_rename(from)? {
            fs::linkat(
                from.dir,
                from.name(),
                self.dir,
                self.name(),
                AtFlags::empty(),
            )?;
            // The staging directory also cleans up its private link.
            let _ = from.remove_file();
        }
        Ok(())
    }

    pub fn move_directory_new(&self, from: &Self, directory: &Handle) -> io::Result<()> {
        if self.try_exclusive_rename(from)? {
            return Ok(());
        }
        self.move_into_reservation(from, directory)
    }

    // Directories cannot be hard linked. Reserve the name under our parent
    // guard. POSIX directory rename can replace only an empty directory.
    fn move_into_reservation(&self, from: &Self, directory: &Handle) -> io::Result<()> {
        self.create_dir()?;
        let slot = self.directory()?;
        let result = (|| {
            if from.directory()? != *directory || self.directory()? != slot {
                return Err(io::Error::other("package directory changed"));
            }
            self.replace(from)
        })();
        if result.is_err() && self.directory().is_ok_and(|current| current == slot) {
            let _ = self.remove_dir();
        }
        result
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl<'a> Entry<'a> {
    pub fn new(parent: &Handle, path: &'a Path) -> io::Result<Self> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let dir = super::paths::directory(path.parent().unwrap()).canonicalize()?;
        #[cfg(windows)]
        let pins = dir
            .ancestors()
            .filter(|p| p.parent().is_some())
            .map(|p| open_directory(p, false))
            .collect::<io::Result<_>>()?;
        if Handle::from_path(&dir)? != *parent {
            return Err(io::Error::other("destination directory changed"));
        }
        Ok(Self {
            path,
            resolved: dir.join(name),
            #[cfg(windows)]
            _pins: pins,
        })
    }

    pub fn open(&self) -> io::Result<File> {
        if !self.resolved.symlink_metadata()?.is_file() {
            return Err(io::Error::other("expected a regular file"));
        }
        File::open(&self.resolved)
    }

    pub fn create_new(&self) -> io::Result<File> {
        File::create_new(&self.resolved)
    }

    pub fn create_dir(&self) -> io::Result<()> {
        std::fs::create_dir(&self.resolved)
    }

    pub fn directory(&self) -> io::Result<Handle> {
        #[cfg(windows)]
        return Handle::from_file(open_directory(&self.resolved, true)?);
        #[cfg(not(windows))]
        {
            if !self.resolved.symlink_metadata()?.is_dir() {
                return Err(io::Error::other("expected a directory"));
            }
            Handle::from_path(&self.resolved)
        }
    }

    pub fn remove_dir(&self) -> io::Result<()> {
        std::fs::remove_dir(&self.resolved)
    }

    pub fn remove_file(&self) -> io::Result<()> {
        std::fs::remove_file(&self.resolved)
    }

    pub fn replace(&self, from: &Self) -> io::Result<()> {
        std::fs::rename(&from.resolved, &self.resolved)
    }

    pub fn move_new(&self, from: &Self) -> io::Result<()> {
        let mut tmp = tempfile::TempPath::try_from_path(&from.resolved)?;
        tmp.disable_cleanup(true);
        tmp.persist_noclobber(&self.resolved)
            .map_err(|err| err.error)
    }

    pub fn move_directory_new(&self, from: &Self, _directory: &Handle) -> io::Result<()> {
        self.move_new(from)
    }
}

// Win32 operations use a resolved path. Pin its real ancestors against
// deletion and renaming for the duration of each operation. A handle kept
// only for identity must still allow a later rollback to delete the directory.
#[cfg(windows)]
fn open_directory(path: &Path, share_delete: bool) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let share =
        FILE_SHARE_READ | FILE_SHARE_WRITE | if share_delete { FILE_SHARE_DELETE } else { 0 };
    let file = File::options()
        .access_mode(FILE_LIST_DIRECTORY)
        .share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("directory changed during publication"));
    }
    Ok(file)
}

impl Entry<'_> {
    pub fn regular(&self) -> io::Result<Handle> {
        let file = self.open()?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("expected a regular file"));
        }
        Handle::from_file(file)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn directory_fallback_reserves_a_new_name_and_cleans_up_its_own_slot() {
        let temp = tempfile::tempdir().unwrap();
        let parent = Handle::from_path(temp.path()).unwrap();
        let source = temp.path().join("package");
        let destination = temp.path().join("copy");
        let from = Entry::new(&parent, &source).unwrap();
        let to = Entry::new(&parent, &destination).unwrap();
        from.create_dir().unwrap();
        fs::write(source.join("Panda.toml"), "contents").unwrap();
        let original = from.directory().unwrap();

        to.create_dir().unwrap();
        let existing = to.directory().unwrap();
        assert!(to.move_into_reservation(&from, &original).is_err());
        assert_eq!(to.directory().unwrap(), existing);
        to.remove_dir().unwrap();

        assert!(to.move_into_reservation(&from, &parent).is_err());
        assert!(!destination.exists());
        assert_eq!(from.directory().unwrap(), original);
        to.move_into_reservation(&from, &original).unwrap();
        assert!(!source.exists());
        assert_eq!(
            fs::read(destination.join("Panda.toml")).unwrap(),
            b"contents"
        );
    }
}
