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

    pub fn remove_file(&self) -> io::Result<()> {
        Ok(fs::unlinkat(self.dir, self.name(), AtFlags::empty())?)
    }

    pub fn replace(&self, from: &Self) -> io::Result<()> {
        Ok(fs::renameat(from.dir, from.name(), self.dir, self.name())?)
    }

    pub fn move_new(&self, from: &Self) -> io::Result<()> {
        use rustix::io::Errno;
        match fs::renameat_with(
            from.dir,
            from.name(),
            self.dir,
            self.name(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(()),
            Err(Errno::NOSYS | Errno::INVAL | Errno::NOTSUP) => {
                fs::linkat(
                    from.dir,
                    from.name(),
                    self.dir,
                    self.name(),
                    AtFlags::empty(),
                )?;
                // The staging directory also cleans up its private link.
                let _ = from.remove_file();
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
impl<'a> Entry<'a> {
    pub fn new(parent: &Handle, path: &'a Path) -> io::Result<Self> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let dir = super::paths::directory(path.parent().unwrap()).canonicalize()?;
        #[cfg(windows)]
        let pins = pin_directories(&dir)?;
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
}

// Win32 path operations need a stable absolute path. Hold each real ancestor
// without FILE_SHARE_DELETE so it cannot be renamed or replaced by a junction.
#[cfg(windows)]
fn pin_directories(dir: &Path) -> io::Result<Vec<File>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let mut pins = vec![];
    for path in dir.ancestors().filter(|p| p.parent().is_some()) {
        let pin = File::options()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = pin.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("directory changed during publication"));
        }
        pins.push(pin);
    }
    Ok(pins)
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
