//! Roles reserved by a package, independent of the command using the path.
use super::{
    Problem, Result, names,
    paths::{self, entry},
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn directory_slot(path: &Path, standalone: Option<&Path>) -> Result<Option<&'static str>> {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| names::collision_key(n) == "src")
        && super::has_manifest(paths::directory(path.parent().unwrap()))
    {
        return Ok(Some("src"));
    }
    super::artifact::slot(path, standalone)
}

/// New packages and output files must respect the roles of all ancestor
/// directories even when the caller passed an explicit path.
pub(super) fn check_destination(path: &Path, standalone: Option<&Path>) -> Result<()> {
    if directory_slot(path, standalone)?.is_some() {
        return Err(Problem::input(path, "reserved project or build directory"));
    }
    for dir in path.ancestors().skip(1) {
        if let Some(expected) = directory_slot(dir, standalone)? {
            if dir.file_name().unwrap() != expected {
                return Err(Problem::input(
                    dir,
                    format!("expected the exact directory name '{expected}'"),
                ));
            }
            if !paths::required(dir)?.is_dir() {
                return Err(Problem::input(
                    dir,
                    "expected a real source or build directory",
                ));
            }
        }
    }
    Ok(())
}

// Check both the requested slot and an adopted directory's physical location
// (for example "init ." inside an existing target directory).
pub(super) fn check_package_slot(path: &Path) -> Result<()> {
    check_destination(path, None)?;
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    if names::project_file(name) && super::has_manifest(paths::directory(path.parent().unwrap())) {
        return Err(Problem::input(
            path,
            "cannot initialize a package in a reserved project entry",
        ));
    }
    Ok(())
}

pub(super) fn check_layout(root: &Path) -> Result<()> {
    for file in names::PROJECT_FILES {
        let path = root.join(file);
        if entry(&path)?.is_some_and(|ty| !ty.is_file()) {
            return Err(Problem::input(&path, "expected a regular file"));
        }
    }
    let src = root.join("src");
    if entry(&src)?.is_some_and(|ty| !ty.is_dir()) {
        return Err(Problem::input(&src, "expected a source directory"));
    }
    super::artifact::is_directory(&root.join(super::artifact::ROOT))?;
    Ok(())
}

// AppleDouble stores metadata for files on volumes without native support.
// Check the binary header and bounded entry descriptors, not just the prefix.
pub(super) fn apple_double(path: &Path) -> io::Result<bool> {
    if !path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"._"))
        || !path.symlink_metadata()?.is_file()
    {
        return Ok(false);
    }
    let mut file = io::BufReader::new(fs::File::open(path)?);
    let len = file.get_ref().metadata()?.len();
    let mut header = [0; 26];
    if len < 26 {
        return Ok(false);
    }
    file.read_exact(&mut header)?;
    if header[..8] != [0, 5, 0x16, 7, 0, 2, 0, 0] {
        return Ok(false);
    }
    let count = u16::from_be_bytes([header[24], header[25]]);
    let table_end = 26 + 12 * u64::from(count);
    if count == 0 || table_end > len {
        return Ok(false);
    }
    for _ in 0..count {
        let mut field = || -> io::Result<u64> {
            let mut bytes = [0; 4];
            file.read_exact(&mut bytes)?;
            Ok(u32::from_be_bytes(bytes).into())
        };
        let (id, offset, size) = (field()?, field()?, field()?);
        // AppleDouble has no data fork. Entry 1 belongs to AppleSingle.
        if id <= 1 || offset < table_end || offset + size > len {
            return Ok(false);
        }
    }
    Ok(true)
}
