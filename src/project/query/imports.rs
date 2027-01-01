//! A missing module in a declaration can hide later failures in the same file.
//! Retry only with exact module candidates from the resolver. Only previously
//! unseen import diagnostics escape. The original errors always remain.
use super::{Problem, Project};
use crate::{Span, ast::Name, check};
use std::collections::{BTreeMap, btree_map::Entry};

type Imports = BTreeMap<(usize, String), Span>;

fn remember(project: &Project, imports: &mut Imports, problem: &Problem) -> bool {
    let diagnostic = &problem.diagnostic;
    let Some(module) = diagnostic["importCandidate"]["path"]
        .as_str()
        .and_then(|p| p.strip_prefix("std."))
        .filter(|m| !m.contains('.'))
    else {
        return false;
    };
    let at = &diagnostic["primary"];
    let Some(file) = at["file"].as_str() else {
        return false;
    };
    let Some(source) = project
        .sources
        .iter()
        .find(|s| s.bundle.is_none() && s.package == project.name && s.path.to_str() == Some(file))
    else {
        return false;
    };
    let Entry::Vacant(entry) = imports.entry((source.base, module.into())) else {
        return false;
    };
    // Anchor both synthetic names at the original qualified reference.
    let Some(start) = at["startByte"].as_u64().map(|n| n as usize) else {
        return false;
    };
    if !source
        .text
        .get(start..)
        .is_some_and(|s| s.starts_with(module))
    {
        return false;
    }
    entry.insert(Span {
        start: source.base + start,
        end: source.base + start + module.len(),
    });
    true
}

pub(super) fn complete(project: &Project, problems: &mut Vec<Problem>) {
    let mut imports = Imports::new();
    for problem in problems.iter() {
        remember(project, &mut imports, problem);
    }
    // Bound the cost of recovery independently of package count. No speculative
    // program is used for edits, a successful check, or code generation.
    for _ in 0..3 {
        if imports.is_empty() || problems.len() >= check::MAX_DIAGNOSTICS {
            break;
        }
        let linked = project.resolve_units(None, false, |source, unit| {
            for ((base, module), &span) in &imports {
                if *base == source.base {
                    unit.imports.push(vec![
                        Name {
                            text: "std".into(),
                            span,
                        },
                        Name {
                            text: module.clone(),
                            span,
                        },
                    ]);
                }
            }
            true
        });
        let mut extra = vec![];
        let first = linked.and_then(|linked| {
            check::index(
                &linked.module,
                &mut check::MethodSites::default(),
                None,
                Some(&mut extra),
            )
        });
        let before = imports.len();
        for error in first.err().into_iter().chain(extra) {
            let problem = project.problem(error);
            if remember(project, &mut imports, &problem) {
                problems.push(problem);
                if problems.len() == check::MAX_DIAGNOSTICS {
                    return;
                }
            }
        }
        if imports.len() == before {
            break;
        }
    }
}
