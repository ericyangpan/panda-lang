//! Coordinate a project's resolved inputs, lock refresh and final artifact.
use super::Inputs;
use crate::project::{
    Problem, Project, Result,
    files::{self, Batch, Change, Revision},
    install::{Guards, Snapshot},
    names, paths,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    /// Require the exact resolution, without writing any files.
    Locked,
    /// Write a new resolution if necessary.
    Update,
    /// Read current sources without touching the lockfile.
    Read,
}

impl Project {
    pub fn open(root: &Path, policy: Lock) -> Result<Self> {
        let mut project = Self::resolve(root, None)?;
        if policy != Lock::Read {
            let plan = project.publication(policy)?;
            if plan.changes() {
                plan.refresh()?;
            } else if policy == Lock::Locked
                && let LockPlan::Current(snapshot) = plan.lock
            {
                // Further outputs, including documentation, use this exact lock.
                project.locked = Some(snapshot);
            }
        }
        Ok(project)
    }

    pub(in crate::project) fn publication(&self, policy: Lock) -> Result<Publication> {
        let inputs = self.project_inputs()?;
        inputs.check_directory()?;
        Ok(Publication {
            inputs: Arc::clone(inputs),
            lock: self.plan_lock(policy)?,
        })
    }

    fn plan_lock(&self, policy: Lock) -> Result<LockPlan> {
        if policy == Lock::Read && self.locked.is_none() {
            return Ok(LockPlan::Ignore);
        }
        let path = self.root.join(names::LOCKFILE);
        // A refresh belongs to the installing build until it accepts the artifact.
        let _reader = Guards::acquire([], Some(&self.root))?;
        if let Some(locked) = &self.locked {
            locked.verify(&path)?;
            return Ok(LockPlan::Current(Arc::clone(locked)));
        }
        let text = self.lock_text()?;
        match Revision::read(&path)? {
            Some(revision) if revision.text == text => {
                Ok(LockPlan::Current(Arc::new(revision.snapshot)))
            }
            _ if policy == Lock::Locked => Err(Problem::input(
                &path,
                "missing or stale lockfile, run 'panda pkg lock' to review a new resolution",
            )),
            original => Ok(LockPlan::Refresh(Box::new(Refresh {
                path,
                original,
                text,
            }))),
        }
    }

    /// Refresh the lock only if this resolution still describes the project.
    pub fn update_lock(&self) -> Result<()> {
        let publication = self.publication(Lock::Update)?;
        if publication.changes() {
            publication.refresh()
        } else {
            publication.verify_current()
        }
    }
}

pub(in crate::project) struct Publication {
    inputs: Arc<Inputs>,
    lock: LockPlan,
}

enum LockPlan {
    Ignore,
    Current(Arc<Snapshot>),
    Refresh(Box<Refresh>),
}

impl Publication {
    fn changes(&self) -> bool {
        matches!(self.lock, LockPlan::Refresh(_))
    }

    // Coordinate even a current lock with pending refreshes. A visible
    // refresh can still be rolled back until its artifact has been installed.
    fn guards(&self, output: Option<&Path>) -> Result<Guards> {
        let root = self.inputs.root.as_path();
        let writes = output.into_iter().chain(self.changes().then_some(root));
        Guards::acquire(
            writes,
            (!matches!(self.lock, LockPlan::Ignore)).then_some(root),
        )
    }

    fn refresh(&self) -> Result<()> {
        self.apply_then(&self.guards(None)?, || Ok(()))
    }

    // Validate the resolved graph and its lock together just before publication.
    pub(in crate::project) fn verify_current(&self) -> Result<()> {
        self.inputs.verify(None)?;
        match &self.lock {
            LockPlan::Ignore => Ok(()),
            LockPlan::Current(snapshot) => snapshot.verify(&self.inputs.root.join(names::LOCKFILE)),
            LockPlan::Refresh(refresh) => refresh.verify_current(&self.inputs),
        }
    }

