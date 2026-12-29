//! A read on just one branch cannot discharge a stored failure on another.
//! Check the same edges that govern last use, before and after move insertion.
use super::*;

impl Flow<'_> {
    pub(super) fn check_results(&self, entry: Id) -> Result<()> {
        let bindings = &self.function.result_bindings;
        if bindings.is_empty() {
            return Ok(());
        }

        // A parameter exists on entry. A local only exists once its initializer
        // has succeeded. The same definition may execute again on a back edge.
        let mut start = vec![None; self.function.locals.len()];
        start[..self.function.params.len()].fill(Some(entry));
        for node in &self.nodes {
            if let Event::Define(slot) = node.event {
                start[slot] = Some(node.next[0]);
            }
        }
        let mut seen = vec![usize::MAX; self.nodes.len()];
        let mut work = Vec::new();
        for (&slot, &span) in bindings {
            let Some(ir::Type::Outcome(outcome)) = self.function.locals.get(slot) else {
                return Err(span.issue(Code::PIL, "invalid Result binding"));
            };
            let Some(first) = start[slot] else {
                return Err(span.issue(Code::PIL, "missing Result initializer"));
            };
            work.push((first, None));
            while let Some((id, branch)) = work.pop() {
                if seen[id] == slot {
                    continue;
                }
                seen[id] = slot;
                let node = &self.nodes[id];
                if node.event.access() == Some(slot) {
                    // Type checking has restricted use of this immutable value
                    // to handling, passing it on, or returning it.
                    continue;
                }
                if matches!(node.event, Event::Exit)
                    || matches!(node.event, Event::Define(s) if s == slot)
                {
                    let info = &self.module.outcomes[*outcome];
                    let declared = self
                        .function
                        .failures
                        .map_or(&[][..], |set| &self.module.error_sets[set]);
                    let mut issue = span.unhandled_result(
                        format!("unhandled {}: a path leaves this result unused", info.name),
                        &self.module.error_sets[info.errors],
                        declared,
                        &self.module.enums,
                    );
                    if let Some(at) = branch {
                        issue = issue.note(at, "control can pass here without handling the result");
                    }
                    return Err(issue);
                }
                // A propagated failure abandons the invocation. It never
                // reaches a normal return or another iteration of this binding.
                let branch = if node.next.len() > 1 {
                    Some(node.span)
                } else {
                    branch
                };
                work.extend(node.next.iter().map(|&next| (next, branch)));
            }
        }
        Ok(())
    }
}
