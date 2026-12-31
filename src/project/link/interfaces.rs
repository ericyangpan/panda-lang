//! Resolve aliases after per-file qualification and before choosing implementations.
//! Retain source spellings for navigation without creating extra dispatch tables.
use super::*;
use crate::derive::ENCODABLE;

/// Follow edges away from declarations. Each transparent name is visited once.
/// Unrelated names and cycles stay with the ordinary domain checker.
fn targets(module: &mut ast::Module, value_types: &BTreeSet<String>) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::<&str, Vec<&str>>::new();
    for d in &module.domains {
        if !d.nominal
            && d.validator.is_none()
            && let Type::Named(base) = &d.base
        {
            aliases.entry(&base.text).or_default().push(&d.name.text);
        }
    }
    let roots: Vec<_> = module
        .interfaces
        .iter()
        .map(|view| (view.name.text.as_str(), view.has_layout(module)))
        .collect();
    let mut resolved = BTreeMap::new();
    for (root, mut value) in roots {
        let mut work = vec![root];
        let mut names = vec![];
        while let Some(name) = work.pop() {
            for alias in aliases.remove(name).unwrap_or_default() {
                names.push(alias);
                work.push(alias);
            }
        }
        // Only a genuine use as a value needs the combined encoder layout.
        if root == ENCODABLE
            && !value_types.contains(root)
            && !names.iter().any(|name| value_types.contains(*name))
        {
            value = false;
            module.bound_only.insert(root.to_owned());
        }
        for name in names {
            resolved.insert(name.to_owned(), root.to_owned());
            if !value {
                module.bound_only.insert(name.to_owned());
            }
        }
    }
    resolved
}

pub(super) fn resolve(
    module: &mut ast::Module,
    value_types: &BTreeSet<String>,
    refs: Option<&mut Vec<Reference>>,
) -> BTreeMap<usize, String> {
    let mut spellings = BTreeMap::new();
    let targets = targets(module, value_types);
    if targets.is_empty() {
        return spellings;
    }
    let mut resolve = |name: &mut Name| {
        if let Some(target) = targets.get(&name.text) {
            let original = std::mem::replace(&mut name.text, target.clone());
            if refs.is_some() {
                spellings.insert(name.span.start, original);
            }
        }
    };
    let mut callers = BTreeMap::new();
    for f in &mut module.functions {
        if let Some(view) = &f.implementation
            && targets.contains_key(&view.text)
        {
            let old = refs.is_some().then(|| check::key(f));
            resolve(f.implementation.as_mut().unwrap());
            if let Some(old) = old {
                callers.insert(old, check::key(f));
            }
        }
        for name in f.bounds.values_mut().chain(&mut f.effects) {
            resolve(name);
        }
    }
    for imp in &mut module.implementations {
        resolve(&mut imp.interface);
    }
    for (_, effects) in &mut module.effects {
        effects.iter_mut().for_each(&mut resolve);
    }
    for view in &mut module.interfaces {
        view.within.iter_mut().for_each(&mut resolve);
    }
    for member in module
        .interfaces
        .iter_mut()
        .flat_map(|i| &mut i.associated)
        .chain(
            module
                .implementations
                .iter_mut()
                .flat_map(|i| &mut i.associated),
        )
    {
        if let ast::AssociatedKind::Effects { within, value } = &mut member.kind {
            within
                .iter_mut()
                .chain(value.iter_mut().flatten())
                .for_each(&mut resolve);
        }
    }
    // Calls from method bodies were recorded before the header was resolved.
    if let Some(refs) = refs
        && !callers.is_empty()
    {
        for r in refs {
            if let Some(id) = callers.get(&r.from) {
                r.from.clone_from(id);
            }
        }
    }
    spellings
}
