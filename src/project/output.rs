//! One installation path for all artifacts. Validate before staging, then
//! recheck the spelling and file identity after the producer finishes.
use super::{Problem, Project, Result, names, paths};
use same_file::Handle;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicUsize, Ordering},
};

pub fn build_directory(root: &Path) -> Result<PathBuf> {
    paths::check_directory(root)?;
    paths::check_build_directory(root)?;
    let dir = root.join("target");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => paths::check_build_directory(root)?,
        Err(e) => return Err(Problem::input(&dir, e)),
    }
    Ok(dir)
}

fn identity(path: &Path) -> Result<Handle> {
    Handle::from_path(path).map_err(|e| Problem::input(path, e))
}

#[derive(PartialEq, Eq)]
struct Destination {
    directory: Handle,
    file: Option<Handle>,
}

impl Destination {
    fn inspect(output: &Path) -> Result<Self> {
        let Some(name) = output.file_name().and_then(|s| s.to_str()).filter(|name| {
            names::portable_filename(name)
                && output
                    .as_os_str()
                    .as_encoded_bytes()
                    .ends_with(name.as_bytes())
        }) else {
            return Err(Problem::input(
                output,
                "expected a portable output filename of at most 255 UTF-8 bytes",
            ));
        };
        if names::reserved_output(output) {
            return Err(Problem::input(
                output,
                "output must be distinct from .pnd sources, Panda.toml and Panda.lock",
            ));
        }
        let parent = paths::directory(output.parent().unwrap());
        paths::check_directory(parent)?;
        if matches!(names::collision_key(name).as_str(), "src" | "target")
            && super::has_manifest(parent)
        {
            return Err(Problem::input(
                output,
                "src and target are reserved project directories",
            ));
        }
        let file = match paths::entry(output)? {
            Some(ty) if ty.is_file() => Some(identity(output)?),
            Some(_) => return Err(Problem::input(output, "output must be a regular file")),
            None => None,
        };
        Ok(Self {
            directory: identity(parent)?,
            file,
        })
    }
}

/// A destination checked against its inputs. Producers receive only a temporary path.
pub struct Output {
    path: PathBuf,
    original: Destination,
}

impl Output {
    fn prepare(path: &Path, inputs: impl IntoIterator<Item = PathBuf>) -> Result<Self> {
        let original = Destination::inspect(path)?;
        if let Some(dest) = &original.file {
            let local = names::PROJECT_FILES.map(|f| path.with_file_name(f));
            for input in inputs.into_iter().chain(local) {
                match input.symlink_metadata() {
                    Ok(ty) if ty.is_file() => (),
                    Ok(_) => continue,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(Problem::input(&input, e)),
                }
                if &identity(&input)? == dest {
                    return Err(Problem::input(
                        path,
                        format!("output must be distinct from '{}'", input.display()),
                    ));
                }
            }
        }
        Ok(Self {
            path: path.to_owned(),
            original,
        })
    }

    pub fn standalone(source: &Path, path: &Path) -> Result<Self> {
        let input = source
            .canonicalize()
            .map_err(|e| Problem::input(source, e))?;
        let dest = Self::prepare(path, [input])?;
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| names::collision_key(name) == "target")
            && dest.original.directory
                == identity(paths::directory(source.parent().unwrap_or(Path::new("."))))?
        {
            return Err(Problem::input(
                path,
                "target is reserved for the build directory",
            ));
        }
        Ok(dest)
    }

    pub fn write(self, bytes: &[u8]) -> Result<()> {
        self.write_with(|path| fs::File::create_new(path)?.write_all(bytes))
    }

    pub fn write_with(self, produce: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let fail = |e| Problem::input(&self.path, e);
        let parent = paths::directory(self.path.parent().unwrap())
            .canonicalize()
            .map_err(fail)?;
        if identity(&parent)? != self.original.directory {
            return Err(Problem::input(
                &self.path,
                "output directory changed during generation",
            ));
        }
        let dir = parent.join(format!(
            ".panda-output-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).map_err(fail)?;
        let staged_dir = identity(&dir)?;
        let result = (|| {
            let stage = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
            produce(&stage).map_err(fail)?;
            if identity(&dir)? != staged_dir
                || !stage.symlink_metadata().map_err(fail)?.is_file()
                || Destination::inspect(&self.path)? != self.original
            {
                return Err(Problem::input(
                    &self.path,
                    "output changed during generation",
                ));
            }
            if self.original.file.is_some() {
                fs::rename(stage, &self.path).map_err(fail)
            } else {
                // An entry created since validation must never be replaced.
                fs::hard_link(stage, &self.path).map_err(fail)
            }
        })();
        if identity(&dir).is_ok_and(|current| current == staged_dir) {
            let _ = fs::remove_dir_all(dir);
        }
        result
    }
}

pub fn validate_output_path(output: &Path) -> Result<()> {
    Output::prepare(output, []).map(drop)
}

impl Project {
    pub fn output(&self, path: &Path) -> Result<Output> {
        let manifests = self
            .packages
            .values()
            .flat_map(|package| names::PROJECT_FILES.map(|name| package.dir.join(name)));
        Output::prepare(path, self.files().map(Path::to_owned).chain(manifests))
    }

    pub fn validate_output(&self, output: &Path) -> Result<()> {
        self.output(output).map(drop)
    }
}
