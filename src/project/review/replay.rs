//! Re-link the original test declarations with the new application. Both
//! versions keep their own source locations and file-local imports.
use super::super::{
    Problem, Project, Result, Source, Test,
    index::{Contract, Index},
};
use crate::{ast, parser::Unit};
use std::collections::{BTreeMap, BTreeSet};

impl Source {
    pub(in crate::project::review) fn is_test_file(&self) -> bool {
        self.path
            .file_name()
            .is_some_and(|f| f.to_string_lossy().ends_with("_test.panda"))
    }
}

pub(super) struct Selection {
    positions: BTreeSet<usize>,
    references: BTreeMap<usize, BTreeSet<String>>,
}

pub(super) struct Helpers {
    pub old: Selection,
    pub new: Selection,
}

// The checker identifies helpers that can reach an assertion. A separate
// *_test.panda may also have private expected values and pure predicates.
// Keep these fixtures only when the entire set is isolated from production.
pub(super) fn fixtures(index: &mut Index<'_>, tests: &[Test]) -> Selection {
    let project = index.project;
    let entries: BTreeSet<_> = tests.iter().map(|t| t.name.as_str()).collect();
    let mut candidates = BTreeSet::new();
    for (name, symbol) in &index.symbols {
        if symbol.visibility != ast::Visibility::Private
            || entries.contains(name.as_str())
            || !matches!(
                symbol.contract,
                Contract::Function { .. } | Contract::Constant { .. }
            )
        {
            continue;
        }
        let source = project.locate(symbol.span).0;
        let local = source.module_id();
        if source.package == project.name
            && source.is_test_file()
            && name
                .rsplit_once('.')
                .is_some_and(|(owner, member)| owner == local && member != "main")
        {
            candidates.insert(name.as_str());
        }
    }
    let mut outgoing: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut production = vec![];
    let mut testing = vec![];
    for &id in &candidates {
        for r in index.incoming.get(id).into_iter().flatten() {
            if r.kind == "import" {
                continue;
            }
            if entries.contains(r.from.as_str()) || index.test_helpers.contains(&r.from) {
                testing.push(id);
            } else if candidates.contains(r.from.as_str()) {
                outgoing.entry(&r.from).or_default().push(id);
            } else {
                production.push(id);
            }
        }
    }
    fn reachable<'a>(
        mut work: Vec<&'a str>,
        outgoing: &BTreeMap<&str, Vec<&'a str>>,
    ) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        while let Some(name) = work.pop() {
            if seen.insert(name.to_owned())
                && let Some(next) = outgoing.get(name)
            {
                work.extend(next);
            }
        }
        seen
    }
    let protected = reachable(testing, &outgoing);
    let shared = reachable(production, &outgoing);
    index
        .test_helpers
        .extend(protected.difference(&shared).cloned());
    let positions = index
        .test_helpers
        .iter()
        .filter_map(|name| index.symbols.get(name).map(|s| s.span.start))
        .collect();
    // Keep both direct imports (including an enum imported for its variants)
    // and namespace imports, with the same granularity as the source file.
    let mut references: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for r in index.incoming.values().flatten() {
        if entries.contains(r.from.as_str()) || index.test_helpers.contains(&r.from) {
            let file = project.locate(r.span).0;
            let set = references.entry(file.base).or_default();
            let mut id = r.to.as_str();
            loop {
                set.insert(id.to_owned());
                let Some((owner, _)) = id.rsplit_once('.') else {
                    break;
                };
                id = owner;
            }
        }
    }
    Selection {
        positions,
        references,
    }
}

// Select declarations before resolving names. Filtering an already linked
// function would skip visibility checks and omit old standard library uses.
fn select(
    source: &Source,
    unit: &mut Unit,
    selection: &Selection,
    offset: usize,
    original: bool,
) -> bool {
    let positions = &selection.positions;
    let module = &mut unit.module;
    let mut index = 0;
    let mut entry = None;
    let mut count = 0;
    module.functions.retain(|f| {
        if module.entry == Some(index) {
            entry = Some(count);
        }
        index += 1;
        let test = f.test_entry() || positions.contains(&(f.name.span.start - offset));
        let keep = original == test;
        count += usize::from(keep);
        keep
    });
    module
        .constants
        .retain(|(name, _)| positions.contains(&(name.span.start - offset)) == original);
    if !original {
        module.entry = entry;
        return true;
    }
    if module.functions.is_empty() && module.constants.is_empty() {
        return false;
    }
    // A mixed file can import a module solely for the old implementation.
    let used = selection.references.get(&(source.base - offset));
    unit.imports.retain(|path| {
        let full = path
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join(".");
        used.is_some_and(|set| {
            set.contains(&full) || set.contains(&format!("{}.{full}", source.package))
        })
    });
    *module = ast::Module {
        deep: module.deep,
        functions: std::mem::take(&mut module.functions),
        constants: std::mem::take(&mut module.constants),
        access: std::mem::take(&mut module.access),
        ..Default::default()
    };
    true
}

pub(super) fn run(
    mut baseline: Project,
    mut current: Project,
    helpers: Helpers,
    expected: &[Test],
) -> Result<Vec<Test>> {
    // Keep coordinates disjoint. Assertions point into the baseline while
    // diagnostics in the functions under test point into the candidate.
    let offset = current
        .sources
        .last()
        .map_or(0, |s| s.base + s.text.len() + 1);
    for file in &mut baseline.sources {
        file.base += offset;
    }
    let examples = if expected.iter().any(|t| t.kind == "documentation") {
        Some(
            baseline
                .documented_sites()
                .map_err(|e| baseline.problem(e))?,
        )
    } else {
        None
    };
    current.sources.extend(
        baseline
            .sources
            .into_iter()
            .filter(|s| s.package == baseline.name),
    );
    let mut linked = current
        .resolve_units(None, false, |source, unit| {
            if source.package != current.name {
                return true;
            }
            if source.base >= offset {
                select(source, unit, &helpers.old, offset, true)
            } else {
                select(source, unit, &helpers.new, 0, false)
            }
        })
        .map_err(|e| current.problem(e))?;
    if let Some(sites) = examples {
        current
            .add_examples_from(&mut linked.module, Some(sites))
            .map_err(|e| current.problem(e))?;
    }
    let checked = current
        .lower(&linked, true)
        .map_err(|e| current.problem(e))?;
    let results = current.run_suite(&linked.module, &checked, Default::default())?;
    let names = |tests: &[Test]| {
        tests
            .iter()
            .map(|t| (t.name.clone(), t.kind))
            .collect::<BTreeSet<_>>()
    };
    if results.len() != expected.len() || names(&results) != names(expected) {
        return Err(Problem::input(
            &current.root,
            "baseline test discovery changed during replay",
        ));
    }
    Ok(results)
}
