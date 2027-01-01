//! Review two locked source snapshots. The caller supplies the trusted baseline.
mod replay;

use super::{
    Answer, Lock, Problem, Project, Result, Test,
    index::Index,
    query::DependencyComparison,
    verify::{Verification, verify_project},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::Path,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Dependency<'a> {
    name: &'a str,
    kind: &'static str,
    before_version: Option<String>,
    after_version: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    changed_fields: Vec<&'static str>,
}

fn dependency_changes<'a>(baseline: &'a Project, current: &'a Project) -> Vec<Dependency<'a>> {
    let packages: BTreeSet<_> = baseline
        .packages
        .keys()
        .chain(current.packages.keys())
        .collect();
    let mut changes = Vec::new();
    let a = &baseline.packages[&baseline.name];
    let b = &current.packages[&current.name];
    for name in packages {
        if name == &current.name {
            continue;
        }
        let old = baseline.packages.get(name);
        let new = current.packages.get(name);
        let mut changed_fields = Vec::new();
        let kind = match (old, new) {
            (Some(x), Some(y)) => {
                changed_fields = x.pin_changes(y);
                if !a.same_dependency(b, name) {
                    changed_fields.push("requirement");
                }
                if changed_fields.is_empty() {
                    continue;
                }
                "changed"
            }
            (Some(_), None) => "removed",
            _ => "added",
        };
        changes.push(Dependency {
            name,
            kind,
            changed_fields,
            before_version: old.map(|p| p.version.to_string()),
            after_version: new.map(|p| p.version.to_string()),
        });
    }
    changes
}

fn tests(verification: &Verification) -> BTreeMap<&str, &Test> {
    verification
        .tests()
        .iter()
        .map(|t| (t.name.as_str(), t))
        .collect()
}

// Test names for examples include the declaration and ordinal, not the source
// offsets. Compare the block up to a closing comment fence on its own line.
fn example(project: &Project, test: &Test) -> Option<String> {
    let (file, span) = project.locate(test.span);
    let mut body = String::new();
    for line in file.text.get(span.end..)?.lines().skip(1) {
        let text = line.trim_start().strip_prefix("##")?;
        let text = text.strip_prefix(' ').unwrap_or(text).trim_end();
        if text == "```" {
            return Some(body);
        }
        body.push_str(text);
        body.push('\n');
    }
    None
}

fn same_example(old: &Project, a: &Test, new: &Project, b: &Test) -> bool {
    let (Some(x), Some(y)) = (example(old, a), example(new, b)) else {
        return false;
    };
    x == y || super::query::same_example_tokens(&x, &y)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TestChange {
    name: String,
    kind: &'static str,
    subject: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    before_location: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_location: Option<Value>,
}

fn test_changes(
    old: &Index<'_>,
    new: &Index<'_>,
    before: &Verification,
    after: &Verification,
) -> Vec<TestChange> {
    let mut comparison = DependencyComparison::new(old, new);
    let mut current = tests(after);
    let mut changes = vec![];
    for (name, a) in tests(before) {
        let b = current.remove(name);
        if let Some(b) = b
            && a.kind == b.kind
        {
            let same = if a.kind == "documentation" {
                same_example(old.project, a, new.project, b)
            } else {
                comparison.same_function(name)
            };
            if same {
                continue;
            }
        }
        changes.push(TestChange {
            name: name.to_owned(),
            kind: if b.is_some() { "changed" } else { "removed" },
            subject: a.kind,
            before_location: Some(a.location.clone()),
            after_location: b.map(|t| t.location.clone()),
        });
    }
    for (name, b) in current {
        changes.push(TestChange {
            name: name.to_owned(),
            kind: "added",
            subject: b.kind,
            before_location: None,
            after_location: Some(b.location.clone()),
        });
    }
    // A record default or private method in a test file can also define an
    // expectation. Keep candidate types during replay, but surface the edit.
    fn support(index: &Index<'_>, verification: &Verification) -> BTreeSet<String> {
        let entries = tests(verification);
        let mut result = index.test_helpers.clone();
        for (id, symbol) in &index.symbols {
            if symbol.visibility != crate::ast::Visibility::Private
                || entries.contains_key(id.as_str())
            {
                continue;
            }
            let (source, at) = index.project.locate(symbol.span);
            let expectation = matches!(symbol.contract, super::index::Contract::Constant { .. })
                && index.incoming.get(id).is_some_and(|refs| {
                    refs.iter().any(|r| {
                        entries.contains_key(r.from.as_str())
                            || index.test_helpers.contains(&r.from)
                    })
                });
            if source.package != index.project.name
                || !(source.is_test_file() || expectation)
                || !id.starts_with(&format!("{}.", source.module_id()))
            {
                continue;
            }
            // Synthesized standard and derived methods are anchored at an
            // import or derive token, not a user-written declaration.
            if matches!(symbol.contract, super::index::Contract::Function { .. })
                && id.rsplit('.').next()
                    != Some(crate::nfc(&source.text[at.start..at.end]).as_ref())
            {
                continue;
            }
            result.insert(id.clone());
        }
        result
    }
    let old_support = support(old, before);
    let new_support = support(new, after);
    for name in old_support.union(&new_support) {
        let location = |index: &Index<'_>, support: &BTreeSet<String>| {
            let s = index.symbols.get(name)?;
            (support.contains(name) && index.project.locate(s.span).0.package == index.project.name)
                .then(|| index.project.location(s.span))
        };
        let before_location = location(old, &old_support);
        let after_location = location(new, &new_support);
        let kind = match (&before_location, &after_location) {
            (Some(_), Some(_))
                if comparison.same_function(name)
                    || !matches!(
                        old.symbols[name].contract,
                        super::index::Contract::Function { .. }
                    ) && old.symbols[name].contract == new.symbols[name].contract =>
            {
                continue;
            }
            (Some(_), Some(_)) => "changed",
            (Some(_), None) => "removed",
            (None, Some(_)) => "added",
            _ => continue,
        };
        changes.push(TestChange {
            name: name.to_owned(),
            kind,
            subject: if old.test_helpers.contains(name) || new.test_helpers.contains(name) {
                "helper"
            } else {
                "fixture"
            },
            before_location,
            after_location,
        });
    }
    changes
}

