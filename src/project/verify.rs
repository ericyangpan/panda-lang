//! One locked snapshot, one checked program, independent lint and test results.
use super::{Answer, Lock, Problem, Project, Test, index::Index, lint::LintReport};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fmt::Write, path::Path};

#[derive(Serialize, Copy, Clone)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Stage {
    Passed,
    Failed,
    Blocked { prerequisite: &'static str },
    Skipped { reason: &'static str },
}

impl Stage {
    fn describe(self) -> String {
        match self {
            Self::Passed => "passed".into(),
            Self::Failed => "failed".into(),
            Self::Blocked { prerequisite } => format!("blocked by {prerequisite}"),
            Self::Skipped { reason } => format!("skipped ({reason})"),
        }
    }
}

#[derive(Default)]
struct Report {
    diagnostics: Vec<Value>,
    details: String,
    tests: Vec<Test>,
}

impl Report {
    fn error(&mut self, error: Problem) {
        self.diagnostics.push(error.diagnostic);
        writeln!(self.details, "{}", error.rendered.trim_end()).unwrap();
    }

    fn lint(&mut self, report: LintReport) -> Stage {
        if report.diagnostics.is_empty() {
            return Stage::Passed;
        }
        self.diagnostics.extend(report.diagnostics);
        writeln!(self.details, "{}", report.text).unwrap();
        Stage::Failed
    }

    fn finish(self, check: Stage, lint: Stage, test: Stage) -> Verification {
        Verification {
            report: self,
            stages: Stages { check, lint, test },
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct Stages {
    check: Stage,
    lint: Stage,
    test: Stage,
}

pub(super) struct Verification {
    report: Report,
    stages: Stages,
}

impl Verification {
    pub(super) fn ok(&self) -> bool {
        let Stages { check, lint, test } = self.stages;
        [check, lint, test]
            .iter()
            .all(|s| matches!(s, Stage::Passed | Stage::Skipped { .. }))
    }

    pub(super) fn tests(&self) -> &[Test] {
        &self.report.tests
    }

    // Include counterexamples and their replay arguments without listing
    // every passing assertion in a two-snapshot review.
    pub(super) fn summary(&self) -> Value {
        let failures: Vec<_> = self.tests().iter().filter(|t| !t.passed).collect();
        json!({"ok":self.ok(), "stages":self.stages, "diagnostics":self.report.diagnostics,
         "testCount":self.tests().len(), "failures":failures})
    }

    pub(super) fn text(&self) -> String {
        let Stages { check, lint, test } = self.stages;
        let mut text = format!(
            "check  {}\nlint   {}\ntest   {}\n",
            check.describe(),
            lint.describe(),
            test.describe()
        );
        text.push_str(&self.report.details);
        for t in &self.report.tests {
            writeln!(
                text,
                "{} {}",
                if t.passed { "ok" } else { "FAILED" },
                t.name
            )
            .unwrap();
            if let Some(error) = &t.error {
                writeln!(text, "  {error}").unwrap();
            }
            if let Some(token) = t.replay() {
                writeln!(text, "  panda test --replay {token}").unwrap();
            }
        }
        text.trim_end().into()
    }

    fn answer(&self) -> (bool, Answer) {
        let ok = self.ok();
        (
            ok,
            Answer {
                text: self.text(),
                json: json!({"version":1,"ok":ok,"stages":self.stages,
                "diagnostics":self.report.diagnostics,"tests":self.report.tests}),
            },
        )
    }
}

pub fn verify(path: &Path) -> (bool, Answer) {
    verify_for(path, None)
}

/// Check an optional worker target without starting a service or invoking main.
pub fn verify_for(path: &Path, host: Option<super::WorkerHost>) -> (bool, Answer) {
    let (ok, mut answer) = verify_locked(path, host);
    if let Some(host) = host {
        answer.json["host"] = json!(host.name());
        answer
            .text
            .insert_str(0, &format!("host   {}\n", host.name()));
    }
    (ok, answer)
}

fn verify_locked(path: &Path, host: Option<super::WorkerHost>) -> (bool, Answer) {
    use Stage::*;
    let mut report = Report::default();
    let blocked = Blocked {
        prerequisite: "check",
    };
    let project = match Project::open(path, Lock::Locked) {
        Ok(project) => project,
        Err(error) => {
            report.error(error);
            return report.finish(Failed, blocked, blocked).answer();
        }
    };
    let (outcome, _) = verify_project(&project, host);
    outcome.answer()
}

// Keep the checked index when review needs a comparison of these exact inputs.
pub(super) fn verify_project(
    project: &Project,
    host: Option<super::WorkerHost>,
) -> (Verification, Option<Index<'_>>) {
    use Stage::*;
    let mut report = Report::default();
    let blocked = Blocked {
        prerequisite: "check",
    };
    let (lint, checked) = project.analyze_lint(host);
    let (index, checked) = match checked {
        Ok(checked) => checked,
        Err(error) => {
            let diagnostics = project.diagnostics();
            if diagnostics.is_empty() {
                report.error(error);
            }
            for problem in diagnostics {
                report.error(problem);
            }
            report.lint(lint);
            return (report.finish(Failed, blocked, blocked), None);
        }
    };
    let lint = report.lint(lint);
    let test =
        match project.test_checked(checked.module, checked.program, super::TestMode::default()) {
            Ok(tests) if tests.is_empty() => Skipped {
                reason: "no root-package tests",
            },
            Ok(tests) => {
                report.tests = tests;
                if report.tests.iter().all(|t| t.passed) {
                    Passed
                } else {
                    Failed
                }
            }
            Err(error) => {
                report.error(error);
                Failed
            }
        };
    (report.finish(Passed, lint, test), Some(index))
}
