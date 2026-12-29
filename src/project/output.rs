//! One installation path for all artifacts. Validate before staging, then
//! recheck the spelling and file identity after the producer finishes.
use super::install::{Snapshot, Staging, identity};
use super::{Problem, Project, Result, names, paths};
use same_file::Handle;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

struct Destination {
    anchor: PathBuf,
    directory: Handle,
    file: Option<Snapshot>,
}

pub(super) fn check_filename(output: &Path) -> Result<()> {
    let Some(_) = output.file_name().and_then(|s| s.to_str()).filter(|name| {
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
    Ok(())
}

impl Destination {
    fn check_path(output: &Path) -> Result<(Handle, Option<fs::FileType>)> {
        check_filename(output)?;
        let parent = paths::directory(output.parent().unwrap());
        paths::check_directory(parent)?;
        super::layout::check_destination(output)?;
        Ok((identity(parent)?, paths::entry(output)?))
    }

    fn inspect(output: &Path) -> Result<Self> {
        let (directory, kind) = Self::check_path(output)?;
        let file = match kind {
            Some(ty) if ty.is_file() => Some(Snapshot::read(output)?),
            Some(_) => return Err(Problem::input(output, "output must be a regular file")),
            None => None,
        };
        Ok(Self {
            anchor: paths::directory(output.parent().unwrap()).to_owned(),
            directory,
            file,
        })
    }
}

/// A destination checked against its inputs. Producers receive only a temporary path.
pub struct Output {
    path: PathBuf,
    original: Destination,
    lock: Option<super::manifest::LockPlan>,
}

impl Output {
    pub(super) fn missing(path: PathBuf, anchor: PathBuf) -> Result<Self> {
        let directory = identity(&anchor)?;
        Ok(Self {
            path,
            original: Destination {
                anchor,
                directory,
                file: None,
            },
            lock: None,
        })
    }

    pub(super) fn prepare(path: &Path, inputs: impl IntoIterator<Item = PathBuf>) -> Result<Self> {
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
                if dest.same_file(&input)? {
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
            lock: None,
        })
    }

    pub fn standalone(source: &Path, path: &Path) -> Result<Self> {
        Self::prepare(path, [super::resolve_source_path(source)?])
    }

    pub(super) fn with_lock(mut self, lock: Option<super::manifest::LockPlan>) -> Self {
        self.lock = lock;
        self
    }

    pub fn write(self, bytes: &[u8]) -> Result<()> {
        self.write_with(|path| fs::File::create_new(path)?.write_all(bytes))
    }

    pub fn write_with(self, produce: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
        let parent = paths::directory(self.path.parent().unwrap());
        paths::check_directory(&self.original.anchor)?;
        if identity(&self.original.anchor)? != self.original.directory {
            return Err(Problem::input(
                &self.path,
                "output directory changed during generation",
            ));
        }
        let dirs = super::artifact::create_below(&self.original.anchor, parent)?;
        let (directory, kind) = Destination::check_path(&self.path)?;
        if (parent == self.original.anchor && directory != self.original.directory)
            || kind.is_some() != self.original.file.is_some()
        {
            return Err(Problem::input(
                &self.path,
                "output changed during generation",
            ));
        }
        let staging = Staging::new(parent)?;
        let stage = staging
            .path()
            .join(format!("program{}", std::env::consts::EXE_SUFFIX));
        produce(&stage).map_err(|e| Problem::input(&self.path, e))?;
        let check = || {
            let (current, kind) = Destination::check_path(&self.path)?;
            if current != directory || kind.is_some() != self.original.file.is_some() {
                return Err(Problem::input(
                    &self.path,
                    "output changed during generation",
                ));
            }
            Ok(())
        };
        let publish = || {
            check()?;
            staging
                .publish(&stage, &self.path, self.original.file.as_ref())
                .map(drop)
        };
        if let Some(lock) = self.lock {
            // A known output conflict must leave even the original lock identity intact.
            if lock.changes() {
                check()?;
                if let Some(original) = &self.original.file {
                    original.verify(&self.path)?;
                }
            }
            lock.apply_then(publish)?;
        } else {
            publish()?;
        }
        dirs.keep();
        Ok(())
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