#[derive(Default)]
struct Review {
    text: String,
    report: serde_json::Map<String, Value>,
    needs_review: bool,
}

impl Review {
    fn protected(
        &mut self,
        old: &Index<'_>,
        new: &Index<'_>,
        names: &BTreeSet<String>,
    ) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        let mut comparison = DependencyComparison::new(old, new);
        let mut protected = vec![];
        let mut seen = BTreeSet::new();
        for name in names {
            let id = old.id(name)?;
            let symbol = &old.symbols[id];
            let (source, span) = old.project.locate(symbol.span);
            let written = crate::nfc(&source.text[span.start..span.end]);
            if source.package != old.project.name
                || id.starts_with("std.")
                || id.rsplit('.').next() != Some(written.as_ref())
            {
                return Err(Problem::input(
                    &old.project.root,
                    format!(
                        "expected a source declaration in the baseline root package, got '{id}'"
                    ),
                ));
            }
            if !seen.insert(id) {
                continue;
            }
            let changes = comparison.changes(id);
            if changes.is_empty() {
                writeln!(self.text, "protected {id}  unchanged").unwrap();
            } else {
                self.needs_review = true;
                writeln!(self.text, "protected {id}").unwrap();
                for change in &changes {
                    writeln!(self.text, "  {}", super::query::describe_change(change)).unwrap();
                }
            }
            protected.push(json!({"name":id,"changes":changes}));
        }
        self.report.insert("protected".into(), json!(protected));
        Ok(())
    }

    fn compare(
        &mut self,
        old: &Index<'_>,
        new: &Index<'_>,
        before: &Verification,
        after: &Verification,
    ) -> Result<()> {
        let (baseline, current) = (old.project, new.project);
        let diff = current.diff_indices(baseline, old, new, false)?;
        if diff.json["changes"] != json!([]) || diff.json.get("entryHostChange").is_some() {
            self.needs_review = true;
            writeln!(self.text, "{}", diff.text).unwrap();
        }
        self.report.insert("diff".into(), diff.json);
        let entry = format!("{}.main", current.name);
        let previous = old.symbols.get(&entry).map(|s| &s.contract);
        let next = new.symbols.get(&entry).map(|s| &s.contract);
        if previous != next {
            self.needs_review = true;
            self.report.insert(
                "entryContractChange".into(),
                json!({"before":previous,"after":next}),
            );
            writeln!(self.text, "changed entry contract {entry}").unwrap();
        }
        let dependencies = dependency_changes(baseline, current);
        for change in &dependencies {
            self.needs_review = true;
            writeln!(self.text, "{} dependency {}", change.kind, change.name).unwrap();
        }
        self.report
            .insert("dependencyChanges".into(), json!(dependencies));
        if before.ok() && after.ok() {
            let changes = test_changes(old, new, before, after);
            for change in &changes {
                self.needs_review |= change.kind != "added";
                writeln!(
                    self.text,
                    "{} {} {}",
                    change.kind, change.subject, change.name
                )
                .unwrap();
            }
            self.report.insert("testChanges".into(), json!(changes));
        }
        Ok(())
    }

    fn replay(
        &mut self,
        baseline: Project,
        current: Project,
        helpers: replay::Helpers,
        before: &Verification,
    ) -> &'static str {
        if before.tests().is_empty() {
            writeln!(self.text, "no baseline tests to replay").unwrap();
            self.report.insert(
                "replay".into(),
                json!({"status":"skipped","reason":"no baseline tests"}),
            );
            return "unverified";
        }
        let results = match replay::run(baseline, current, helpers, before.tests()) {
            Ok(results) => results,
            Err(problem) => {
                writeln!(
                    self.text,
                    "baseline tests could not run\n{}",
                    problem.rendered.trim_end()
                )
                .unwrap();
                self.report
                    .insert("diagnostics".into(), json!([problem.diagnostic]));
                self.report.insert(
                    "replay".into(),
                    json!({"status":"blocked","reason":"baseline tests incompatible"}),
                );
                return "unverified";
            }
        };
        let previous = tests(before);
        let mut reductions = vec![];
        for t in &results {
            let original = previous[t.name.as_str()];
            if t.passed
                && (t.assertions < original.assertions || t.case_count < original.case_count)
            {
                self.needs_review = true;
                writeln!(
                    self.text,
                    "reduced checks {}  {} to {} assertions, {} to {} cases",
                    t.name, original.assertions, t.assertions, original.case_count, t.case_count
                )
                .unwrap();
                reductions.push(json!({"name":t.name, "beforeAssertions": original.assertions,"afterAssertions": t.assertions, "beforeCases": original.case_count,"afterCases": t.case_count}));
            }
        }
        self.report
            .insert("reducedChecks".into(), json!(reductions));
        let failures: Vec<_> = results.iter().filter(|t| !t.passed).collect();
        let status = if failures.is_empty() {
            "passed"
        } else {
            "failed"
        };
        writeln!(
            self.text,
            "baseline replay  {} {}, {} failed",
            results.len(),
            if results.len() == 1 { "test" } else { "tests" },
            failures.len()
        )
        .unwrap();
        for test in &failures {
            writeln!(
                self.text,
                "FAILED {}  {}",
                test.name,
                test.error.as_deref().unwrap_or_default()
            )
            .unwrap();
        }
        self.report.insert(
            "replay".into(),
            json!({"status":status,"testCount":results.len(),"failures":failures}),
        );
        if self.needs_review && status == "passed" {
            "reviewRequired"
        } else {
            status
        }
    }
}

