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
    path: PathBuf,
    anchor: PathBuf,
    directory: Handle,
    file: Option<Snapshot>,
}

pub(super) fn check_filename(output: &Path) -> Result<()> {
    let invalid = || {
        Problem::input(
            output,
            "expected a portable output filename of at most 255 UTF-8 bytes",
        )
    };
    let name = output
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|name| {
            name.len() <= 255
                && output
                    .as_os_str()
                    .as_encoded_bytes()
                    .ends_with(name.as_bytes())
        })
        .ok_or_else(invalid)?;
    // A reserved alias such as Panda.locK is also nonportable. Report the
    // collision first so the caller knows which input would be overwritten.
    if let Some(input) = names::reserved_output(output) {
        return Err(Problem::input(
            output,
            format!("output must be distinct from {input}"),
        ));
    }
    if !names::portable_filename(name) {
        return Err(invalid());
    }
    Ok(())
}

impl Destination {
    fn check_path(output: &Path) -> Result<(Handle, Option<fs::FileType>)> {
        let parent = paths::directory(output.parent().unwrap());
        paths::check_directory(parent)?;
        super::layout::check_destination(output)?;
        Ok((identity(parent)?, paths::entry(output)?))
    }

    fn capture(path: PathBuf, anchor: PathBuf) -> Result<Self> {
        check_filename(&path)?;
        // A missing suffix implies a new output even if another build
        // creates the missing directories before this one finishes.
        let (directory, file) = if anchor == paths::directory(path.parent().unwrap()) {
            let (directory, kind) = Self::check_path(&path)?;
            let file = match kind {
                Some(ty) if ty.is_file() => Some(Snapshot::read(&path)?),
                Some(_) => return Err(Problem::input(&path, "output must be a regular file")),
                None => None,
            };
            (directory, file)
        } else {
            (identity(&anchor)?, None)
        };
        Ok(Self {
            path,
            anchor,
            directory,
            file,
        })
    }

    fn check_anchor(&self) -> Result<()> {
        if identity(&self.anchor)? != self.directory {
            return Err(Problem::input(
                &self.path,
                "output directory changed during generation",
            ));
        }
        Ok(())
    }

    fn check_inputs<'a>(
        &self,
        inputs: impl IntoIterator<Item = (&'a Path, &'a Snapshot)>,
        locks: impl IntoIterator<Item = PathBuf>,
    ) -> Result<()> {
        let Some(dest) = &self.file else {
            return Ok(());
        };
        let conflict = |input: &Path| {
            Problem::input(
                &self.path,
                format!("output must be distinct from '{}'", input.display()),
            )
        };
        for (path, snapshot) in inputs {
            if dest.file_id() == snapshot.file_id() {
                return Err(conflict(path));
            }
        }
        // Lockfiles and reserved siblings need not have been read by the compiler.
        let local = names::RESERVED_FILES.map(|name| self.path.with_file_name(name));
        for path in locks.into_iter().chain(local) {
            match path.symlink_metadata() {
                Ok(meta) if meta.is_file() && dest.same_file(&path)? => {
                    return Err(conflict(&path));
                }
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(Problem::input(&path, e)),
            }
        }
        Ok(())
    }

    fn for_source(self, source: &Path) -> Result<(String, Output)> {
        let resolved = super::resolve_source_path(source)?;
        let revision = Revision::source(source, &resolved)?;
        self.check_inputs([(resolved.as_path(), &revision.snapshot)], [])?;
        let origin = Origin::Standalone {
            source: source.to_owned(),
            revision: revision.snapshot,
        };
        Ok((
            revision.text,
            Output {
                destination: self,
                origin,
            },
        ))
    }
}

enum Origin {
    Package(super::manifest::Publication),
    Standalone { source: PathBuf, revision: Snapshot },
}

/// A destination checked against its inputs. Producers receive only a temporary path.
pub struct Output {
    destination: Destination,
    origin: Origin,
}

impl Artifact<'_> {
    fn destination(self, requested: Option<PathBuf>, native: bool) -> Result<Destination> {
        let (path, anchor) = match requested {
            Some(path) => {
                let parent = paths::directory(path.parent().unwrap_or(Path::new("."))).to_owned();
                (path, parent)
            }
            None => self.default_path(native)?,
        };
        Destination::capture(path, anchor)
    }

    /// Capture output and input revisions without creating any build files.
    pub fn plan(self, requested: Option<PathBuf>, native: bool, policy: Lock) -> Result<Output> {
        let destination = self.destination(requested, native)?;
        match self {
            Self::Standalone(source) => destination.for_source(source).map(|(_, output)| output),
            Self::Package(project) => {
                // The source view of a compiled package omits its object file.
                // Use the complete set of files read during resolution.
                let files = project
                    .project_inputs()?
                    .files
                    .iter()
                    .map(|(path, file)| (path.as_path(), file));
                let locks = project
                    .packages
                    .values()
                    .map(|pkg| pkg.dir.join(names::LOCKFILE));
                destination.check_inputs(files, locks)?;
                Ok(Output {
                    destination,
                    origin: Origin::Package(project.publication(policy)?),
                })
            }
        }
    }

    pub fn output(self, requested: Option<PathBuf>, native: bool) -> Result<Output> {
        self.plan(requested, native, Lock::Read)
    }
}

impl Output {
    /// Return the exact text whose revision will be checked at publication.
    pub fn plan_standalone(
        source: &Path,
        requested: Option<PathBuf>,
        native: bool,
    ) -> Result<(String, Self)> {
        Artifact::Standalone(source)
            .destination(requested, native)?
            .for_source(source)
    }

    pub fn standalone(source: &Path, path: &Path) -> Result<Self> {
        Self::plan_standalone(source, Some(path.to_owned()), false).map(|(_, output)| output)
    }

    pub fn write(self, bytes: &[u8]) -> Result<()> {
        self.write_with(|path| fs::File::create_new(path)?.write_all(bytes))
    }

    pub fn write_with(self, produce: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
        let Self {
            destination,
            origin,
        } = self;
        let path = &destination.path;
        let parent = paths::directory(path.parent().unwrap());
        paths::check_directory(&destination.anchor)?;
        destination.check_anchor()?;
        let dirs = super::artifact::create_below(&destination.anchor, parent)?;
        let (directory, kind) = Destination::check_path(path)?;
        destination.check_anchor()?;
        if kind.is_some() != destination.file.is_some() {
            return Err(Problem::input(path, "output changed during generation"));
        }
        let staging = Staging::new(parent)?;
        let stage = staging
            .path()
            .join(format!("program{}", std::env::consts::EXE_SUFFIX));
        produce(&stage).map_err(|e| Problem::input(path, e))?;
        let check = || {
            destination.check_anchor()?;
            let (current, kind) = Destination::check_path(path)?;
            if current != directory || kind.is_some() != destination.file.is_some() {
                return Err(Problem::input(path, "output changed during generation"));
            }
            Ok(())
        };
        let publish = |guards: &Guards| {
            // A case or normalization collision can appear while waiting.
            check()?;
            staging
                .guard(guards)?
                .publish(&stage, path, destination.file.as_ref())
                .map(drop)
        };
        match &origin {
            Origin::Package(plan) => plan.publish(
                Some(staging.parent()),
                || {
                    check()?;
                    if let Some(original) = &destination.file {
                        original.verify(path)?;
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

impl Project {
    pub fn output(&self, path: &Path) -> Result<Output> {
        Artifact::Package(self).output(Some(path.to_owned()), false)
    }

    pub fn validate_output(&self, output: &Path) -> Result<()> {
        self.output(output).map(drop)
    }
}
