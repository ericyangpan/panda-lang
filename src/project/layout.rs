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

enum Role {
    ProjectFile,
    SourceFile,
    Directory(&'static str),
    Ordinary,
}

fn source_directory(path: &Path) -> bool {
    path.ends_with("src") && path.parent().is_some_and(super::has_manifest)
}

// A loose source reserves its own build root even for a different caller.
// A package's source directory keeps this role even when temporarily empty.
pub(super) fn build_root(path: &Path) -> Result<bool> {
    if source_directory(path) || super::has_manifest(path) {
        return Ok(true);
    }
    let fail = |e| Problem::input(path, e);
    for item in fs::read_dir(path).map_err(fail)? {
        let item = item.map_err(fail)?;
        if names::has_source_extension(&item.path()) && !item.file_type().map_err(fail)?.is_dir() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn role(path: &Path) -> Result<Role> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(Role::Ordinary);
    };
    let parent = paths::directory(path.parent().unwrap());
    let parent = parent
        .canonicalize()
        .map_err(|e| Problem::input(parent, e))?;
    let key = names::collision_key(name);
    if names::source_suffix(path) && source_directory(&parent) {
        return Ok(Role::SourceFile);
    }
    if names::project_file(name) && super::has_manifest(&parent) {
        return Ok(Role::ProjectFile);
    }
    if key == "src" && super::has_manifest(&parent) {
        return Ok(Role::Directory("src"));
    }
    Ok(match super::artifact::ROOT.slot(&parent, &key)? {
        Some(slot) => Role::Directory(slot),
        None => Role::Ordinary,
    })
}

pub(super) fn real_directory(path: &Path) -> Result<bool> {
    match entry(path)? {
        None => Ok(false),
        Some(ty) if ty.is_dir() => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                let meta = path
                    .symlink_metadata()
                    .map_err(|e| Problem::input(path, e))?;
                if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(Problem::input(
                        path,
                        "expected a real source or build directory",
                    ));
                }
            }
            Ok(true)
        }
        Some(_) => Err(Problem::input(
            path,
            "expected a real source or build directory",
        )),
    }
}

pub(super) fn check_ancestors(parent: &Path) -> Result<()> {
    for dir in parent.ancestors() {
        match role(dir)? {
            Role::Directory(expected) => {
                if dir.file_name().unwrap() != expected {
                    return Err(Problem::input(
                        dir,
                        format!("expected the exact directory name '{expected}'"),
                    ));
                }
                if !real_directory(dir)? {
                    return Err(Problem::input(dir, "missing reserved directory"));
                }
            }
            Role::ProjectFile | Role::SourceFile => {
                return Err(Problem::input(dir, "reserved file slot"));
            }
            Role::Ordinary => (),
        }
    }
    Ok(())
}

// Outputs and package roots can only occupy ordinary slots.
pub(super) fn check_destination(path: &Path) -> Result<()> {
    if !matches!(role(path)?, Role::Ordinary) {
        return Err(Problem::input(
            path,
            "reserved project or build directory entry",
        ));
    }
    if let Some(parent) = path.parent() {
        check_ancestors(parent)?;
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
    if real_directory(&root.join("src"))? {
        super::artifact::ROOT.check_tree(&root.join("src"))?;
    }
    super::artifact::ROOT.check_tree(root)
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