pub fn review(
    path: &Path,
    baseline: &Path,
    protected: &BTreeSet<String>,
) -> Result<(bool, Answer)> {
    let baseline = Project::open(baseline, Lock::Locked)?;
    let current = Project::open(path, Lock::Locked)?;
    if baseline.name != current.name {
        return Err(Problem::input(
            path,
            "expected the same root package name in both projects",
        ));
    }
    let (before, old) = verify_project(&baseline, None);
    let (after, new) = verify_project(&current, None);
    let mut review = Review::default();
    for (label, verification) in [("baseline", &before), ("current", &after)] {
        if verification.ok() {
            let count = verification.tests().len();
            let tests = match count {
                0 => "tests skipped (no tests)".into(),
                1 => "1 test passed".into(),
                _ => format!("{count} tests passed"),
            };
            writeln!(review.text, "{label}  check and lint passed, {tests}").unwrap();
        } else {
            writeln!(
                review.text,
                "{label} verification failed\n{}",
                verification.text()
            )
            .unwrap();
        }
    }
    review.report.insert("diagnostics".into(), json!([]));
    let helpers = if let (Some(mut old), Some(mut new)) = (old, new) {
        let helpers = replay::Helpers {
            old: replay::fixtures(&mut old, before.tests()),
            new: replay::fixtures(&mut new, after.tests()),
        };
        review.protected(&old, &new, protected)?;
        review.compare(&old, &new, &before, &after)?;
        Some(helpers)
    } else {
        None
    };
    let status = match helpers {
        Some(helpers) if before.ok() && after.ok() => {
            review.replay(baseline, current, helpers, &before)
        }
        _ => {
            review.report.insert(
                "replay".into(),
                json!({"status":"blocked","reason":"verification failed"}),
            );
            "failed"
        }
    };
    let ok = status == "passed";
    review.report.insert("ok".into(), json!(ok));
    review.report.insert("version".into(), json!(1));
    review.report.insert("status".into(), json!(status));
    review.report.insert("baseline".into(), before.summary());
    review.report.insert("current".into(), after.summary());
    Ok((
        ok,
        Answer {
            text: format!(
                "review  {}\n{}",
                if status == "reviewRequired" {
                    "required"
                } else {
                    status
                },
                review.text.trim_end()
            ),
            json: Value::Object(review.report),
        },
    ))
}
