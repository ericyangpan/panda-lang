//! A public refinement can accept different inputs without a signature change.
//! Compare the definitions it relies on, including its private callees. A
//! difference is evidence for review, never a claim about set inclusion.
use super::{Contract, Index, Visibility, functions::FunctionComparison};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::project) fn describe_change(change: &Value) -> String {
    let kind = change["kind"].as_str().unwrap();
    let name = change["name"].as_str().unwrap();
    let mut text = format!("{kind} {name}");
    if let Some(values) = change.get("constantChange") {
        let before = values["before"].as_str().unwrap();
        let after = values["after"].as_str().unwrap();
        text.push_str(&format!("  {before} -> {after}"));
    }
    text
}

struct Dependencies<'a> {
    index: &'a Index<'a>,
    references: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> Dependencies<'a> {
    fn new(index: &'a Index<'a>) -> Self {
        // Compare resolved targets in source order. A changed import can
        // redirect an otherwise identical call to a different implementation.
        let mut outgoing: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for r in index.incoming.values().flatten() {
            if matches!(
                r.kind,
                "call" | "constructor" | "constant" | "variant" | "type"
            ) {
                outgoing.entry(&r.from).or_default().push(r);
            }
        }
        let references = outgoing
            .into_iter()
            .map(|(from, mut refs)| {
                refs.sort_by_key(|r| r.span.start);
                (from, refs.into_iter().map(|r| r.to.as_str()).collect())
            })
            .collect();
        Self { index, references }
    }

    fn reachable(&self, name: &str) -> BTreeSet<&'a str> {
        let mut work: Vec<_> = self.index.authority.reachable(name).into_iter().collect();
        // Constants, types and unused generic declarations have no runtime
        // call graph node. Compare their declarations and resolved references.
        if let Some((id, _)) = self.index.symbols.get_key_value(name) {
            work.push(id.as_str());
        }
        let mut seen = BTreeSet::new();
        while let Some(id) = work.pop() {
            let Some(symbol) = self.index.symbols.get(id) else {
                continue;
            };
            if id.starts_with("std.") || id.starts_with('$') || seen.contains(id) {
                continue;
            }
            let (file, at) = self.index.project.locate(symbol.span);
            if file.bundle.is_some() {
                // The package is the smallest unit with an implementation
                // identity. Never report private symbol names from an object.
                if symbol.visibility == Visibility::Public {
                    seen.insert(id);
                }
                continue;
            }
            if matches!(symbol.contract, Contract::Function { .. })
                && id.rsplit('.').next() != Some(crate::nfc(&file.text[at.start..at.end]).as_ref())
            {
                continue; // Synthetic method anchored at an import or derive.
            }
            seen.insert(id);
            if let Some(refs) = self.references.get(id) {
                work.extend(refs);
            }
        }
        seen
    }
}

pub(in crate::project) struct DependencyComparison<'a> {
    before: Dependencies<'a>,
    after: Dependencies<'a>,
    functions: FunctionComparison<'a>,
}

impl<'a> DependencyComparison<'a> {
    pub(in crate::project) fn new(old: &'a Index<'a>, new: &'a Index<'a>) -> Self {
        Self {
            before: Dependencies::new(old),
            after: Dependencies::new(new),
            functions: FunctionComparison::new(old.project, new.project),
        }
    }

    /// Compare the declaration itself and its direct, resolved references.
    /// Use changes() to include the implementations it can reach.
    pub(in crate::project) fn same_function(&mut self, id: &str) -> bool {
        let (Some(a), Some(b)) = (
            self.before.index.symbols.get(id),
            self.after.index.symbols.get(id),
        ) else {
            return false;
        };
        self.functions.same_function(a.span, b.span)
            && self.before.references.get(id) == self.after.references.get(id)
    }

    pub(in crate::project) fn changes(&mut self, name: &str) -> Vec<Value> {
        let previous = self.before.reachable(name);
        let current = self.after.reachable(name);
        let old = self.before.index;
        let new = self.after.index;
        let mut changes = vec![];
        for &id in previous.union(&current) {
            let before = previous.contains(id).then(|| &old.symbols[id]);
            let after = current.contains(id).then(|| &new.symbols[id]);
            let mut package = false;
            let kind = match (before, after) {
                (Some(a), Some(b)) => {
                    let left = old.project.locate(a.span).0.bundle.as_ref();
                    let right = new.project.locate(b.span).0.bundle.as_ref();
                    let same = match (left, right) {
                        (Some(l), Some(r)) => {
                            package = true;
                            l.implementation_digest() == r.implementation_digest()
                        }
                        (None, None) if matches!(a.contract, Contract::Function { .. }) => {
                            self.same_function(id)
                        }
                        (None, None) => true,
                        _ => {
                            package = true;
                            false
                        }
                    };
                    if same && a.contract == b.contract {
                        continue;
                    }
                    "changed"
                }
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                _ => unreachable!(),
            };
            let mut change = json!({"name":id, "kind":kind});
            if package {
                change["evidence"] = json!("package");
            } else if let (Some(a), Some(b)) = (before, after)
                && let Contract::Constant { ty, value: left } = &a.contract
                && let Contract::Constant {
                    ty: next,
                    value: right,
                } = &b.contract
                && ty == next
                && left != right
                && matches!(ty.as_str(), "Int" | "Decimal" | "Float" | "Bool")
                && old.project.locate(a.span).0.package == old.project.name
                && new.project.locate(b.span).0.package == new.project.name
            {
                // Keep the compiler's exact spelling. A JSON number can lose
                // precision, and private string or array data may be large.
                change["constantChange"] = json!({"type":ty, "before":left, "after":right});
            }
            if let Some(item) = before {
                change["beforeLocation"] = old.project.location(item.span);
            }
            if let Some(item) = after {
                change["afterLocation"] = new.project.location(item.span);
            }
            changes.push(change);
        }
        changes
    }
}
