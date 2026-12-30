//! Serialize the final check and installation by cooperating Panda processes.
//! The operating system releases the guard on process exit.
use same_file::Handle;
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Read,
    Write,
}

#[derive(Debug)]
pub(super) struct Lease {
    pub directory: Handle,
    #[cfg(windows)]
    _marker: std::fs::File,
}

pub(super) fn acquire(parent: &Path, access: Access) -> io::Result<Option<Lease>> {
    wait_for(Duration::from_secs(2), || try_acquire(parent, access))
}

fn wait_for(
    timeout: Duration,
    mut attempt: impl FnMut() -> io::Result<Lease>,
) -> io::Result<Option<Lease>> {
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
pub(super) fn try_acquire(parent: &Path, access: Access) -> io::Result<Lease> {
    use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
    use rustix::io::Errno;

    let file = std::fs::File::from(open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let operation = match access {
        Access::Read => FlockOperation::NonBlockingLockShared,
        Access::Write => FlockOperation::NonBlockingLockExclusive,
    };
    match flock(&file, operation) {
        Ok(()) => Ok(Lease {
            directory: Handle::from_file(file)?,
        }),
        // Some remote filesystems do not support exclusive locks on directories.
        Err(Errno::NOSYS | Errno::INVAL | Errno::BADF) => Err(io::ErrorKind::Unsupported.into()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
pub(super) fn try_acquire(parent: &Path, access: Access) -> io::Result<Lease> {
    let directory = Handle::from_path(parent)?;
    let info = winapi_util::file::information(directory.as_file())?;
    let path = std::env::temp_dir().join(format!(
        "panda-dir-{:x}-{:x}.lock",
        info.volume_serial_number(),
        info.file_index(),
    ));
    let marker = open_marker(&path, access)?;
    Ok(Lease {
        directory,
        _marker: marker,
    })
}

// Denying write sharing on the directory itself can prevent the holder's
// own rename. Coordinate by physical directory ID in the Windows temp area.
// Only the creator requests deletion. Never truncate or remove an existing
// path, even if it was placed there by an unrelated process.
#[cfg(windows)]
fn open_marker(path: &Path, access: Access) -> io::Result<std::fs::File> {
    use std::{fs::File, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
    };

    let shared = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let created = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(if access == Access::Read { shared } else { 0 })
        .attributes(FILE_ATTRIBUTE_TEMPORARY)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    let opened = match created {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && access == Access::Read => {
            // A writer denies this open. A departing reader can also remove
            // the last handle between CREATE_NEW and OPEN_EXISTING.
            File::options()
                .read(true)
                .share_mode(shared)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
                .map_err(|e| {
                    if e.kind() == io::ErrorKind::NotFound {
                        io::ErrorKind::WouldBlock.into()
                    } else {
                        e
                    }
                })
        }
        other => other,
    };
    opened.map_err(|e| match e.raw_os_error().map(|code| code as u32) {
        // Windows may report ACCESS_DENIED while the last close is pending.
        Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED) => io::ErrorKind::WouldBlock.into(),
        _ if e.kind() == io::ErrorKind::AlreadyExists => io::ErrorKind::WouldBlock.into(),
        _ => e,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn try_acquire(_: &Path, _: Access) -> io::Result<Lease> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Access::{Read, Write};

    #[test]
    fn a_writer_can_replace_its_own_output_while_excluding_peers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let stage = dir.join("stage");
        std::fs::create_dir(&stage).unwrap();
        let before = dir.join("existing");
        let after = stage.join("next");
        std::fs::write(&before, b"previous").unwrap();
        std::fs::write(&after, b"current").unwrap();
        let Some(held) = acquire(dir, Write).unwrap() else {
            return;
        };
        std::fs::rename(&after, &before).unwrap();
        assert_eq!(std::fs::read(&before).unwrap(), b"current");
        assert_eq!(
            try_acquire(dir, Read).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(held);
        try_acquire(dir, Read).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn marker_cleanup_belongs_only_to_the_creator() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("marker");
        let a = open_marker(&path, Read).unwrap();
        let b = open_marker(&path, Read).unwrap();
        drop(a);
        assert_eq!(
            open_marker(&path, Write).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(b);
        assert!(!path.exists());
        drop(open_marker(&path, Write).unwrap());
        assert!(!path.exists());
        std::fs::write(&path, b"unrelated").unwrap();
        drop(open_marker(&path, Read).unwrap());
        assert_eq!(
            open_marker(&path, Write).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"unrelated");
    }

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
        let Some(probe) = acquire(&dirs[0], Write).unwrap() else {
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
                        try_acquire(dir, Write).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                }
                assert!(paths.iter().all(|path| !path.exists()));
                Err(Problem::input(root.path(), "plan cancelled"))
            })
            .map(Installed::keep);
        assert!(result.unwrap_err().rendered.contains("plan cancelled"));
        for dir in &dirs {
            try_acquire(dir, Write).unwrap();
            assert!(std::fs::read_dir(dir).unwrap().next().is_none());
        }
    }

    #[test]
    fn lock_refresh_and_artifact_use_the_same_guards_through_rollback() {
        use crate::project::{Lock, Problem, Project, create};
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("demo");
        create(&root, false).unwrap();
        let Some(probe) = acquire(&root, Write).unwrap() else {
            return;
        };
        drop(probe);
        let lock = root.join("Panda.lock");
        let expected = fs::read(&lock).unwrap();
        for output in [temp.path(), root.as_path()] {
            for initial in [Some(expected.clone()), Some(b"old".to_vec()), None] {
                if let Some(bytes) = &initial {
                    fs::write(&lock, bytes).unwrap();
                } else {
                    fs::remove_file(&lock).unwrap();
                }
                let project = Project::open(&root, Lock::Read).unwrap();
                let plan = project.publication(Lock::Update).unwrap();
                let refresh = initial.as_ref() != Some(&expected);
                let result = plan.publish(
                    Some(output),
                    || {
                        assert!(refresh);
                        assert_eq!(fs::read(&lock).ok(), initial);
                        assert_eq!(
                            try_acquire(output, Read).unwrap_err().kind(),
                            io::ErrorKind::WouldBlock
                        );
                        Ok(())
                    },
                    |_| {
                        assert_eq!(fs::read(&lock).unwrap(), expected);
                        for dir in [output, root.as_path()] {
                            assert_eq!(
                                try_acquire(dir, Write).unwrap_err().kind(),
                                io::ErrorKind::WouldBlock
                            );
                        }
                        if refresh || output == root {
                            assert_eq!(
                                try_acquire(&root, Read).unwrap_err().kind(),
                                io::ErrorKind::WouldBlock
                            );
                        } else {
                            try_acquire(&root, Read).unwrap();
                        }
                        Err(Problem::input(output, "failed artifact"))
                    },
                );
                assert!(result.unwrap_err().rendered.contains("failed artifact"));
                assert_eq!(fs::read(&lock).ok(), initial);
                try_acquire(&root, Write).unwrap();
                try_acquire(output, Write).unwrap();
            }
        }
    }

    #[test]
    fn a_guard_excludes_only_the_same_directory_and_is_released_on_close() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        let child = parent.join("other");
        std::fs::create_dir(&child).unwrap();
        let Some(held) = acquire(parent, Write).unwrap() else {
            return;
        };
        assert_eq!(
            try_acquire(parent, Write).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            try_acquire(parent, Read).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        try_acquire(&child, Write).unwrap();
        drop(held);
        let reader = try_acquire(parent, Read).unwrap();
        try_acquire(parent, Read).unwrap();
        assert_eq!(
            try_acquire(parent, Write).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(reader);
        try_acquire(parent, Write).unwrap();
    }
}
