//! Assertions are ordinary typed calls restricted to the test graph.
//! Check both reachability directions, including recursive helpers and lifted
//! closures. A private helper shared with production cannot hide an assertion.
use super::*;
use std::collections::VecDeque;

pub(super) fn check(
    module: &ast::Module,
    functions: &mut [ir::Function],
    specializations: &BTreeMap<usize, usize>,
    mut helpers: Option<&mut BTreeSet<String>>,
) -> Result<()> {
    let mut edges = vec![vec![]; functions.len()];
    let mut callers = vec![vec![]; functions.len()];
    let mut assertion = vec![None; functions.len()];
    let mut work = VecDeque::new();
    for (i, function) in functions.iter_mut().enumerate() {
        for line in &mut function.body {
            line.visit_mut(&mut |expr| match expr.kind {
                Kind::Call {
                    target: Target::Assert,
                    ..
                } if assertion[i].is_none() => {
                    assertion[i] = Some(expr.span);
                    work.push_back(i);
                }
                Kind::Call {
                    target: Target::Function(callee),
                    ..
                } => {
                    edges[i].push((callee, expr.span));
                    callers[callee].push(i);
                }
                _ => {}
            });
        }
    }
    for (&id, &decl) in specializations {
        edges[id].push((decl, module.functions[decl].name.span));
        callers[decl].push(id);
    }
    if work.is_empty() {
        return Ok(());
    }
    while let Some(i) = work.pop_front() {
        for &caller in &callers[i] {
            if assertion[caller].is_none() {
                assertion[caller] = assertion[i];
                work.push_back(caller);
            }
        }
    }
    let mut testing = vec![false; functions.len()];
    for (i, f) in module.functions.iter().enumerate() {
        if f.test_entry() {
            testing[i] = true;
            work.push_back(i);
        }
    }
    while let Some(i) = work.pop_front() {
        for &(callee, _) in &edges[i] {
            if !testing[callee] {
                testing[callee] = true;
                work.push_back(callee);
            }
        }
    }
    for (i, f) in module.functions.iter().enumerate() {
        let Some(at) = assertion[i] else { continue };
        let entry = f.owner.is_none() && f.name.text.rsplit('.').next() == Some("main");
        if testing[i] && !entry && module.visibility(f.name.span) == ast::Visibility::Private {
            if !f.test_entry()
                && let Some(set) = helpers.as_deref_mut()
            {
                set.insert(key(f));
            }
            continue;
        }
        let message = "only tests and private test helpers can call assert";
        let issue =
            if let Some((_, site)) = edges[i].iter().find(|(j, _)| assertion[*j] == Some(at)) {
                site.issue(Code::TEST_ONLY, message)
                    .note(at, "assertion reached here")
            } else {
                at.issue(Code::TEST_ONLY, message)
            };
        return Err(issue.enclosing(key(f), f.name.span));
    }
    Ok(())
}
