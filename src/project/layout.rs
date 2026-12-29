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

pub(super) fn reserved_directory(name: &str) -> bool {
    matches!(names::collision_key(name).as_str(), "src" | "target")
}

// Check both the requested slot and an adopted directory's physical location
// (for example "init ." inside an existing target directory).
pub(super) fn check_package_slot(path: &Path) -> Result<()> {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    if (reserved_directory(name) || names::project_file(name))
        && super::has_manifest(paths::directory(path.parent().unwrap()))
    {
        return Err(Problem::input(
            path,
            "cannot initialize a package in a reserved project entry",
        ));
    }
    Ok(())
}

pub(super) fn check_build_directory(root: &Path) -> Result<()> {
    let target = root.join("target");
    if entry(&target)?.is_some_and(|ty| !ty.is_dir()) {
        return Err(Problem::input(&target, "expected a build directory"));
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
    check_build_directory(root)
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
