//! Roles reserved by a package, independent of the command using the path.
use super::{
    Problem, Result, names,
    paths::{self, entry},
};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

enum Role {
    ProjectFile,
    SourceFile,
    Directory(&'static str),
    Ordinary,
}

pub(super) fn source_directory(path: &Path) -> bool {
    for ancestor in path.ancestors() {
        if ancestor.ends_with("target") {
            return false;
        }
        if ancestor.ends_with("src") && ancestor.parent().is_some_and(super::has_manifest) {
            return true;
        }
    }
    false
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
    let key = names::collision_key(name);
    let source = names::source_suffix(path);
    let project = names::project_file(name);
    if !source && !project && key != "src" && !super::artifact::ROOT.reserves(&key) {
        return Ok(Role::Ordinary);
    }
    let parent = paths::directory(path.parent().unwrap());
    let parent = parent
        .canonicalize()
        .map_err(|e| Problem::input(parent, e))?;
    if source && source_directory(&parent) {
        return Ok(Role::SourceFile);
    }
    if project && super::has_manifest(&parent) {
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

pub(super) fn plain_directory(path: &Path, kind: fs::FileType) -> Result<()> {
    let error = || Problem::input(path, "expected a real source or build directory");
    if !kind.is_dir() {
        return Err(error());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        let meta = path
            .symlink_metadata()
            .map_err(|e| Problem::input(path, e))?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(error());
        }
    }
    Ok(())
}

fn require_real_directory(path: &Path, kind: fs::FileType) -> Result<()> {
    plain_directory(path, kind)?;
    // Reserve the slot in both directions. Adopting an outer directory must
    // not turn an existing package into a source or build directory.
    let manifest = path.join(names::MANIFEST);
    if entry(&manifest)?.is_some() {
        return Err(Problem::input(
            &manifest,
            "a package cannot occupy a reserved source or build directory",
        ));
    }
    Ok(())
}

pub(super) fn real_directory(path: &Path) -> Result<bool> {
    let Some(kind) = paths::layout_entry(path)? else {
        return Ok(false);
    };
    require_real_directory(path, kind)?;
    Ok(true)
}

// Called for each named component, before following a link or traversing '..'.
// This covers source paths and dependency resolution as well as destinations.
pub(super) fn check_component(path: &Path, kind: fs::FileType) -> Result<()> {
    match role(path)? {
        Role::Directory(expected) => {
            if path.file_name().unwrap() != expected {
                return Err(Problem::input(
                    path,
                    format!("expected the exact directory name '{expected}'"),
                ));
            }
            require_real_directory(path, kind)
        }
        Role::ProjectFile | Role::SourceFile => Err(Problem::input(path, "reserved file slot")),
        Role::Ordinary if kind.is_dir() || kind.is_symlink() && path.is_dir() => Ok(()),
        Role::Ordinary => Err(Problem::input(path, "expected a directory")),
    }
}

// Outputs and package roots can only occupy ordinary slots.
pub(super) fn check_destination(path: &Path) -> Result<()> {
    if !matches!(role(path)?, Role::Ordinary) {
        return Err(Problem::input(
            path,
            "reserved project or build directory entry",
        ));
    }
    Ok(())
}

// The named path can include a link, or omit the final component entirely
// when starting in the package or using '..'. Check the physical slot too.
pub(super) fn package_directory(root: &Path) -> Result<PathBuf> {
    Ok(package_layout(root, None)?.0)
}

pub(super) fn package_layout(root: &Path, binary: Option<[&Path; 2]>) -> Result<(PathBuf, bool)> {
    let dir = root.canonicalize().map_err(|e| Problem::input(root, e))?;
    check_destination(root)?;
    if dir != root {
        check_destination(&dir)?;
    }
    let files = names::PROJECT_FILES.map(|file| root.join(file));
    let src = root.join("src");
    let target = root.join(super::artifact::ROOT.name);
    let siblings = paths::Siblings::inspect(
        root,
        files
            .iter()
            .map(PathBuf::as_path)
            .chain([src.as_path(), target.as_path()])
            .chain(binary.into_iter().flatten()),
    )?;
    for path in &files {
        if siblings.layout(path)?.is_some_and(|ty| !ty.is_file()) {
            return Err(Problem::input(path, "expected a regular file"));
        }
    }
    if let Some(kind) = siblings.layout(&src)? {
        require_real_directory(&src, kind)?;
        super::artifact::ROOT.check_tree(&src)?;
    }
    if let Some(kind) = siblings.layout(&target)? {
        require_real_directory(&target, kind)?;
        super::artifact::ROOT.check_children(&target)?;
    }
    let compiled = if let Some([interface, object]) = binary {
        siblings.entry(interface)?.is_some() || siblings.entry(object)?.is_some()
    } else {
        false
    };
    Ok((dir, compiled))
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
