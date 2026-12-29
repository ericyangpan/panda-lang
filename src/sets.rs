//! Transparent contract groups. Expand named members once in topological
//! order and preserve a source position for each leaf diagnostic.
use crate::{Code, ast::Name, diagnostic::Result};
use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
pub(crate) struct Sets(BTreeMap<String, Vec<Name>>);

impl Sets {
    pub fn collect(kind: &str, groups: &[(Name, Vec<Name>)]) -> Result<Self> {
        let mut by_name = BTreeMap::new();
        for (index, (name, _)) in groups.iter().enumerate() {
            if let Some(prior) = by_name.insert(name.text.as_str(), index) {
                return Err(name
                    .span
                    .issue(
                        Code::DUPLICATE,
                        format!("duplicate {kind} group '{}'", name.text),
                    )
                    .note(groups[prior].0.span, "first declaration"));
            }
        }
        let mut pending = vec![0; groups.len()];
        let mut dependents = vec![vec![]; groups.len()];
        let mut ready = VecDeque::new();
        for (index, (_, members)) in groups.iter().enumerate() {
            for member in members {
                if let Some(&dep) = by_name.get(member.text.as_str()) {
                    pending[index] += 1;
                    dependents[dep].push(index);
                }
            }
            if pending[index] == 0 {
                ready.push_back(index);
            }
        }
        let mut sets = Self::default();
        let mut size = 0;
        while let Some(index) = ready.pop_front() {
            let (name, members) = &groups[index];
            let leaves = sets.expand(members);
            size += leaves.len();
            if size > 262144 {
                return Err(name.span.issue(
                    Code::LIMIT,
                    format!("expanded {kind} groups exceed the member limit"),
                ));
            }
            sets.0.insert(name.text.clone(), leaves);
            for &next in &dependents[index] {
                pending[next] -= 1;
                if pending[next] == 0 {
                    ready.push_back(next);
                }
            }
        }
        if let Some(i) = pending.iter().position(|&n| n > 0) {
            // Follow unresolved edges to report an actual cycle member.
            let mut current = i;
            let mut seen = std::collections::BTreeSet::new();
            while seen.insert(current) {
                current = groups[current]
                    .1
                    .iter()
                    .filter_map(|m| by_name.get(m.text.as_str()).copied())
                    .find(|&j| pending[j] > 0)
                    .unwrap();
            }
            let name = &groups[current].0;
            return Err(name
                .span
                .issue(Code::TYPE, format!("cyclic {kind} group '{}'", name.text)));
        }
        Ok(sets)
    }

    pub fn expand(&self, members: &[Name]) -> Vec<Name> {
        let mut unique = BTreeMap::new();
        let mut visited = std::collections::BTreeSet::new();
        for m in members {
            if !visited.insert(&m.text) {
                continue;
            }
            let leaves = self
                .0
                .get(&m.text)
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(m));
            for leaf in leaves {
                unique.entry(&leaf.text).or_insert(leaf);
            }
        }
        unique.into_values().cloned().collect()
    }
}