    pub fn publish(
        &self,
        output: &Path,
        check_output: impl FnOnce() -> Result<()>,
        install: impl FnOnce(&Guards) -> Result<()>,
    ) -> Result<()> {
        let guards = self.guards(Some(output))?;
        if self.changes() {
            // Known conflicts must preserve even the original lock identity.
            check_output()?;
        }
        self.apply_then(&guards, || {
            self.verify_current()?;
            install(&guards)
        })
    }

    fn apply_then(&self, guards: &Guards, finish: impl FnOnce() -> Result<()>) -> Result<()> {
        match &self.lock {
            LockPlan::Refresh(refresh) => refresh.apply_then(&self.inputs, guards, finish),
            LockPlan::Ignore | LockPlan::Current(_) => finish(),
        }
    }
}

struct Refresh {
    path: PathBuf,
    original: Option<Revision>,
    text: String,
}

impl Refresh {
    fn verify_current(&self, inputs: &Inputs) -> Result<()> {
        if !self.already_resolved(inputs)? {
            return Err(Problem::input(
                &self.path,
                "lockfile changed during publication",
            ));
        }
        Ok(())
    }

    fn already_resolved(&self, inputs: &Inputs) -> Result<bool> {
        inputs.check_directory()?;
        if !paths::entry(&self.path)?.is_some_and(|kind| kind.is_file()) {
            return Ok(false);
        }
        Ok(files::read(&self.path)?.as_deref() == Some(&self.text))
    }

    fn apply_then(
        &self,
        inputs: &Inputs,
        guards: &Guards,
        finish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        inputs.check_directory()?;
        let changes = [Change {
            path: &self.path,
            original: self.original.as_ref().map(Revision::original),
            text: &self.text,
        }];
        let batch = Batch {
            changes: &changes,
            inputs: Some(&inputs.files),
        };
        let installed = match batch.install_under(Some(guards), || inputs.verify(None)) {
            Ok(installed) => installed,
            // Another target may have completed this exact refresh. Never
            // adopt a replacement for an already-current or locked revision.
            Err(_) if self.already_resolved(inputs)? => {
                inputs.verify(None)?;
                return finish();
            }
            Err(error) => return Err(error),
        };
        finish()?;
        installed.keep();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::create;
    use std::fs;

    #[test]
    fn a_late_lock_change_cancels_publication_without_rolling_back_another_writer() {
        for (policy, state) in [
            (Lock::Locked, "current"),
            (Lock::Update, "current"),
            (Lock::Update, "stale"),
            (Lock::Update, "missing"),
        ] {
            for action in ["replace", "remove", "edit"] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("demo");
                create(&root, false).unwrap();
                let lock = root.join(names::LOCKFILE);
                let current = fs::read(&lock).unwrap();
                match state {
                    "stale" => fs::write(&lock, "stale").unwrap(),
                    "missing" => fs::remove_file(&lock).unwrap(),
                    _ => (),
                }
                let project = Project::open(&root, Lock::Read).unwrap();
                let plan = project.publication(policy).unwrap();
                let mut observed = None;
                let guards = plan.guards(Some(temp.path())).unwrap();
                let result = plan.apply_then(&guards, || {
                    assert_eq!(fs::read(&lock).unwrap(), current);
                    match action {
                        "replace" => {
                            let other = root.join("other");
                            // Even the same contents cannot replace an initially current lock.
                            let bytes = if state == "current" {
                                current.as_slice()
                            } else {
                                b"other"
                            };
                            fs::write(&other, bytes).unwrap();
                            fs::rename(other, &lock).unwrap();
                        }
                        "remove" => fs::remove_file(&lock).unwrap(),
                        "edit" => fs::write(&lock, "edited").unwrap(),
                        _ => unreachable!(),
                    }
                    observed = Some(Revision::read(&lock).unwrap());
                    plan.verify_current()
                });
                assert!(result.is_err(), "{policy:?}, {state}, {action}");
                if let Some(other) = observed.unwrap() {
                    other.snapshot.verify(&lock).unwrap();
                } else {
                    assert!(!lock.exists());
                }
            }
        }
    }
}
