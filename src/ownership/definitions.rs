//! A local has one initializing instruction. Reassignments can never make
//! an uninitialized path legal. Verify this on the reachable dominator tree.
//! An immutable binding in a loop is initialized afresh on every iteration.
use super::*;

impl Flow<'_> {
    pub(super) fn definitions(&self, entry: Id) -> Result<()> {
        if self.function.locals.is_empty() {
            return Ok(());
        }
        let mut live = vec![false; self.function.locals.len()];
        live[..self.function.params.len()].fill(true);
        let tree = self.dominators(entry);
        let mut work = vec![(entry, None)];
        while let Some((id, restore)) = work.pop() {
            if let Some(slot) = restore {
                live[slot] = false;
                continue;
            }
            let node = &self.nodes[id];
            if let Event::Define(slot) = node.event {
                if !live[slot] {
                    live[slot] = true;
                    work.push((id, Some(slot)));
                } else if !self.function.writable.contains(&slot) {
                    return Err(node
                        .span
                        .issue(Code::PIL, "redefinition of an immutable binding"));
                }
            } else if let Some(slot) = node.event.access()
                && !live[slot]
            {
                return Err(node.span.issue(Code::PIL, "access before initialization"));
            }
            work.extend(tree[id].iter().map(|&child| (child, None)));
        }
        Ok(())
    }

    // Compute immediate dominators in reverse postorder, intersecting
    // parent chains at joins. Back edges are included on later iterations.
    fn dominators(&self, entry: Id) -> Vec<Vec<Id>> {
        let n = self.nodes.len();
        let mut order = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        let mut prev = vec![vec![]; n];
        let mut todo = vec![(entry, false)];
        while let Some((id, finished)) = todo.pop() {
            if finished {
                order.push(id);
            } else if !std::mem::replace(&mut seen[id], true) {
                todo.push((id, true));
                for &child in &self.nodes[id].next {
                    prev[child].push(id);
                    todo.push((child, false));
                }
            }
        }
        order.reverse();
        let mut rank = vec![0; n];
        for (i, &id) in order.iter().enumerate() {
            rank[id] = i;
        }
        let mut parent = vec![n; n];
        parent[entry] = entry;
        loop {
            let mut changed = false;
            for &id in &order[1..] {
                // A DFS parent precedes every non-entry reachable node.
                let mut edges = prev[id].iter().copied().filter(|&p| parent[p] != n);
                let mut common = edges.next().expect("reachable block has a predecessor");
                for mut p in edges {
                    while p != common {
                        if rank[p] > rank[common] {
                            p = parent[p];
                        } else {
                            common = parent[common];
                        }
                    }
                }
                if parent[id] != common {
                    parent[id] = common;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut tree = vec![vec![]; n];
        for &id in &order[1..] {
            tree[parent[id]].push(id);
        }
        tree
    }
}
