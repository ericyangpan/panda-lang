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
        let _reader = Guards::acquire([], [self.root.as_path()])?;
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
        self.publication(Lock::Update)?.refresh()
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

    fn refresh(&self) -> Result<()> {
        self.publish(None, || Ok(()), |_| Ok(()))
    }

    pub(in crate::project) fn verify_current(&self) -> Result<()> {
        self.inputs.verify(None)?;
        match &self.lock {
            LockPlan::Ignore => Ok(()),
            LockPlan::Current(snapshot) => snapshot.verify(&self.inputs.root.join(names::LOCKFILE)),
            LockPlan::Refresh(refresh) if refresh.matches()? => Ok(()),
            LockPlan::Refresh(refresh) => Err(Problem::input(
                &refresh.path,
                "lockfile changed during publication",
            )),
        }
    }

    // One guard set covers input validation, an optional lock refresh, and
    // the last write. Dropping an unaccepted refresh rolls it back first.
    pub fn publish(
        &self,
        output: Option<&Path>,
        check_output: impl FnOnce() -> Result<()>,
        install: impl FnOnce(&Guards) -> Result<()>,
    ) -> Result<()> {
        let writes = output
            .into_iter()
            .chain(self.changes().then_some(self.inputs.root.as_path()));
        let guards = Guards::acquire(writes, self.inputs.directories())?;
        let change;
        let pending = if let LockPlan::Refresh(refresh) = &self.lock {
            check_output()?;
            self.inputs.check_directory()?;
            // A cooperating build may already have completed this exact refresh.
            // A failed installation can never be reinterpreted as success.
            if refresh.matches()? {
                None
            } else {
                change = [Change {
                    path: &refresh.path,
                    original: refresh.original.as_ref().map(Revision::original),
                    text: &refresh.text,
                }];
                let batch = Batch {
                    changes: &change,
                    inputs: Some(&self.inputs),
                };
                Some(batch.install_under(&guards, || self.inputs.verify(None))?)
            }
        } else {
            None
        };
        self.verify_current()?;
        install(&guards)?;
        if let Some(installed) = pending {
            installed.keep();
        }
        Ok(())
    }
}

struct Refresh {
    path: PathBuf,
    original: Option<Revision>,
    text: String,
}

impl Refresh {
    fn matches(&self) -> Result<bool> {
        if !paths::entry(&self.path)?.is_some_and(|kind| kind.is_file()) {
            return Ok(false);
        }
        Ok(files::read(&self.path)?.as_deref() == Some(&self.text))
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
                let result = plan.publish(
                    Some(temp.path()),
                    || Ok(()),
                    |_| {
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
                    },
                );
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
