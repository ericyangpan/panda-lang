//! Serialize the final check and installation by cooperating Panda processes.
//! The OS releases the directory handle on exit. No lockfile needs cleanup.
use std::{
    fs::File,
    io,
    path::Path,
    time::{Duration, Instant},
};

pub(super) struct Guard {
    _file: Option<File>,
    pub waited: bool,
}

pub(super) fn acquire(parent: &Path) -> io::Result<Guard> {
    let mut attempts = 0;
    let file = wait_for(Duration::from_secs(2), || {
        attempts += 1;
        try_acquire(parent)
    })?;
    Ok(Guard {
        _file: file,
        waited: attempts > 1,
    })
}

fn wait_for(
    timeout: Duration,
    mut attempt: impl FnMut() -> io::Result<File>,
) -> io::Result<Option<File>> {
    let start = Instant::now();
    let mut delay = Duration::from_millis(1);
    loop {
        match attempt() {
            Ok(file) => return Ok(Some(file)),
            // Keep optimistic revision checks on volumes without locking.
            Err(e) if e.kind() == io::ErrorKind::Unsupported => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if start.elapsed() >= timeout {
                    return Err(io::Error::new(e.kind(), "destination directory is busy"));
                }
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(16));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn try_acquire(parent: &Path) -> io::Result<File> {
    use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
    use rustix::io::Errno;

    let file = File::from(open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        // Some remote filesystems do not support exclusive locks on directories.
        Err(Errno::NOSYS | Errno::INVAL | Errno::BADF) => Err(io::ErrorKind::Unsupported.into()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn try_acquire(parent: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::ERROR_SHARING_VIOLATION,
        Storage::FileSystem::{
            FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        },
    };

    // Request directory write access without sharing that access. Other
    // readers and the normal rename/delete protocol remain permitted.
    File::options()
        .access_mode(FILE_ADD_FILE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(parent)
        .map_err(|e| match e.raw_os_error() {
            Some(code) if code as u32 == ERROR_SHARING_VIOLATION => {
                io::ErrorKind::WouldBlock.into()
            }
            _ => e,
        })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn try_acquire(_: &Path) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unsupported_locking_allows_an_unguarded_installation() {
        let attempt = |kind: io::ErrorKind| wait_for(Duration::ZERO, || Err(kind.into()));
        assert!(attempt(io::ErrorKind::Unsupported).unwrap().is_none());
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::PermissionDenied] {
            assert_eq!(attempt(kind).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn a_batch_validates_under_all_directory_guards_before_writing() {
        use crate::project::{
            Problem,
            files::{Batch, Change, Installed},
        };
        let root = tempfile::tempdir().unwrap();
        let dirs = [root.path().join("a"), root.path().join("b")];
        for dir in &dirs {
            std::fs::create_dir(dir).unwrap();
        }
        let Some(probe) = acquire(&dirs[0]).unwrap()._file else {
            return;
        };
        drop(probe);
        let paths = dirs.each_ref().map(|dir| dir.join("output"));
        let changes = paths.each_ref().map(|path| Change {
            path,
            original: None,
            text: "new",
        });
        let batch = Batch {
            changes: &changes,
            inputs: None,
        };
        let result = batch
            .install(|| {
                for dir in &dirs {
                    assert_eq!(
                        try_acquire(dir).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                }
                assert!(paths.iter().all(|path| !path.exists()));
                Err(Problem::input(root.path(), "plan cancelled"))
            })
            .map(Installed::keep);
        assert!(result.unwrap_err().rendered.contains("plan cancelled"));
        for dir in &dirs {
            try_acquire(dir).unwrap();
            assert!(std::fs::read_dir(dir).unwrap().next().is_none());
        }
    }

    #[test]
    fn a_guard_excludes_only_the_same_directory_and_is_released_on_close() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        let child = parent.join("other");
        std::fs::create_dir(&child).unwrap();
        let Some(held) = acquire(parent).unwrap()._file else {
            return;
        };
        assert_eq!(
            try_acquire(parent).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        try_acquire(&child).unwrap();
        drop(held);
        try_acquire(parent).unwrap();
    }
}
