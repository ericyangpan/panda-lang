//! Public contracts use the actual interface and expanded error identities.
use super::*;

pub(super) fn type_names(ty: &Type, visit: &mut impl FnMut(&Name)) {
    match ty {
        Type::Named(name) => visit(name),
        Type::Applied(name, args) => {
            visit(name);
            for arg in args {
                type_names(arg, visit);
            }
        }
        Type::Result(_, inner, errors) => {
            type_names(inner, visit);
            errors.iter().for_each(visit);
        }
        _ => {}
    }
}

pub(super) fn check(
    module: &mut ast::Module,
    table: &BTreeMap<String, Symbols>,
    declared: usize,
    mut exports: Vec<(Name, Visibility)>,
) -> Result<()> {
    let symbol = |id: &str| {
        id.rsplit_once('.')
            .and_then(|(owner, item)| table.get(owner)?.get(item))
    };
    let visibility = |id: &str| symbol(id).map_or(Visibility::Private, |s| s.visibility);
    for i in &module.implementations[..declared] {
        let public = visibility(&i.owner.text).min(visibility(&i.interface.text));
        module.access.insert(i.interface.span.start, public);
        if public == Visibility::Private {
            continue;
        }
        let mut expose = |n: &Name| exports.push((n.clone(), public));
        for binding in &i.associated {
            match &binding.kind {
                ast::AssociatedKind::Alias(Some(ty)) => type_names(ty, &mut expose),
                ast::AssociatedKind::Errors(names) => names.iter().for_each(&mut expose),
                _ => {}
            }
        }
    }
    if exports.is_empty() {
        return Ok(());
    }
    let groups = crate::sets::Sets::collect("error", &module.errors)?;
    let mut checked = BTreeSet::new();
    for (name, public) in exports {
        if !checked.insert((name.text.clone(), public)) {
            continue;
        }
        for leaf in groups.expand(std::slice::from_ref(&name)) {
            let target = leaf.invalid_target().unwrap_or(&leaf.text);
            if let Some(hidden) = symbol(target)
                && hidden.visibility < public
            {
                let error = hidden.exposure_error(name.span, target, public);
                return Err(if leaf.span == name.span {
                    error
                } else {
                    error.note(leaf.span, "exposed by this group member")
                });
            }
        }
    }
    Ok(())
}
