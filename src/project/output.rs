//! One installation path for all artifacts. Validate before staging, then
//! recheck the spelling and file identity after the producer finishes.
use super::install::{Guards, Snapshot, Staging, identity};
use super::{Artifact, Lock, Problem, Project, Result, files::Revision, names, paths};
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

    fn plan(
        artifact: Artifact<'_>,
        requested: Option<PathBuf>,
        native: bool,
    ) -> Result<(PathBuf, Self)> {
        let (path, missing) = artifact.destination(requested, native)?;
        let original = match missing {
            Some(anchor) => Self {
                directory: identity(&anchor)?,
                anchor,
                file: None,
            },
            None => Self::inspect(&path)?,
        };
        Ok((path, original))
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

    fn check_inputs(&self, path: &Path, inputs: impl IntoIterator<Item = PathBuf>) -> Result<()> {
        if let Some(dest) = &self.file {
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
        Ok(())
    }
}

enum Origin {
    Package(super::manifest::Publication),
    Standalone { source: PathBuf, revision: Snapshot },
}

/// A destination checked against its inputs. Producers receive only a temporary path.
pub struct Output {
    path: PathBuf,
    original: Destination,
    origin: Origin,
}

impl Output {
    pub(super) fn package(
        project: &Project,
        requested: Option<PathBuf>,
        native: bool,
        policy: Lock,
    ) -> Result<Self> {
        let (path, original) = Destination::plan(Artifact::Package(project), requested, native)?;
        let manifests = project
            .packages
            .values()
            .flat_map(|package| names::PROJECT_FILES.map(|name| package.dir.join(name)));
        original.check_inputs(&path, project.files().map(Path::to_owned).chain(manifests))?;
        Ok(Self {
            path,
            original,
            origin: Origin::Package(project.publication(policy)?),
        })
    }

    /// Return the exact source text whose revision will be checked at publication.
    pub fn plan_standalone(
        source: &Path,
        requested: Option<PathBuf>,
        native: bool,
    ) -> Result<(String, Self)> {
        let (path, original) = Destination::plan(Artifact::Standalone(source), requested, native)?;
        let resolved = super::resolve_source_path(source)?;
        let revision = Revision::source(source, &resolved)?;
        original.check_inputs(&path, [resolved])?;
        let output = Self {
            path,
            original,
            origin: Origin::Standalone {
                source: source.to_owned(),
                revision: revision.snapshot,
            },
        };
        Ok((revision.text, output))
    }

    pub fn standalone(source: &Path, path: &Path) -> Result<Self> {
        Self::plan_standalone(source, Some(path.to_owned()), false).map(|(_, output)| output)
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
        let publish = |guards: &Guards| {
            // A case or normalization collision can appear while waiting.
            check()?;
            staging
                .guard(guards)?
                .publish(&stage, &self.path, self.original.file.as_ref())
                .map(drop)
        };
        match &self.origin {
            Origin::Package(plan) => plan.publish(
                Some(staging.parent()),
                || {
                    check()?;
                    if let Some(original) = &self.original.file {
                        original.verify(&self.path)?;
                    }
                    Ok(())
                },
                publish,
            )?,
            Origin::Standalone { source, revision } => {
                let resolved = super::resolve_source_path(source)?;
                let guards = Guards::acquire([staging.parent()], resolved.parent())?;
                if super::resolve_source_path(source)? != resolved {
                    return Err(Problem::input(
                        source,
                        "source path changed during generation",
                    ));
                }
                revision.verify(&resolved)?;
                publish(&guards)?;
            }
        }
        dirs.keep();
        Ok(())
    }
}

pub fn validate_output_path(output: &Path) -> Result<()> {
    Destination::inspect(output)?.check_inputs(output, [])
}

impl Project {
    pub fn output(&self, path: &Path) -> Result<Output> {
        Output::package(self, Some(path.to_owned()), false, Lock::Read)
    }

    pub fn validate_output(&self, output: &Path) -> Result<()> {
        self.output(output).map(drop)
    }
}
